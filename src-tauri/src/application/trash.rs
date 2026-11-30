//! 回收站内「彻底删除」的统一出口。
//!
//! 删除链路只有两级：正常视图删除 → 应用回收站（软删除）；
//! 应用回收站内删除 → 按来源分流：
//! - 本地导入（`is_external = 0`）：文件副本在 app data，物理删除；
//! - 外部监听（`is_external = 1`）：源文件在用户目录，移入系统回收站。
//!
//! 两种来源的缩略图都是缓存，一律直接删。
//! 不再有「跳过回收站直接物理删除」的第三条路径。

use std::path::PathBuf;

use anyhow::{Context, Result};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

use crate::context::AppContext;
use crate::entities::wallpaper;
use crate::services::wallpaper_service;

struct FileDisposition {
    path: PathBuf,
    thumb: Option<PathBuf>,
    is_external: bool,
}

/// 彻底删除一批回收站内的壁纸（按来源分流文件去向）。
pub async fn purge_batch(ctx: &AppContext, ids: Vec<i32>) -> Result<u64> {
    if ids.is_empty() {
        return Ok(0);
    }

    // 快照：DB 删除后 file_path 就查不到了
    let models = wallpaper::Entity::find()
        .filter(wallpaper::Column::Id.is_in(ids.iter().copied()))
        .all(&ctx.db)
        .await?;
    let dispositions: Vec<FileDisposition> = models
        .into_iter()
        .map(|m| FileDisposition {
            path: PathBuf::from(m.file_path),
            thumb: m.thumb_path.map(PathBuf::from),
            is_external: m.is_external == 1,
        })
        .collect();

    // DB 侧仍由 wallpaper_service::delete_batch 处理（事务 + 关联清理 + 重排）
    let deleted = wallpaper_service::delete_batch(&ctx.db, ids).await?;

    // 文件侧按来源分流，逐条 best-effort：单条失败不影响其余，也不回滚 DB。
    for d in dispositions {
        if d.is_external {
            if let Err(e) = super::watched_folder::recycle_source_file(ctx, &d.path).await {
                log::warn!("[Purge] 移入系统回收站失败 {}: {e:#}", d.path.display());
            }
        } else if d.path.exists() {
            if let Err(e) = std::fs::remove_file(&d.path) {
                log::warn!("[Purge] 物理删除失败 {}: {e}", d.path.display());
            }
        }
        if let Some(tp) = d.thumb {
            if tp.exists() {
                if let Err(e) = std::fs::remove_file(&tp) {
                    log::warn!("[Purge] 清理缩略图失败 {}: {e}", tp.display());
                }
            }
        }
    }

    Ok(deleted)
}

/// 清空回收站：取出全部 id 后走同一分流。
pub async fn empty_trash(ctx: &AppContext) -> Result<u64> {
    let ids: Vec<i32> = wallpaper_service::get_trashed(&ctx.db)
        .await
        .context("Failed to list trashed wallpapers")?
        .into_iter()
        .map(|w| w.id)
        .collect();
    purge_batch(ctx, ids).await
}

/// 清理超过保留期的回收站壁纸（启动时一次性扫描）。
pub async fn purge_expired(ctx: &AppContext, retention_days: i64) -> Result<u64> {
    if retention_days <= 0 {
        return Ok(0);
    }
    let cutoff = chrono::Local::now() - chrono::Duration::days(retention_days);
    let cutoff_str = cutoff.format("%Y-%m-%d %H:%M:%S").to_string();
    let ids: Vec<i32> = wallpaper::Entity::find()
        .filter(wallpaper::Column::DeletedAt.is_not_null())
        .filter(wallpaper::Column::DeletedAt.lt(cutoff_str))
        .all(&ctx.db)
        .await?
        .into_iter()
        .map(|w| w.id)
        .collect();
    purge_batch(ctx, ids).await
}
