//! 目录监听的任务编排用例。
//!
//! 只有「跨多方」的操作才放这里：查 DB 遍历所有目录 + 启停多个 task。
//! 单目录一对一操作（如 set_watched_interval）留在 command 层即可，
//! 不必为了分层而套一层用例。

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use tauri::Manager;
use tokio::sync::Mutex;

use super::{video_thumbnail, AppServices};
use crate::context::AppContext;
use crate::entities::watched_folder;
use crate::services::watched_folder_service;
use crate::tasks::registry::TaskRegistry;
use crate::tasks::watched_folder::{watched_scan_key, WatchedFolderTask};

/// 从 DB 读所有开启监听的目录，补齐缺失的 task；已存在的 task 不动，
/// 以免打乱其 sleep 计时。`skip_folder_id` 用于进夹时暂停当前夹。
pub async fn ensure_tasks(
    registry: &Arc<Mutex<TaskRegistry>>,
    ctx: &AppContext,
    skip_folder_id: Option<i32>,
) -> Result<()> {
    let folders = watched_folder::Entity::find()
        .filter(watched_folder::Column::Enabled.eq(1))
        .filter(watched_folder::Column::Valid.eq(1))
        .all(&ctx.db)
        .await?;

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
    Ok(())
}

/// 主窗口切换视图：查当前夹对应的 folder，然后停它 + 补齐其余。
/// 不动 DB 的 enabled（重启后状态不丢）。
pub async fn set_active_view(svc: &AppServices<'_>, active_id: i32) -> Result<()> {
    let skip = if active_id > 0 {
        watched_folder::Entity::find()
            .filter(watched_folder::Column::CollectionId.eq(active_id))
            .one(&svc.ctx.db)
            .await?
            .map(|f| f.id)
    } else {
        None
    };
    ensure_tasks(svc.scheduler, svc.ctx, skip).await
}

// ==================== ctx 编排：service 只做 DB，这里补副作用 ====================

use super::effects::watched as watched_effects;

/// app data 下的缩略图目录。
fn thumbnails_dir(ctx: &AppContext) -> Result<PathBuf> {
    Ok(ctx.app_handle.path().app_data_dir()?.join("thumbnails"))
}

/// app data 下的监听源文件模拟回收站目录（非 Windows）。
fn watched_trash_dir(ctx: &AppContext) -> Result<PathBuf> {
    Ok(ctx.app_handle.path().app_data_dir()?.join("watched-trash"))
}

/// 新建 / 重选：授权 → DB 建夹建行 → 首次同步 → emit。
/// 授权必须在写库之前：scope 失败不能留下半截状态。
pub async fn create_or_reactivate(
    ctx: &AppContext,
    path: &str,
) -> Result<watched_folder_service::AddWatchedFolderResult> {
    let canonical = crate::services::watched_folder_service::canonicalize_dir(path)?;
    // 「移除时不 forbid」的语义见 service::remove_folder 注释。
    crate::platform::asset_scope::grant(&ctx.app_handle, &canonical)?;

    let mut result = watched_folder_service::create_folder(&ctx.db, &canonical).await?;
    let report = match watched_folder_service::sync_folder(
        &ctx.db,
        &ctx.watched_syncing,
        &thumbnails_dir(ctx)?,
        result.folder_id,
    )
    .await
    {
        Ok(report) => report,
        Err(e)
            if e.to_string()
                .contains(watched_folder_service::ERR_PATH_INVALID) =>
        {
            // 极端边界：canonicalize 成功但 scan 前目录消失，
            // 走完整失效链路避免留下 valid=1 的空夹。
            invalidate_folder(ctx, result.folder_id).await?;
            return Err(e);
        }
        Err(e) => return Err(e),
    };
    result.image_count = report.added.saturating_sub(report.new_videos.len());
    result.video_count = report.new_videos.len();
    video_thumbnail::await_video_thumbnails(ctx, report.new_videos.clone()).await;
    result.report = report;
    if result.report.removed > 0 {
        watched_effects::reconcile(ctx).await;
    }
    watched_effects::emit_changed(&ctx.app_handle, None);
    Ok(result)
}

