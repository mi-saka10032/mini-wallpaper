use std::sync::Arc;

use log::warn;
use tauri::Manager;
use tokio::sync::Mutex;

use crate::context::AppContext;
use crate::entities::watched_folder;
use crate::platform::{global_shortcut, tray::register_tray};
use crate::tasks::registry::TaskRegistry;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

pub const AUTOSTART_ARG: &str = "--autostart";

/// 第二个实例启动时，聚焦已有窗口。
pub fn focus_existing_window(app: &tauri::AppHandle, _args: Vec<String>, _cwd: String) {
    let Some(window) = app.get_webview_window("main") else {
        warn!("[SingleInstance] 主窗口不存在，无法聚焦");
        return;
    };
    if let Err(error) = window.unminimize() {
        warn!("[SingleInstance] 取消最小化失败: {error}");
    }
    if let Err(error) = window.show() {
        warn!("[SingleInstance] 显示主窗口失败: {error}");
    }
    if let Err(error) = window.set_focus() {
        warn!("[SingleInstance] 聚焦主窗口失败: {error}");
    }
}

pub fn init(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    register_logger(app)?;
    register_runtime_state(app)?;
    spawn_tray(app);
    register_shortcuts(app);
    hide_main_on_autostart(app)?;
    spawn_trash_purge(app);
    start_monitor_hotplug(app);
    spawn_manager_init(app);
    start_watched_folders(app);
    Ok(())
}

/// 启动编排：重放 asset scope（进程内存态，重启即丢）+ 起后台轮询任务。
fn start_watched_folders(app: &mut tauri::App) {
    let ctx = app.state::<Arc<AppContext>>().inner().clone();
    let handle = app.handle().clone();
    if let Err(e) =
        tauri::async_runtime::block_on(crate::platform::asset_scope::restore(&handle, &ctx.db))
    {
        warn!("[Watched] 启动重放 asset scope 失败: {e:#}");
    }

    // 每个 enabled=1 的目录各自一个 task，key = watched_scan:{folder_id}；
    // TaskRegistry 同 key 幂等，启动时注册表为空无需额外判断。
    // task 注册不依赖后续 setup 步骤：转 spawn，避免阻塞启动。
    let registry = app.state::<Arc<Mutex<TaskRegistry>>>().inner().clone();
    tauri::async_runtime::spawn(async move {
        let folders = watched_folder::Entity::find()
            .filter(watched_folder::Column::Enabled.eq(1))
            .filter(watched_folder::Column::Valid.eq(1))
            .all(&ctx.db)
            .await
            .unwrap_or_default();
        let mut reg = registry.lock().await;
        for folder in folders {
            reg.spawn(
                crate::tasks::watched_folder::watched_scan_key(folder.id),
                crate::tasks::watched_folder::WatchedFolderTask {
                    folder_id: folder.id,
                    interval_ms: folder.scan_interval_ms as i64,
                },
            );
        }
    });
}

/// `tauri dev` 是 debug 构建，日志走控制台，默认 info，可用 `RUST_LOG` 覆盖。
/// `tauri build` 是 release，启动时创建 `logs/error.log`，只追加 error。
/// 目录或文件创建失败时退回控制台，不阻止应用启动。
/// 编译期剔除见 Cargo.toml，这里只负责运行时写入 error.log。
fn register_logger(app: &tauri::App) -> tauri::Result<()> {
    let is_dev = cfg!(debug_assertions);

    if !is_dev {
        let open_release_log = || -> Option<std::fs::File> {
            let app_data_dir = app.handle().path().app_data_dir().ok()?;
            let log_dir = app_data_dir.join("logs");
            std::fs::create_dir_all(&log_dir).ok()?;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_dir.join("error.log"))
                .ok()
        };

        if let Some(file) = open_release_log() {
            env_logger::Builder::new()
                .target(env_logger::Target::Pipe(Box::new(file)))
                .filter_level(log::LevelFilter::Error)
                .init();
            return Ok(());
        }
    }

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    Ok(())
}

/// 注册 AppContext 与 TaskRegistry。数据库连接在 AppContext 内部完成。
fn register_runtime_state(app: &mut tauri::App) -> tauri::Result<()> {
    let handle = app.handle();

    let ctx: Arc<AppContext> = Arc::new(
        tauri::async_runtime::block_on(async { AppContext::new(handle.clone()).await }).map_err(
            |error| {
                log::error!("[Setup] 数据库初始化失败: {error:#}");
                error
            },
        )?,
    );
    app.manage(ctx.clone());

    // TaskRegistry 持有同一份 Arc<AppContext>，后台任务无需再反查 AppHandle state。
    let registry: Arc<Mutex<TaskRegistry>> = Arc::new(Mutex::new(TaskRegistry::new(ctx.clone())));
    app.manage(registry);
    Ok(())
}

