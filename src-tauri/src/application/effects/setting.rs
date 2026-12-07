//! 设置副作用
//!
//! 根据 setting key 执行对应的副作用逻辑，
//! 确保设置变更写入 DB 后立即生效。
//!
//! 通过 `AppEffects` 持有 `&AppContext` 与 `&mut TaskRegistry`，集中编排设置副作用。

use log::{info, warn};

use super::AppEffects;
use crate::application::{scene, AppServices};
use crate::context::unified_manager::ReconcileScope;
use crate::dto::app_setting_dto::keys as setting_keys;
use crate::platform::global_shortcut;
use crate::platform::tray::{self, Locale};
use crate::services::{collection_service, monitor_config_service, scene_service};
use crate::tasks::carousel::{carousel_key, CarouselTask};
use crate::tasks::fullscreen_detector::{FullscreenDetectionTask, FULLSCREEN_TIMER_KEY};

/// 根据 setting key 执行对应的副作用。
///
/// 严格遵守锁序（DB → scheduler / unified_manager）：绝不在持有 `scheduler` 锁期间
/// 等待 `unified_manager.reconcile`，避免设置变更阻断快捷键、托盘与定时器管理。
pub async fn apply_setting_side_effect(
    svc: &AppServices<'_>,
    key: &str,
    value: &str,
    monitor_id: Option<&str>,
) {
    match key {
        setting_keys::PAUSE_ON_FULLSCREEN => {
            let enabled = value == "true";
            let mut guard = svc.scheduler.lock().await;
            let mut fx = AppEffects::new(svc.ctx, &mut guard);
            // 开关只决定检测任务是否存在；is_running 判空避免重复设置时起多个轮询。
            if enabled {
                if !fx.is_running(FULLSCREEN_TIMER_KEY) {
                    fx.spawn(FULLSCREEN_TIMER_KEY.to_string(), FullscreenDetectionTask);
                    info!("[TaskRegistry] 全屏检测已启动");
                }
            } else {
                fx.stop(FULLSCREEN_TIMER_KEY);
                info!("[TaskRegistry] 全屏检测已停止");
            }
        }
        setting_keys::GLOBAL_VOLUME => {
            // 音量是全局字段，Manager 的 reconcile 会 diff 出 VolumeChanged，
            // 一次派发同时更新 Native renderer 与广播到所有 WebView 窗口。
            let mut guard = svc.ctx.unified_manager.lock().await;
            if let Err(e) = guard.reconcile(ReconcileScope::All).await {
                warn!("[TaskRegistry] 音量 reconcile 失败: {}", e);
            } else {
                info!("[TaskRegistry] 音量已更新: {}", value);
            }
        }
        setting_keys::DISPLAY_MODE => {
            apply_display_mode_side_effect(svc, value, monitor_id).await;
        }
        setting_keys::LANGUAGE => {
            let locale = Locale::parse(Some(value));
            let rows = scene_service::get_all(&svc.ctx.db).await.unwrap_or_default();
            let summaries = scene::list_scenes_from_db(rows);
            tray::refresh_tray_menu(&svc.ctx.app_handle, &summaries, locale);
            info!("[TaskRegistry] 语言变更，已刷新托盘菜单: {:?}", locale);
        }
        setting_keys::SHORTCUT_NEXT_WALLPAPER
        | setting_keys::SHORTCUT_PREV_WALLPAPER
        | setting_keys::SHORTCUT_TOGGLE_PAUSE
        | setting_keys::SHORTCUT_OPEN_MAIN
        | setting_keys::SHORTCUT_TOGGLE_FAVORITE => {
            // 键位已写入 DB，整组重注册使新键位即时生效、旧键位失效
            global_shortcut::reregister_all(&svc.ctx.app_handle).await;
            info!("[TaskRegistry] 快捷键 {} 变更，已触发重注册", key);
        }
        _ => {}
    }
}