/// 手动移除：DB 清理 + 删缩略图 + reconcile + emit。
pub async fn remove_folder(ctx: &AppContext, folder_id: i32) -> Result<()> {
    let collection_id = watched_folder::Entity::find_by_id(folder_id)
        .one(&ctx.db)
        .await?
        .map(|f| f.collection_id)
        .unwrap_or(None);
    let thumbs = watched_folder_service::remove_folder(&ctx.db, folder_id).await?;
    for path in thumbs {
        if let Err(e) = std::fs::remove_file(&path) {
            log::warn!("[Watched] 清理缩略图失败 {path:?}: {e}");
        }
    }
    watched_effects::reconcile(ctx).await;
    watched_effects::emit_changed(&ctx.app_handle, collection_id);
    Ok(())
}

/// 路径失效：DB 清理 + 删缩略图 + reconcile + emit。
pub async fn invalidate_folder(ctx: &AppContext, folder_id: i32) -> Result<()> {
    let collection_id = watched_folder::Entity::find_by_id(folder_id)
        .one(&ctx.db)
        .await?
        .map(|f| f.collection_id)
        .unwrap_or(None);
    let thumbs = watched_folder_service::invalidate_folder(&ctx.db, folder_id).await?;
    for path in thumbs {
        if let Err(e) = std::fs::remove_file(&path) {
            log::warn!("[Watched] 清理缩略图失败 {path:?}: {e}");
        }
    }
    watched_effects::reconcile(ctx).await;
    watched_effects::emit_changed(&ctx.app_handle, collection_id);
    Ok(())
}

/// 后台探测一轮：失效时走带副作用的 invalidate，正常走纯 DB sync。
pub async fn probe_and_sync_one(
    ctx: &AppContext,
    folder_id: i32,
) -> Result<watched_folder_service::SyncReport> {
    let folder = watched_folder::Entity::find_by_id(folder_id)
        .one(&ctx.db)
        .await?;
    let Some(folder) = folder else {
        return Ok(watched_folder_service::SyncReport::default());
    };
    if folder.valid == 0 || folder.enabled == 0 {
        return Ok(watched_folder_service::SyncReport::default());
    }
    if !std::path::Path::new(&folder.path).is_dir() {
        log::warn!("[Watched] 目录失效，清库删夹: {}", folder.path);
        invalidate_folder(ctx, folder.id).await?;
        return Ok(watched_folder_service::SyncReport::default());
    }
    let report = watched_folder_service::sync_folder(
        &ctx.db,
        &ctx.watched_syncing,
        &thumbnails_dir(ctx)?,
        folder.id,
    )
    .await?;
    if report.removed > 0 {
        watched_effects::reconcile(ctx).await;
    }
    video_thumbnail::schedule_video_thumbnails(ctx, report.new_videos.clone());
    Ok(report)
}

/// 手动 / 进夹刷新：纯 DB sync + reconcile。
pub async fn sync_by_collection(
    ctx: &AppContext,
    collection_id: i32,
) -> Result<watched_folder_service::SyncReport> {
    let result = watched_folder_service::sync_by_collection(
        &ctx.db,
        &ctx.watched_syncing,
        &thumbnails_dir(ctx)?,
        collection_id,
    )
    .await;
    let report = match result {
        Ok(report) => report,
        Err(e)
            if e.to_string()
                .contains(watched_folder_service::ERR_PATH_INVALID) =>
        {
            // 后台探测之外，进夹时也可能第一次发现路径失效：
            // 这里补上完整失效链路（清库 + reconcile + emit），再上抛原错误。
            if let Some(folder) = watched_folder::Entity::find()
                .filter(watched_folder::Column::CollectionId.eq(collection_id))
                .one(&ctx.db)
                .await?
            {
                invalidate_folder(ctx, folder.id).await?;
            }
            return Err(e);
        }
        Err(e) => return Err(e),
    };
    if report.removed > 0 {
        watched_effects::reconcile(ctx).await;
    }
    // 进夹 / 手动 refresh：等待抽帧完成再返回，封面随本次 refresh 可见。
    video_thumbnail::await_video_thumbnails(ctx, report.new_videos.clone()).await;
    Ok(report)
}

/// 源文件移入回收站：路径由 AppContext 计算，service 只做文件操作。
pub async fn recycle_source_file(ctx: &AppContext, path: &std::path::Path) -> Result<()> {
    watched_folder_service::recycle_source_file(&watched_trash_dir(ctx)?, path).await
}
