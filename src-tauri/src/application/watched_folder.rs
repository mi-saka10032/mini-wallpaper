//! 目录监听用例编排：授权、建夹、同步、启停/周期管理与失效清理。

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use tauri::Manager;
use tokio::sync::Mutex;

use super::effects::watched as watched_effects;
use super::{video_thumbnail, AppServices};
use crate::context::AppContext;
use crate::entities::watched_folder;
use crate::events::{TypedEmit, WallpapersChangedPayload};
use crate::platform::asset_scope;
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

/// app data 下的缩略图目录。
fn thumbnails_dir(ctx: &AppContext) -> Result<PathBuf> {
    Ok(ctx.app_handle.path().app_data_dir()?.join("thumbnails"))
}

/// 添加监听目录（新建或重选失效路径重新激活）并同步后台任务状态。
pub async fn add_folder(
    svc: &AppServices<'_>,
    path: &str,
) -> Result<watched_folder_service::AddWatchedFolderResult> {
    let result = create_or_reactivate(svc.ctx, path).await?;
    // 新目录默认 enabled=0，因此这里不会有 task；仍调用一次保证状态一致。
    ensure_tasks(svc.scheduler, svc.ctx, None).await?;
    Ok(result)
}

/// 手动移除监听目录：先停后台扫描 task，再清理 DB/缩略图并 reconcile + emit。
pub async fn remove_folder_and_stop(svc: &AppServices<'_>, folder_id: i32) -> Result<()> {
    svc.scheduler
        .lock()
        .await
        .stop(&watched_scan_key(folder_id));
    remove_folder(svc.ctx, folder_id).await
}

/// 开启 / 关闭单个目录的后台扫描：校验路径有效 → 写 DB → 起停对应 task（不立即触发扫描）。
pub async fn set_enabled(svc: &AppServices<'_>, folder_id: i32, enabled: bool) -> Result<()> {
    let interval_ms = if enabled {
        let folder = watched_folder::Entity::find_by_id(folder_id)
            .one(&svc.ctx.db)
            .await?
            .ok_or_else(|| anyhow!("监听目录不存在"))?;
        if folder.valid != 1 {
            bail!("路径已失效，无法开启监听");
        }
        Some(folder.scan_interval_ms as i64)
    } else {
        None
    };

    watched_folder_service::set_enabled(&svc.ctx.db, folder_id, enabled).await?;

    let mut reg = svc.scheduler.lock().await;
    let key = watched_scan_key(folder_id);
    if let Some(interval_ms) = interval_ms {
        if !reg.is_running(&key) {
            reg.spawn(
                key,
                WatchedFolderTask {
                    folder_id,
                    interval_ms,
                },
            );
        }
    } else {
        reg.stop(&key);
    }
    Ok(())
}

/// 修改某目录的扫描周期（毫秒）：写 DB，若 task 正在运行则重启重新计时。
pub async fn set_interval(svc: &AppServices<'_>, folder_id: i32, interval_ms: i64) -> Result<i64> {
    let value = watched_folder_service::set_interval(&svc.ctx.db, folder_id, interval_ms).await?;

    let mut reg = svc.scheduler.lock().await;
    let key = watched_scan_key(folder_id);
    if reg.is_running(&key) {
        reg.restart(
            key,
            WatchedFolderTask {
                folder_id,
                interval_ms: value,
            },
        );
    }
    Ok(value)
}
/// 新建 / 重选：授权 → DB 建夹建行 → 首次同步 → emit。
/// 授权必须在写库之前：scope 失败不能留下半截状态。
pub async fn create_or_reactivate(
    ctx: &AppContext,
    path: &str,
) -> Result<watched_folder_service::AddWatchedFolderResult> {
    let canonical = watched_folder_service::canonicalize_dir(path)?;
    // 「移除时不 forbid」的语义见 service::remove_folder 注释。
    asset_scope::grant(&ctx.app_handle, &canonical)?;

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

/// 移除/失效后的统一清理收尾：删缩略图文件 → reconcile → emit。
async fn finish_folder_cleanup(ctx: &AppContext, collection_id: Option<i32>, thumbs: Vec<PathBuf>) {
    for path in thumbs {
        if let Err(e) = std::fs::remove_file(&path) {
            log::warn!("[Watched] 清理缩略图失败 {path:?}: {e}");
        }
    }
    watched_effects::reconcile(ctx).await;
    watched_effects::emit_changed(&ctx.app_handle, collection_id);
}

async fn find_collection_id(ctx: &AppContext, folder_id: i32) -> Result<Option<i32>> {
    Ok(watched_folder::Entity::find_by_id(folder_id)
        .one(&ctx.db)
        .await?
        .and_then(|f| f.collection_id))
}

/// 手动移除：DB 清理 + 删缩略图 + reconcile + emit。
pub async fn remove_folder(ctx: &AppContext, folder_id: i32) -> Result<()> {
    let collection_id = find_collection_id(ctx, folder_id).await?;
    let thumbs = watched_folder_service::remove_folder(&ctx.db, folder_id).await?;
    finish_folder_cleanup(ctx, collection_id, thumbs).await;
    Ok(())
}

/// 路径失效：DB 清理 + 删缩略图 + reconcile + emit。
pub async fn invalidate_folder(ctx: &AppContext, folder_id: i32) -> Result<()> {
    let collection_id = find_collection_id(ctx, folder_id).await?;
    let thumbs = watched_folder_service::invalidate_folder(&ctx.db, folder_id).await?;
    finish_folder_cleanup(ctx, collection_id, thumbs).await;
    Ok(())
}

/// 单轮后台探测结果：`Stop` 表示目录已移除/禁用/失效，扫描循环应立即退出。
pub enum ProbeOutcome {
    Synced(watched_folder_service::SyncReport),
    Stop,
}

/// 后台探测一轮：失效时走带副作用的 invalidate 并通知任务自停，正常走纯 DB sync。
pub async fn probe_and_sync_one(ctx: &AppContext, folder_id: i32) -> Result<ProbeOutcome> {
    let folder = watched_folder::Entity::find_by_id(folder_id)
        .one(&ctx.db)
        .await?;
    let Some(folder) = folder else {
        return Ok(ProbeOutcome::Stop);
    };
    if folder.valid == 0 || folder.enabled == 0 {
        return Ok(ProbeOutcome::Stop);
    }
    if !std::path::Path::new(&folder.path).is_dir() {
        log::warn!("[Watched] 目录失效，清库删夹: {}", folder.path);
        invalidate_folder(ctx, folder.id).await?;
        return Ok(ProbeOutcome::Stop);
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
    // 后台扫描的成员增删改只刷基础快照：走 wallpapers-changed，不经过
    // Signal.VIEW，避免对用户正在看的其它监听夹二次触发 syncWatchedFolder。
    if report.added > 0 || report.updated > 0 || report.removed > 0 {
        if let Err(e) = ctx.app_handle.typed_emit(&WallpapersChangedPayload) {
            log::warn!("[Watched] wallpapers-changed 发送失败: {e}");
        }
    }
    Ok(ProbeOutcome::Synced(report))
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
