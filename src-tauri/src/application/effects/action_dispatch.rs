//! 用户动作派发（ActionDispatch）
//!
//! 把 [`crate::dto::action::Action`] 翻译为对具体 `monitor_config` 的
//! 副作用调用。承担"动作语义解析"与"目标显示器解析"两件事，
//! 真正的切换 / 暂停 / 收藏等原子能力由调度器其它 impl 块提供
//! （如 `switch_to_adjacent_wallpaper` / `manage_carousel_timer`），
//! 本文件**零业务重复**。
//!
//! 通过 `AppEffects` 持有 `&AppContext` 与 `&mut TaskRegistry`，集中编排动作副作用。
//!
//! ## 调用拓扑
//!
//! ```text
//!  trigger_action / global_shortcut / tray_menu
//!                       │
//!                       ▼
//!         AppEffects::dispatch_action(Action)
//!                       │
//!     ┌─────────────────┴────────────────┐
//!     ▼                                  ▼
//!  resolve_action_targets()        switch_to_adjacent_wallpaper /
//!  （display_mode + active 探测）   manage_carousel_timer / ...
//! ```
//!
//! ## 目标显示器解析规则
//!
//! - **independent**：仅作用于"用户当前活跃显示器"对应的 active config
//!   - 通过 [`monitor_geometry::active_monitor()`] 探测 device_name（鼠标所在屏 → 主屏兜底）
//!   - 与 `monitor_configs.monitor_id` 字符串相等比较命中
//!   - 命中失败时静默放弃 + warn（不广播，避免误触发其它屏幕）
//! - **mirror / extend**：作用于第一个 active config（语义同
//!   `start_all_carousel_timers`，避免重复切换造成的双倍跳跃）

use log::{info, warn};

use super::{favorite, AppEffects};
use crate::application::AppServices;
use crate::context::AppContext;
use crate::dto::action::Action;
use crate::dto::app_setting_dto::keys as setting_keys;
use crate::dto::monitor_config_dto::UpsertMonitorConfigRequest;
use crate::dto::shortcut_dto::Direction;
use crate::entities::monitor_config;
use crate::events::{MonitorConfigRefreshedPayload, TypedEmitTo};
use crate::platform::tray;
#[cfg(target_os = "windows")]
use crate::platform::windows::monitor_geometry;
use crate::services::{app_setting_service, monitor_config_service};
/// Toast 反馈消息标识。
///
/// Rust 侧只发送稳定的字符串枚举值，文案由 Toast 窗口按当前语言查表渲染，
/// 避免后端硬编码中文、也无法随前端语言切换的问题。
pub enum ToastMessage {
    NextSwitched,
    PrevSwitched,
    PausePaused,
    PauseResumed,
    FavoriteNoMonitor,
    FavoriteNoWallpaper,
    FavoriteAdded,
    FavoriteRemoved,
    FavoriteFailed,
}

impl ToastMessage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NextSwitched => "next_switched",
            Self::PrevSwitched => "prev_switched",
            Self::PausePaused => "pause_paused",
            Self::PauseResumed => "pause_resumed",
            Self::FavoriteNoMonitor => "favorite_no_monitor",
            Self::FavoriteNoWallpaper => "favorite_no_wallpaper",
            Self::FavoriteAdded => "favorite_added",
            Self::FavoriteRemoved => "favorite_removed",
            Self::FavoriteFailed => "favorite_failed",
        }
    }
}

// `platform::windows` 仅在 windows target 编译，因此这里通过本地 cfg 包装
// 把"探测 active 显示器 device_name"抽象为跨平台可调用的小函数。
// 非 windows target 下（CI 编译 / 跨平台开发体验）固定返回 None，
// dispatcher 会自然落入"目标为空 → warn 跳过"分支。
#[cfg(target_os = "windows")]
fn probe_active_device_name() -> Option<String> {
    monitor_geometry::active_monitor().map(|m| m.device_name)
}

#[cfg(not(target_os = "windows"))]
fn probe_active_device_name() -> Option<String> {
    None
}