/// display_mode 变更副作用：
/// 1. 写 DB 同步配置（无锁）；
/// 2. 单独持 `unified_manager` 锁做一次 reconcile(All) 并释放；
/// 3. 短暂持 `scheduler` 锁按新模式启停轮播定时器。
async fn apply_display_mode_side_effect(
    svc: &AppServices<'_>,
    display_mode: &str,
    monitor_id: Option<&str>,
) {
    info!("[TaskRegistry] display_mode 变更: {}", display_mode);

    // 同步组只启一个 timer、独立模式每屏一个，牌堆 key 的映射整体改变。
    // 清空后下一次消费会按新的 carousel_key 以当前显示图为锚重建。
    svc.ctx.play_queues().clear();

    let db = svc.ctx.db.clone();
    let configs = match monitor_config_service::get_all(&db).await {
        Ok(c) => c,
        Err(e) => {
            warn!("[TaskRegistry] 获取 monitor configs 失败: {}", e);
            return;
        }
    };

    let active_configs: Vec<_> = configs.iter().filter(|c| c.active).collect();
    if active_configs.is_empty() {
        return;
    }

    // mirror/extend：以基准屏配置单事务同步到所有从属屏，再触发一次 reconcile。
    // independent：DB 无批量变更，直接触发一次 reconcile 让所有屏按新 is_sync 重下发。
    let default_primary = if monitor_config_service::is_sync_mode(display_mode) {
        monitor_config_service::sync_group_primary(&db)
            .await
            .ok()
            .flatten()
            .unwrap_or_default()
    } else {
        String::new()
    };

    if monitor_config_service::is_sync_mode(display_mode) {
        let primary_mid = monitor_id.unwrap_or(default_primary.as_str());
        if let Some(source) = active_configs.iter().find(|c| c.monitor_id == primary_mid) {
            let targets: Vec<String> = active_configs
                .iter()
                .filter(|c| c.monitor_id != primary_mid)
                .map(|c| c.monitor_id.clone())
                .collect();
            if let Err(e) =
                monitor_config_service::update_monitors_batch(&db, source, &targets).await
            {
                warn!("[TaskRegistry] 批量同步配置失败: {}", e);
                return;
            }
        }
    }

    {
        let mut guard = svc.ctx.unified_manager.lock().await;
        if let Err(e) = guard.reconcile(ReconcileScope::All).await {
            warn!("[TaskRegistry] display_mode reconcile 失败: {}", e);
        }
    }

    // 仅在最后短暂获取 scheduler 锁更新轮播定时器；提前计算 DB 条件减少持锁时长。
    match display_mode {
        "independent" => {
            let mut to_spawn = Vec::new();
            for config in &active_configs {
                if monitor_config_service::should_start_timer(config) {
                    if let Some(cid) = config.collection_id {
                        if let Ok(true) = collection_service::has_enough_wallpapers(&db, cid).await
                        {
                            to_spawn.push(config.monitor_id.clone());
                        }
                    }
                }
            }
            let mut guard = svc.scheduler.lock().await;
            let mut fx = AppEffects::new(svc.ctx, &mut guard);
            for mid in to_spawn {
                let key = carousel_key(&mid);
                if !fx.is_running(&key) {
                    fx.spawn(key, CarouselTask { monitor_id: mid.clone() });
                    info!("[TaskRegistry] 恢复定时器: {}", mid);
                }
            }
        }
        "mirror" | "extend" => {
            let primary_mid = monitor_id.unwrap_or(default_primary.as_str());
            let primary_config = active_configs.iter().find(|c| c.monitor_id == primary_mid);
            let primary_should_run = if let Some(source) = primary_config {
                if monitor_config_service::should_start_timer(source) {
                    if let Some(cid) = source.collection_id {
                        match collection_service::has_enough_wallpapers(&db, cid).await {
                            Ok(true) => true,
                            Ok(false) => false,
                            Err(e) => {
                                warn!("[TaskRegistry] 检查收藏夹失败: {}", e);
                                false
                            }
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            };

            let mut guard = svc.scheduler.lock().await;
            let mut fx = AppEffects::new(svc.ctx, &mut guard);
            // 定时器管理（Phase 3 范围排除）：仅保留主 monitor 的定时器
            for config in &active_configs {
                if config.monitor_id != primary_mid {
                    let key = carousel_key(&config.monitor_id);
                    if fx.is_running(&key) {
                        fx.stop(&key);
                        info!("[TaskRegistry] 停止从属定时器: {}", config.monitor_id);
                    }
                }
            }
            if let Some(source) = primary_config {
                let key = carousel_key(&source.monitor_id);
                if primary_should_run {
                    fx.restart(
                        key,
                        CarouselTask {
                            monitor_id: source.monitor_id.clone(),
                        },
                    );
                    info!("[TaskRegistry] 主定时器已启动: {}", source.monitor_id);
                } else {
                    fx.stop(&key);
                }
            }
        }
        _ => {}
    }
}
