//! 系统托盘图标、菜单及交互事件
//!
//! 托盘菜单是 [`Action`] 体系的第三个触发源（与全局快捷键、前端命令并列）。
//! 菜单项点击统一走 `application::actions::dispatch_action`，保证行为一致。
//!
//! ## 菜单结构（精简后）
//!
//! ```text
//! 下一张 / 上一张 / 暂停 / 收藏当前
//! ───────── 唯一 divider ─────────
//! 场景 ▸ 已保存的场景（有几个列几个；无场景时一个禁用占位）
//! 退出
//! ```
//!
//! 左键单击托盘图标仍直接显示主窗口，菜单里不再单列「显示主窗口」。
//!
//! ## 动态场景子菜单
//!
//! 场景的名称与数量由用户随时增删改，因此托盘菜单必须能在启动后更新。
//! Tauri 2 提供 `TrayIcon::set_menu`：按最新列表重新构造一份 `Menu` 再替换即可，
//! **不需要销毁并重建托盘图标**，图标与全局 `on_menu_event` 处理器都保持原样。
//!
//! 注意 Linux 文档标注「菜单一旦设置不可替换、只能改内容」；本项目是
//! Windows-only，走 set_menu 没问题，若将来跨平台需改为原地 append/remove。
//!
//! 场景项 id 形如 `scene_<id>`，在全局 handler 的兜底分支里解析；
//! 其它窗口的菜单事件同样会经过该 handler，必须静默忽略而非误解析。

use std::sync::Arc;

use log::{info, warn};
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};
use tokio::sync::Mutex;

use crate::application::{self, AppServices};
use crate::context::AppContext;
use crate::dto::action::Action;
use crate::dto::app_setting_dto::keys as setting_keys;
use crate::dto::scene_dto::SceneSummary;
use crate::services::{app_setting_service, scene_service};
use crate::tasks::registry::TaskRegistry;

// ==================== 常量 ====================

/// 固定托盘 id：运行时要靠它取回 handle 更新菜单。
pub const TRAY_ID: &str = "main";

const SCENE_PREFIX: &str = "scene_";
const ID_NEXT: &str = "tray_next";
const ID_PREV: &str = "tray_prev";
const ID_TOGGLE_PAUSE: &str = "tray_toggle_pause";
const ID_TOGGLE_FAVORITE: &str = "tray_toggle_favorite";
const ID_QUIT: &str = "tray_quit";
const ID_SCENE_EMPTY: &str = "tray_scene_empty";

// ==================== 托盘文案 i18n ====================

/// 托盘菜单语言（零依赖本地实现；缺失或未知值默认中文）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Locale {
    #[default]
    Zh,
    En,
}

impl Locale {
    /// 从 app_settings.language 解析语言；兼容存量 `"zh-CN"` 与前端 `"zh"` / `"en"`。
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some(s) if s.len() >= 2 && s[..2].eq_ignore_ascii_case("en") => Self::En,
            _ => Self::Zh,
        }
    }
}

struct TrayLabels {
    next: &'static str,
    prev: &'static str,
    toggle_pause: &'static str,
    toggle_favorite: &'static str,
    scenes: &'static str,
    scenes_empty: &'static str,
    quit: &'static str,
}

impl TrayLabels {
    const ZH: Self = Self {
        next: "下一张壁纸",
        prev: "上一张壁纸",
        toggle_pause: "暂停/恢复轮播",
        toggle_favorite: "收藏当前壁纸",
        scenes: "场景",
        scenes_empty: "（暂无场景）",
        quit: "退出",
    };

    const EN: Self = Self {
        next: "Next Wallpaper",
        prev: "Previous Wallpaper",
        toggle_pause: "Pause / Resume Rotation",
        toggle_favorite: "Favorite Current",
        scenes: "Scenes",
        scenes_empty: "(No Scenes)",
        quit: "Quit",
    };

    const fn for_locale(locale: Locale) -> &'static Self {
        match locale {
            Locale::Zh => &Self::ZH,
            Locale::En => &Self::EN,
        }
    }
}
// ==================== 公共入口 ====================

/// 注册托盘图标与初始菜单；`setup::init` 中 `register_runtime_state` 已先执行，DB 可用。
pub async fn register_tray(app: &tauri::AppHandle) -> anyhow::Result<()> {
    let icon = app
        .default_window_icon()
        .ok_or_else(|| anyhow::anyhow!("default window icon not found"))?
        .clone();

    let ctx = app.state::<Arc<AppContext>>();
    let rows = scene_service::get_all(&ctx.inner().db)
        .await
        .unwrap_or_default();
    let summaries = application::scene::list_scenes_from_db(rows);
    let lang = app_setting_service::get(&ctx.inner().db, setting_keys::LANGUAGE)
        .await
        .ok()
        .flatten();
    let locale = Locale::parse(lang.as_deref());
    let tray_menu = build_tray_menu(app, &summaries, locale)?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("Mini Wallpaper")
        .menu(&tray_menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let id = event.id.as_ref();
            let action = match id {
                ID_NEXT => Action::Next,
                ID_PREV => Action::Prev,
                ID_TOGGLE_PAUSE => Action::TogglePause,
                ID_TOGGLE_FAVORITE => Action::ToggleFavorite,
                ID_QUIT => Action::Quit,
                _ => {
                    // 动态场景项；其它窗口的菜单事件也会到这里，一律静默忽略。
                    let Some(scene_id) = id
                        .strip_prefix(SCENE_PREFIX)
                        .and_then(|raw| raw.parse::<i32>().ok())
                    else {
                        return;
                    };
                    Action::ApplyScene { scene_id }
                }
            };
            dispatch_tray_action(app, action);
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;

    Ok(())
}

/// 按最新场景列表与语言重建菜单并替换（不重建托盘图标、不重绑事件）。
///
/// 由 `application::scene`（场景变更）与 `application::effects::setting`（语言切换）
/// 成对传入 `scenes` + `locale`，防止两者互相覆盖。
pub fn refresh_tray_menu(app: &AppHandle, scenes: &[SceneSummary], locale: Locale) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        warn!("[Tray] 托盘尚未注册，跳过菜单刷新");
        return;
    };
    match build_tray_menu(app, scenes, locale) {
        Ok(menu) => {
            if let Err(e) = tray.set_menu(Some(menu)) {
                warn!("[Tray] 更新托盘菜单失败: {}", e);
            }
        }
        Err(e) => warn!("[Tray] 构造托盘菜单失败: {}", e),
    }
}