/// 派发用户动作（前端 trigger_action / 托盘 / 全局快捷键共用单一入口）。
///
/// 严格遵守锁序：绝不在持有 `scheduler` 锁期间等待 `unified_manager.reconcile`，
/// 避免慢盘/视频加载导致后续快捷键与托盘操作排队。
pub async fn dispatch_action(svc: &AppServices<'_>, action: Action) {
    let toast_message = match &action {
        Action::Next => Some(ToastMessage::NextSwitched),
        Action::Prev => Some(ToastMessage::PrevSwitched),
        Action::TogglePause => None,
        Action::OpenMain => None,
        Action::Quit => None,
        Action::ToggleFavorite => None,
        Action::ApplyScene { .. } => None,
    };

    match action {
        Action::Next => dispatch_switch(svc, Direction::Next).await,
        Action::Prev => dispatch_switch(svc, Direction::Prev).await,
        Action::TogglePause => dispatch_toggle_pause(svc).await,
        Action::OpenMain => dispatch_open_main(svc.ctx),
        Action::Quit => dispatch_quit(svc.ctx),
        Action::ToggleFavorite => dispatch_toggle_favorite(svc).await,
        Action::ApplyScene { .. } => {}
    }

    if let Some(msg) = toast_message {
        show_action_toast(svc.ctx, &action, msg.as_str()).await;
    }
}

/// 切换壁纸（Next / Prev 共用实现）：
/// 先持短锁更新 DB 与定时器并释放 `scheduler`，再单独取 `unified_manager` 锁 reconcile。
async fn dispatch_switch(svc: &AppServices<'_>, direction: Direction) {
    let targets = match resolve_action_targets(svc.ctx).await {
        Some(t) if !t.is_empty() => t,
        _ => {
            warn!(
                "[ActionDispatch] 找不到合适的目标显示器，跳过 {:?} 动作",
                direction
            );
            return;
        }
    };

    info!(
        "[ActionDispatch] 派发 {:?} 动作到 {} 个目标显示器",
        direction,
        targets.len()
    );

    let mut scopes = Vec::with_capacity(targets.len());
    {
        let mut guard = svc.scheduler.lock().await;
        let mut fx = AppEffects::new(svc.ctx, &mut guard);
        for cfg in &targets {
            if let Some(scope) = fx.switch_to_adjacent_wallpaper(cfg, &direction).await {
                scopes.push(scope);
            }
        }
    }

    if scopes.is_empty() {
        return;
    }
    let mut manager = svc.ctx.unified_manager.lock().await;
    for scope in scopes {
        if let Err(e) = manager.reconcile(scope).await {
            warn!("[ActionDispatch] 切换壁纸 reconcile 失败: {}", e);
        }
    }
}

/// 切换暂停 / 恢复轮播
async fn dispatch_toggle_pause(svc: &AppServices<'_>) {
    let targets = match resolve_action_targets(svc.ctx).await {
        Some(t) if !t.is_empty() => t,
        _ => {
            warn!("[ActionDispatch] 找不到合适的目标显示器，跳过 TogglePause 动作");
            return;
        }
    };

    let db = svc.ctx.db.clone();
    let mut paused = false;
    let mut updated_configs = Vec::with_capacity(targets.len());

    for cfg in &targets {
        let mid = &cfg.monitor_id;
        let next_enabled = !cfg.is_enabled;
        let req = UpsertMonitorConfigRequest {
            monitor_id: mid.clone(),
            is_enabled: Some(next_enabled),
            ..Default::default()
        };
        match monitor_config_service::upsert(&db, &req).await {
            Ok(updated) => {
                paused = !next_enabled;
                info!(
                    "[ActionDispatch] {} 轮播已{}",
                    mid,
                    if next_enabled { "恢复" } else { "暂停" }
                );
                updated_configs.push(updated);
            }
            Err(e) => {
                warn!("[ActionDispatch] 切换 is_enabled 失败 {}: {}", mid, e);
            }
        }
    }

    if updated_configs.is_empty() {
        return;
    }

    {
        let mut guard = svc.scheduler.lock().await;
        let mut fx = AppEffects::new(svc.ctx, &mut guard);
        for updated in &updated_configs {
            // need_restart=false：只启停，不重置轮播间隔
            fx.manage_carousel_timer(updated, false).await;
        }
    }

    // 主窗口监听此事件后重新拉取 configs，显示器设置页开关随之更新
    if let Err(e) = svc
        .ctx
        .app_handle
        .typed_emit_to("main", &MonitorConfigRefreshedPayload)
    {
        warn!("[ActionDispatch] 发送 monitor-config-refreshed 失败: {}", e);
    }

    let msg = if paused {
        ToastMessage::PausePaused
    } else {
        ToastMessage::PauseResumed
    };
    show_action_toast(svc.ctx, &Action::TogglePause, msg.as_str()).await;
}