/// 开机自启时主窗口直接进托盘。
fn hide_main_on_autostart(app: &tauri::App) -> tauri::Result<()> {
    if !std::env::args().any(|arg| arg == AUTOSTART_ARG) {
        return Ok(());
    }
    app.get_webview_window("main")
        .ok_or(tauri::Error::WindowNotFound)?
        .hide()?;
    Ok(())
}

/// 托盘注册转 spawn：用户不会在启动瞬间点托盘；
/// 失败只 warn 不中止启动（托盘可用性不该阻止主应用）。
/// refresh_tray_menu 已有「托盘未注册则跳过」兜底。
fn spawn_tray(app: &tauri::App) {
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = register_tray(&handle).await {
            warn!("[Setup] 托盘注册失败: {e:#}");
        }
    });
}

/// 快捷键要读数据库键位，并派发到 TaskRegistry，所以放在两者注册之后。
///
/// 用 spawn 而非 block_on：注册所需的 AppContext / TaskRegistry / 快捷键 plugin
/// 在调用本函数时已全部就绪，后续 setup 步骤也不依赖「键位已注册」，
/// 因此无需阻塞启动。代价是进入事件循环后的极短窗口内按键可能无响应，
/// 注册完成后即恢复；单个键位失败仍由 register_default_shortcuts 内部 warn。
fn register_shortcuts(app: &tauri::App) {
    let app_handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        global_shortcut::register_default_shortcuts(&app_handle).await;
    });
}

/// 在事件循环启动后异步初始化 Manager（显示器枚举 + 建窗 + 桌面嵌入）。
///
/// 必须在 `setup` 返回之后执行：嵌入用 SendMessageTimeoutW 与 Progman 通信，
/// setup 阶段事件循环未启动会阻塞（实机错误1）。
fn spawn_manager_init(app: &tauri::App) {
    let app_handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        app_handle.state::<Arc<AppContext>>().init_manager().await;
    });
}

/// 启动显示器热插拔监听（M20）。
///
/// WndProc 回调只向 bounded(1) channel 投信（重复信号源头合并）；
/// 异步侧做 300ms debounce + 1s 上限后调用 `sync_monitors_from_system()`，
/// 完成 DB → slot → reconcile 闭环。
/// 非 Windows 平台无 Win32 消息源，直接返回。
#[cfg(target_os = "windows")]
fn start_monitor_hotplug(app: &tauri::App) {
    use std::time::Duration;

    let app_handle = app.handle().clone();
    let (tx, mut rx) = tokio::sync::mpsc::channel::<()>(1);
    if !crate::platform::windows::monitor_hotplug::start(&app_handle, tx) {
        return;
    }

    // 主窗口销毁前还原 WndProc：必须在 HWND 仍有效时调用，
    // 否则 HWND 被系统回收复用后残留表项会引发野指针跳转。
    if let Some(window) = app_handle.get_webview_window("main") {
        window.on_window_event(|event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                crate::platform::windows::monitor_hotplug::stop();
            }
        });
    }

    tauri::async_runtime::spawn(async move {
        use tokio::time::Instant;

        const DEBOUNCE: Duration = Duration::from_millis(300);
        // 纯 trailing debounce 在持续抖动下会无限推迟同步；设上限保证必达。
        const MAX_WAIT: Duration = Duration::from_secs(1);

        let app_ctx = app_handle.state::<Arc<AppContext>>();
        while rx.recv().await.is_some() {
            let started = Instant::now();
            loop {
                let elapsed = started.elapsed();
                if elapsed >= MAX_WAIT {
                    break;
                }
                let wait = DEBOUNCE.min(MAX_WAIT - elapsed);
                match tokio::time::timeout(wait, rx.recv()).await {
                    Ok(Some(_)) => continue, // 合并连发
                    Ok(None) => return,      // channel 关闭（应用退出）
                    Err(_) => break,         // 静默期到或达到上限，执行同步
                }
            }
            let mut manager = app_ctx.unified_manager.lock().await;
            if let Err(e) = manager.sync_monitors_from_system().await {
                log::warn!("[MonitorHotplug] 显示器同步失败: {:#}", e);
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn start_monitor_hotplug(_app: &tauri::App) {}

/// 启动后扫一次过期回收站，不阻塞启动。失败只记日志。
fn spawn_trash_purge(app: &tauri::App) {
    let app_handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        // 入口层取一次共享状态，service 内部零反查。
        let ctx = app_handle.state::<Arc<AppContext>>();
        crate::application::trash_maintenance::purge_expired_on_startup(ctx.inner()).await;
    });
}