// ==================== 菜单构造 ====================

fn build_tray_menu(
    app: &AppHandle,
    scenes: &[SceneSummary],
    locale: Locale,
) -> tauri::Result<Menu<Wry>> {
    let labels = TrayLabels::for_locale(locale);
    let next_i = MenuItem::with_id(app, ID_NEXT, labels.next, true, None::<&str>)?;
    let prev_i = MenuItem::with_id(app, ID_PREV, labels.prev, true, None::<&str>)?;
    let pause_i = MenuItem::with_id(
        app,
        ID_TOGGLE_PAUSE,
        labels.toggle_pause,
        true,
        None::<&str>,
    )?;
    let favorite_i = MenuItem::with_id(
        app,
        ID_TOGGLE_FAVORITE,
        labels.toggle_favorite,
        true,
        None::<&str>,
    )?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_i = MenuItem::with_id(app, ID_QUIT, labels.quit, true, None::<&str>)?;

    // 有几个场景就列几个；动态项由 Vec 持有所有权，再取引用交给 Submenu。
    let mut scene_items: Vec<MenuItem<Wry>> = Vec::new();
    for scene in scenes {
        scene_items.push(MenuItem::with_id(
            app,
            format!("{SCENE_PREFIX}{}", scene.id),
            scene.name.as_str(),
            true,
            None::<&str>,
        )?);
    }
    // 空 Submenu 在部分平台显示异常，给一个禁用的占位项。
    let empty_i = MenuItem::with_id(
        app,
        ID_SCENE_EMPTY,
        labels.scenes_empty,
        false,
        None::<&str>,
    )?;

    let mut sub_items: Vec<&dyn IsMenuItem<Wry>> = Vec::new();
    for item in &scene_items {
        sub_items.push(item);
    }
    if scene_items.is_empty() {
        sub_items.push(&empty_i);
    }
    let scene_submenu = Submenu::with_items(app, labels.scenes, true, &sub_items)?;

    Menu::with_items(
        app,
        &[
            &next_i,
            &prev_i,
            &pause_i,
            &favorite_i,
            &sep,
            &scene_submenu,
            &quit_i,
        ],
    )
}

// ==================== 公共工具函数 ====================

/// 显示并聚焦主窗口（供 dispatcher 和托盘左键事件复用）
pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

// ==================== 内部工具 ====================

/// 异步派发 Action 到统一入口（与 global_shortcut 中的 dispatch_async 同构）
fn dispatch_tray_action(app: &AppHandle, action: Action) {
    info!("[Tray] 触发动作: {:?}", action);
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let scheduler_state = match app_handle.try_state::<Arc<Mutex<TaskRegistry>>>() {
            Some(s) => s,
            None => {
                warn!("[Tray] TaskRegistry 尚未注册，丢弃动作 {:?}", action);
                return;
            }
        };
        let ctx_state = match app_handle.try_state::<Arc<AppContext>>() {
            Some(s) => s,
            None => {
                warn!("[Tray] AppContext 尚未注册，丢弃动作 {:?}", action);
                return;
            }
        };
        let svc = AppServices::new(ctx_state.inner(), scheduler_state.inner());
        application::actions::dispatch_action(&svc, action).await;
    });
}

#[cfg(test)]
mod tests {
    use super::Locale;

    #[test]
    fn parse_defaults_to_zh_when_missing_or_unknown() {
        assert_eq!(Locale::parse(None), Locale::Zh);
        assert_eq!(Locale::parse(Some("")), Locale::Zh);
        assert_eq!(Locale::parse(Some("   ")), Locale::Zh);
        assert_eq!(Locale::parse(Some("zh")), Locale::Zh);
        assert_eq!(Locale::parse(Some("zh-CN")), Locale::Zh);
        assert_eq!(Locale::parse(Some("ja-JP")), Locale::Zh);
    }

    #[test]
    fn parse_recognizes_english_prefixes_case_insensitively() {
        assert_eq!(Locale::parse(Some("en")), Locale::En);
        assert_eq!(Locale::parse(Some("en-US")), Locale::En);
        assert_eq!(Locale::parse(Some("EN")), Locale::En);
        assert_eq!(Locale::parse(Some(" en-GB ")), Locale::En);
    }
}