/// 显示并聚焦主窗口
fn dispatch_open_main(ctx: &AppContext) {
    tray::show_main_window(&ctx.app_handle);
    info!("[ActionDispatch] 显示主窗口");
}

/// 收藏 / 取消收藏当前显示中的壁纸
async fn dispatch_toggle_favorite(svc: &AppServices<'_>) {
    let targets = match resolve_action_targets(svc.ctx).await {
        Some(t) if !t.is_empty() => t,
        _ => {
            warn!("[ActionDispatch] 找不到合适的目标显示器，跳过 ToggleFavorite 动作");
            show_action_toast(
                svc.ctx,
                &Action::ToggleFavorite,
                ToastMessage::FavoriteNoMonitor.as_str(),
            )
            .await;
            return;
        }
    };

    let wallpaper_id = match targets.iter().find_map(|c| c.wallpaper_id) {
        Some(wid) => wid,
        None => {
            warn!("[ActionDispatch] 当前显示器无壁纸，跳过 ToggleFavorite");
            show_action_toast(
                svc.ctx,
                &Action::ToggleFavorite,
                ToastMessage::FavoriteNoWallpaper.as_str(),
            )
            .await;
            return;
        }
    };

    match favorite::toggle_favorite(svc, wallpaper_id).await {
        Ok(favorited) => {
            let msg = if favorited {
                ToastMessage::FavoriteAdded
            } else {
                ToastMessage::FavoriteRemoved
            };
            show_action_toast(svc.ctx, &Action::ToggleFavorite, msg.as_str()).await;
        }
        Err(e) => {
            warn!("[ActionDispatch] ToggleFavorite 失败: {}", e);
            show_action_toast(
                svc.ctx,
                &Action::ToggleFavorite,
                ToastMessage::FavoriteFailed.as_str(),
            )
            .await;
        }
    }
}

/// 退出应用。进程结束后，调度器任务和窗口由系统一起收回。
fn dispatch_quit(ctx: &AppContext) {
    info!("[ActionDispatch] 退出应用");
    ctx.app_handle.exit(0);
}

/// 通过 toast_manager 创建独立 Toast 通知窗口
async fn show_action_toast(ctx: &AppContext, action: &Action, message: &str) {
    let action_name = match action {
        Action::Next => "next",
        Action::Prev => "prev",
        Action::TogglePause => "togglePause",
        Action::OpenMain => "openMain",
        Action::Quit => "quit",
        Action::ToggleFavorite => "toggleFavorite",
        Action::ApplyScene { .. } => "applyScene",
    };

    let mut toast_mgr = ctx.toast_manager.lock().await;
    toast_mgr.show_toast(action_name, message);
}

/// 解析当前动作应作用的目标 monitor_config 集合（纯 DB + Win32 探测，无需持锁）
async fn resolve_action_targets(ctx: &AppContext) -> Option<Vec<monitor_config::Model>> {
    let db = &ctx.db;

    let configs = match monitor_config_service::get_all(db).await {
        Ok(c) => c,
        Err(e) => {
            warn!("[ActionDispatch] 查询 monitor_configs 失败: {}", e);
            return None;
        }
    };

    let active_configs: Vec<&monitor_config::Model> =
        configs.iter().filter(|c| c.active).collect();
    if active_configs.is_empty() {
        return Some(Vec::new());
    }

    let dm = app_setting_service::get(db, setting_keys::DISPLAY_MODE)
        .await
        .unwrap_or(Some("independent".to_string()))
        .unwrap_or_else(|| "independent".to_string());
    if monitor_config_service::is_sync_mode(&dm) {
        return Some(vec![active_configs[0].clone()]);
    }

    let active_name = match probe_active_device_name() {
        Some(name) => name,
        None => {
            warn!("[ActionDispatch] active_monitor 探测失败");
            return Some(Vec::new());
        }
    };

    let hit = active_configs
        .iter()
        .find(|c| c.monitor_id == active_name)
        .map(|c| (*c).clone());

    match hit {
        Some(cfg) => Some(vec![cfg]),
        None => {
            warn!(
                "[ActionDispatch] active 显示器 '{}' 在 active configs 中未命中",
                active_name
            );
            Some(Vec::new())
        }
    }
}
