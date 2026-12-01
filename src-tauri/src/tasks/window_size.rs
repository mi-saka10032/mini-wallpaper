//! 主窗口宽高持久化任务
//!
//! 负责启动恢复主窗口逻辑宽高，以及在窗口缩放时经 500ms 尾防抖落盘到 `app_settings`：
//! - 仅持久化普通态逻辑宽高（不保存 maximized / visible / position），
//!   兼容 `--autostart` 进托盘与跨 DPI 换屏。
//! - 后台防抖写库循环由 `WindowSizeTask` 实现 `TaskSpawner` 并注册进 `TaskRegistry`，
//!   导入备份触发 `stop_all()` 时会一并安全中止，避免写库与换库文件竞态。

use std::sync::Arc;
use std::time::Duration;

use log::warn;
use tauri::Manager;
use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;

use crate::context::AppContext;
use crate::dto::app_setting_dto::keys as setting_keys;
use crate::services::app_setting_service;
use crate::tasks::registry::TaskRegistry;
use crate::tasks::{TaskDeps, TaskSpawner};

/// 主窗口宽高持久化任务在 `TaskRegistry` 中的 key
pub const WINDOW_SIZE_TASK_KEY: &str = "main_window_size";

/// 主窗口最小逻辑尺寸（与 `tauri.conf.json` 的 `minWidth` / `minHeight` 一致）
const MIN_MAIN_WIDTH: u32 = 800;
const MIN_MAIN_HEIGHT: u32 = 600;

/// 拖动缩放停手后等待落库的尾防抖时长
const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

/// 主窗口宽高防抖持久化任务，实现 `TaskSpawner` 由 `TaskRegistry` 统一管理生命周期。
pub struct WindowSizeTask {
    rx: watch::Receiver<Option<(u32, u32)>>,
    last_persisted: Option<(u32, u32)>,
}

impl TaskSpawner for WindowSizeTask {
    fn spawn(mut self, deps: TaskDeps) -> JoinHandle<()> {
        let ctx = deps.ctx;

        tokio::spawn(async move {
            loop {
                if self.rx.changed().await.is_err() {
                    break;
                }
                let mut closed = false;
                loop {
                    match tokio::time::timeout(SAVE_DEBOUNCE, self.rx.changed()).await {
                        Ok(Ok(())) => continue,
                        Ok(Err(_)) => {
                            closed = true;
                            break;
                        }
                        Err(_) => break,
                    }
                }
                let latest = *self.rx.borrow_and_update();
                if let Some((w, h)) = latest {
                    if self.last_persisted != Some((w, h)) {
                        let value = format!("{w}x{h}");
                        if let Err(e) = app_setting_service::set(
                            &ctx.db,
                            setting_keys::MAIN_WINDOW_SIZE,
                            &value,
                        )
                        .await
                        {
                            warn!("[WindowSize] 保存主窗口尺寸失败: {e:#}");
                        } else {
                            self.last_persisted = Some((w, h));
                        }
                    }
                }
                if closed {
                    break;
                }
            }
        })
    }
}

/// 解析持久化格式 `"{width}x{height}"`；格式异常或非正数返回 `None`。
fn parse_window_size(raw: &str) -> Option<(u32, u32)> {
    let (w, h) = raw.trim().split_once('x')?;
    let width: u32 = w.parse().ok()?;
    let height: u32 = h.parse().ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

/// 将历史逻辑宽高钳制在最小尺寸与当前显示器工作区之间，防止换小屏后撑出边界。
fn clamp_window_size(window: &tauri::WebviewWindow, width: u32, height: u32) -> (u32, u32) {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten());

    if let Some(monitor) = monitor {
        let scale = monitor.scale_factor();
        if scale > 0.0 {
            let work = monitor.work_area().size.to_logical::<f64>(scale);
            let max_w = (work.width.floor() as u32).max(MIN_MAIN_WIDTH);
            let max_h = (work.height.floor() as u32).max(MIN_MAIN_HEIGHT);
            return (
                width.clamp(MIN_MAIN_WIDTH, max_w),
                height.clamp(MIN_MAIN_HEIGHT, max_h),
            );
        }
    }

    (width.max(MIN_MAIN_WIDTH), height.max(MIN_MAIN_HEIGHT))
}

/// 启动阶段同步恢复主窗口宽高，挂载缩放事件监听，并将防抖落盘任务注册进 `TaskRegistry`。
pub fn register_window_state_persistent(app: &tauri::App) {
    let Some(window) = app.get_webview_window("main") else {
        warn!("[WindowSize] 主窗口不存在，跳过尺寸恢复与监听");
        return;
    };

    let ctx = app.state::<Arc<AppContext>>().inner().clone();
    let saved = tauri::async_runtime::block_on(app_setting_service::get(
        &ctx.db,
        setting_keys::MAIN_WINDOW_SIZE,
    ))
    .ok()
    .flatten()
    .and_then(|raw| parse_window_size(&raw));

    let mut last_persisted = saved;
    if let Some((w, h)) = saved {
        let (clamped_w, clamped_h) = clamp_window_size(&window, w, h);
        if let Err(e) = window.set_size(tauri::LogicalSize::new(
            f64::from(clamped_w),
            f64::from(clamped_h),
        )) {
            warn!("[WindowSize] 恢复主窗口尺寸失败: {e}");
        } else {
            let _ = window.center();
            last_persisted = Some((clamped_w, clamped_h));
        }
    } else if let (Ok(size), Ok(scale)) = (window.inner_size(), window.scale_factor()) {
        if scale > 0.0 {
            let logical = size.to_logical::<f64>(scale);
            last_persisted = Some((logical.width.round() as u32, logical.height.round() as u32));
        }
    }

    let (tx, rx) = watch::channel::<Option<(u32, u32)>>(None);
    let window_for_event = window.clone();
    window.on_window_event(move |event| {
        let tauri::WindowEvent::Resized(physical) = event else {
            return;
        };
        if physical.width == 0 || physical.height == 0 {
            return;
        }
        if window_for_event.is_minimized().unwrap_or(false)
            || window_for_event.is_maximized().unwrap_or(false)
        {
            return;
        }
        let scale = window_for_event.scale_factor().unwrap_or(1.0);
        if scale <= 0.0 {
            return;
        }
        let logical = physical.to_logical::<f64>(scale);
        let width = logical.width.round() as u32;
        let height = logical.height.round() as u32;
        if width >= MIN_MAIN_WIDTH && height >= MIN_MAIN_HEIGHT {
            tx.send_replace(Some((width, height)));
        }
    });

    // `setup::init` 运行在主线程同步上下文；经 `block_on` 进入 Tokio runtime 后再由
    // `TaskRegistry::spawn` 调用 `tokio::spawn`，确保注册即时完成且不触发无 reactor panic。
    let registry = app.state::<Arc<Mutex<TaskRegistry>>>().inner().clone();
    tauri::async_runtime::block_on(async move {
        registry.lock().await.spawn(
            WINDOW_SIZE_TASK_KEY.to_string(),
            WindowSizeTask { rx, last_persisted },
        );
    });
}
