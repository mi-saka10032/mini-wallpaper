//! 目录监听的 UI 副作用：reconcile + 变更事件。
//!
//! 从 `application/watched_folder.rs` 抽出来，让「写库后必须调用的收尾」
//! 和项目其它 effect 一样收敛在 effects 模块下，避免每个用例各写一份。
//! 不依赖 TaskRegistry，因此是自由函数而非 `AppEffects` 方法。

use serde::Serialize;
use tauri::Emitter;

use crate::context::unified_manager::ReconcileScope;
use crate::context::AppContext;

const EVENT_WATCHED_CHANGED: &str = "watched-folders-changed";

#[derive(Clone, Serialize)]
struct WatchedChangedPayload {
    invalidated_collection_id: Option<i32>,
}

/// 监听链路改动引用后的统一收尾：一次 reconcile 覆盖全部屏并通知 config 刷新。
pub async fn reconcile(ctx: &AppContext) {
    let mut guard = ctx.unified_manager.lock().await;
    if let Err(e) = guard.reconcile(ReconcileScope::All).await {
        log::warn!("[Watched] reconcile 失败: {e}");
    }
    guard.notify_config_refreshed();
}

/// 通知前端刷新 collections / 壁纸视图；`invalidated_collection_id`
/// 非空表示这个夹刚被删（失效/移除），前端据此在 activeId 正指向它时回本地栏。
pub fn emit_changed(app: &tauri::AppHandle, invalidated_collection_id: Option<i32>) {
    if let Err(e) = app.emit(
        EVENT_WATCHED_CHANGED,
        WatchedChangedPayload {
            invalidated_collection_id,
        },
    ) {
        log::warn!("[Watched] emit 失败: {e}");
    }
}
