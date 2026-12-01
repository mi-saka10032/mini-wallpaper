//! 目录监听命令层（薄壳：解包参数后委托 `application::watched_folder` / `watched_folder_service`）。

use std::sync::Arc;

use tauri::State;
use tokio::sync::Mutex;

use crate::application::{self, AppServices};
use crate::context::AppContext;
use crate::dto::watched_folder_dto::{
    AddWatchedFolderRequest, RemoveWatchedFolderRequest, SetActiveViewRequest,
    SetWatchedEnabledRequest, SetWatchedIntervalRequest, SyncWatchedFolderRequest,
};
use crate::dto::Validated;
use crate::services::watched_folder_service;
use crate::tasks::registry::TaskRegistry;

use super::error::CommandResult;

/// 监听目录列表（含失效条目，弹窗里提示用户）
#[tauri::command]
pub async fn list_watched_folders(
    ctx: State<'_, Arc<AppContext>>,
) -> CommandResult<Vec<watched_folder_service::WatchedFolderView>> {
    Ok(watched_folder_service::list(&ctx.db).await?)
}

/// opener 选中目录后调用：新建或重选失效路径后重新激活。
/// 返回新收藏夹 id、目录名与首次入库的数量/耗时，前端据此弹「手动更名」提示。
#[tauri::command]
pub async fn add_watched_folder(
    ctx: State<'_, Arc<AppContext>>,
    scheduler: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<AddWatchedFolderRequest>,
) -> CommandResult<watched_folder_service::AddWatchedFolderResult> {
    let svc = AppServices::new(ctx.inner(), scheduler.inner());
    Ok(application::watched_folder::add_folder(&svc, &req.path).await?)
}

/// 手动移除监听（不碰源目录里的文件）
#[tauri::command]
pub async fn remove_watched_folder(
    ctx: State<'_, Arc<AppContext>>,
    scheduler: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<RemoveWatchedFolderRequest>,
) -> CommandResult<()> {
    let svc = AppServices::new(ctx.inner(), scheduler.inner());
    application::watched_folder::remove_folder_and_stop(&svc, req.id).await?;
    Ok(())
}

/// 开启 / 关闭单个目录的后台扫描：只写 DB + 起停对应 task，不触发扫描。
#[tauri::command]
pub async fn set_watched_enabled(
    ctx: State<'_, Arc<AppContext>>,
    scheduler: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<SetWatchedEnabledRequest>,
) -> CommandResult<()> {
    let svc = AppServices::new(ctx.inner(), scheduler.inner());
    application::watched_folder::set_enabled(&svc, req.id, req.enabled).await?;
    Ok(())
}

/// 修改某目录的扫描周期（毫秒）：写 DB 并重启该 task，重启后重新计时。
#[tauri::command]
pub async fn set_watched_interval(
    ctx: State<'_, Arc<AppContext>>,
    scheduler: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<SetWatchedIntervalRequest>,
) -> CommandResult<i64> {
    let svc = AppServices::new(ctx.inner(), scheduler.inner());
    Ok(application::watched_folder::set_interval(&svc, req.id, req.interval_ms).await?)
}

/// 进入监听夹 / 手动刷新：强制同步并返回本次变更统计，视频抽帧由后端自行完成。
/// 路径失效时上抛 `WATCHED_PATH_INVALID`，前端 toast + activeId=0 + 刷新 collections。
#[tauri::command]
pub async fn sync_watched_folder(
    ctx: State<'_, Arc<AppContext>>,
    req: Validated<SyncWatchedFolderRequest>,
) -> CommandResult<watched_folder_service::SyncReport> {
    let started = std::time::Instant::now();
    let report =
        application::watched_folder::sync_by_collection(ctx.inner(), req.collection_id).await?;
    log::info!(
        "[Watched] manual refresh collection={} added={} updated={} removed={} elapsed={:?}",
        req.collection_id,
        report.added,
        report.updated,
        report.removed,
        started.elapsed()
    );
    Ok(report)
}

/// 主窗口切换视图：停掉当前夹的 task，其余缺失的补齐；不动 DB 的 enabled。
#[tauri::command]
pub async fn set_active_view(
    ctx: State<'_, Arc<AppContext>>,
    scheduler: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<SetActiveViewRequest>,
) -> CommandResult<()> {
    let svc = AppServices::new(ctx.inner(), scheduler.inner());
    application::watched_folder::set_active_view(&svc, req.active_id).await?;
    Ok(())
}
