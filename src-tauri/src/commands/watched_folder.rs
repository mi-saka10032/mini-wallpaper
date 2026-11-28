//! 目录监听命令层。
//!
//! 所有写命令只调 `watched_folder_service`，不复用 `trash_batch` /
//! `delete_batch`（后者会 remove_file 源文件、走软删除语义）。
//! 后台扫描任务由 TaskRegistry 按 `watched_scan:{folder_id}` 单独管理，
//! 与 carousel 的启停范式一致。

use std::sync::Arc;

use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use tauri::State;
use tokio::sync::Mutex;

use crate::context::AppContext;
use crate::dto::watched_folder_dto::{
    AddWatchedFolderRequest, DeleteWatchedWallpapersRequest, RemoveWatchedFolderRequest,
    SetActiveViewRequest, SetWatchedEnabledRequest, SetWatchedIntervalRequest,
    SyncWatchedFolderRequest,
};
use crate::dto::Validated;
use crate::entities::watched_folder;
use crate::services::watched_folder_service;
use crate::tasks::registry::TaskRegistry;
use crate::tasks::watched_folder::{watched_scan_key, WatchedFolderTask};

use super::error::CommandResult;

/// 从 DB 读所有开启监听的目录，补齐缺失的 task；已存在的 task 不动，
/// 以免打乱其 sleep 计时。
async fn ensure_tasks(
    registry: &Arc<Mutex<TaskRegistry>>,
    ctx: &AppContext,
    skip_folder_id: Option<i32>,
) {
    let folders = watched_folder::Entity::find()
        .filter(watched_folder::Column::Enabled.eq(1))
        .filter(watched_folder::Column::Valid.eq(1))
        .all(&ctx.db)
        .await
        .unwrap_or_default();

    let mut reg = registry.lock().await;
    for folder in folders {
        let key = watched_scan_key(folder.id);
        if skip_folder_id == Some(folder.id) {
            reg.stop(&key);
            continue;
        }
        if !reg.is_running(&key) {
            reg.spawn(
                key,
                WatchedFolderTask {
                    folder_id: folder.id,
                    interval_ms: folder.scan_interval_ms as i64,
                },
            );
        }
    }
}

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
    registry: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<AddWatchedFolderRequest>,
) -> CommandResult<watched_folder_service::AddWatchedFolderResult> {
    let app_ctx: &AppContext = ctx.inner();
    let result = watched_folder_service::create_or_reactivate(app_ctx, &req.path).await?;
    // 新目录默认 enabled=0，因此这里不会有 task；仍调用一次保证状态一致。
    ensure_tasks(registry.inner(), app_ctx, None).await;
    Ok(result)
}

/// 手动移除监听（不碰源目录里的文件）
#[tauri::command]
pub async fn remove_watched_folder(
    ctx: State<'_, Arc<AppContext>>,
    registry: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<RemoveWatchedFolderRequest>,
) -> CommandResult<()> {
    let app_ctx: &AppContext = ctx.inner();
    registry.lock().await.stop(&watched_scan_key(req.id));
    watched_folder_service::remove_folder(app_ctx, req.id).await?;
    Ok(())
}

/// 开启 / 关闭单个目录的后台扫描：只写 DB + 起停对应 task，不触发扫描。
#[tauri::command]
pub async fn set_watched_enabled(
    ctx: State<'_, Arc<AppContext>>,
    registry: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<SetWatchedEnabledRequest>,
) -> CommandResult<()> {
    let app_ctx: &AppContext = ctx.inner();
    if req.enabled {
        let folder = watched_folder::Entity::find_by_id(req.id)
            .one(&app_ctx.db)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| anyhow::anyhow!("监听目录不存在"))?;
        if folder.valid != 1 {
            return Err("路径已失效，无法开启监听".into());
        }
    }
    watched_folder_service::set_enabled(&app_ctx.db, req.id, req.enabled).await?;

    let mut reg = registry.lock().await;
    let key = watched_scan_key(req.id);
    if req.enabled {
        if !reg.is_running(&key) {
            let folder = watched_folder::Entity::find_by_id(req.id)
                .one(&app_ctx.db)
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| anyhow::anyhow!("监听目录不存在"))?;
            reg.spawn(
                key,
                WatchedFolderTask {
                    folder_id: req.id,
                    interval_ms: folder.scan_interval_ms as i64,
                },
            );
        }
    } else {
        reg.stop(&key);
    }
    Ok(())
}

/// 修改某目录的扫描周期（毫秒）：写 DB 并重启该 task，重启后重新计时。
#[tauri::command]
pub async fn set_watched_interval(
    ctx: State<'_, Arc<AppContext>>,
    registry: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<SetWatchedIntervalRequest>,
) -> CommandResult<i64> {
    let app_ctx: &AppContext = ctx.inner();
    let value = watched_folder_service::set_interval(&app_ctx.db, req.id, req.interval_ms).await?;

    let mut reg = registry.lock().await;
    let key = watched_scan_key(req.id);
    if reg.is_running(&key) {
        reg.restart(
            key,
            WatchedFolderTask {
                folder_id: req.id,
                interval_ms: value,
            },
        );
    }
    Ok(value)
}

/// 进入监听夹 / 手动刷新：强制同步，返回本次新增的视频 id 供前端补抽帧。
/// 路径失效时上抛 `WATCHED_PATH_INVALID`，前端 toast + activeId=0 + 刷新 collections。
#[tauri::command]
pub async fn sync_watched_folder(
    ctx: State<'_, Arc<AppContext>>,
    registry: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<SyncWatchedFolderRequest>,
) -> CommandResult<watched_folder_service::SyncReport> {
    let app_ctx: &AppContext = ctx.inner();
    let started = std::time::Instant::now();
    let report = watched_folder_service::sync_by_collection(app_ctx, req.collection_id).await?;
    log::info!(
        "[Watched] manual refresh collection={} added={} updated={} removed={} elapsed={:?}",
        req.collection_id,
        report.added,
        report.updated,
        report.removed,
        started.elapsed()
    );
    // 手动刷新会写扫描时间，不重启 task，不影响其计时。
    let _ = registry;
    Ok(report)
}

/// 主窗口切换视图：停掉当前夹的 task，其余缺失的补齐；不动 DB 的 enabled。
#[tauri::command]
pub async fn set_active_view(
    ctx: State<'_, Arc<AppContext>>,
    registry: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<SetActiveViewRequest>,
) -> CommandResult<()> {
    let app_ctx: &AppContext = ctx.inner();
    let skip = if req.active_id > 0 {
        watched_folder::Entity::find()
            .filter(watched_folder::Column::CollectionId.eq(req.active_id))
            .one(&app_ctx.db)
            .await
            .ok()
            .flatten()
            .map(|f| f.id)
    } else {
        None
    };
    ensure_tasks(registry.inner(), app_ctx, skip).await;
    Ok(())
}

/// 监听壁纸删除：源文件移出 + 硬删 DB，逐条处理，返回实际成功数。
#[tauri::command]
pub async fn delete_watched_wallpapers(
    ctx: State<'_, Arc<AppContext>>,
    req: Validated<DeleteWatchedWallpapersRequest>,
) -> CommandResult<watched_folder_service::DeleteWatchedResult> {
    let app_ctx: &AppContext = ctx.inner();
    Ok(watched_folder_service::delete_watched_wallpapers(app_ctx, req.ids.clone()).await?)
}
