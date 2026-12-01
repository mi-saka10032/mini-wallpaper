//! 回收站内「彻底删除」的统一出口。
//!
//! 删除链路只有两级：正常视图删除 → 应用回收站（软删除）；
//! 应用回收站内删除 → 按来源分流：
//! - 本地导入（`is_external = 0`）：文件副本在 app data，物理删除；
//! - 外部监听（`is_external = 1`）：源文件在用户目录，移入系统回收站。
//!
//! 两种来源的缩略图都是缓存，一律直接删。
//! 不再有「跳过回收站直接物理删除」的第三条路径。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use log::{info, warn};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

use crate::context::AppContext;
use crate::dto::app_setting_dto::{keys as setting_keys, DEFAULT_TRASH_RETENTION_DAYS};
use crate::entities::wallpaper;
#[cfg(target_os = "windows")]
use crate::platform::windows::recycle_bin;
use crate::services::{app_setting_service, wallpaper_service};
#[cfg(not(target_os = "windows"))]
use crate::utils::fs::ensure_dir;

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
            if let Err(e) = recycle_source_file(ctx, &d.path).await {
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

/// 启动时清理回收站中的过期壁纸（仅启动做一次性扫描，避免常驻 timer）。
///
/// 全过程 best-effort：任何一步失败都只记录日志，绝不影响应用启动与可用性。
pub async fn purge_expired_on_startup(ctx: &Arc<AppContext>) {
    let db = ctx.db.clone();

    // 1. 是否启用自动清理（缺省启用）
    let auto_purge = match app_setting_service::get(&db, setting_keys::TRASH_AUTO_PURGE).await {
        Ok(Some(v)) => v != "false",
        Ok(None) => true,
        Err(e) => {
            warn!("[Trash] 读取 trash_auto_purge 失败，按启用处理: {}", e);
            true
        }
    };

    if !auto_purge {
        info!("[Trash] 自动清理已关闭，跳过过期扫描");
        return;
    }

    // 2. 保留天数（缺省 / 非法值回落默认）
    let retention_days =
        match app_setting_service::get(&db, setting_keys::TRASH_RETENTION_DAYS).await {
            Ok(Some(v)) => v.parse::<i64>().unwrap_or_else(|_| {
                warn!(
                    "[Trash] trash_retention_days 值非法（{}），回落默认 {} 天",
                    v, DEFAULT_TRASH_RETENTION_DAYS
                );
                DEFAULT_TRASH_RETENTION_DAYS
            }),
            Ok(None) => DEFAULT_TRASH_RETENTION_DAYS,
            Err(e) => {
                warn!(
                    "[Trash] 读取 trash_retention_days 失败，回落默认 {} 天: {}",
                    DEFAULT_TRASH_RETENTION_DAYS, e
                );
                DEFAULT_TRASH_RETENTION_DAYS
            }
        };

    // 3. 执行清理
    match purge_expired(ctx, retention_days).await {
        Ok(0) => {
            info!("[Trash] 无过期壁纸需清理（保留 {} 天）", retention_days);
        }
        Ok(n) => {
            info!(
                "[Trash] 已清理 {} 张过期壁纸（保留 {} 天）",
                n, retention_days
            );
        }
        Err(e) => {
            warn!("[Trash] 过期清理失败: {}", e);
        }
    }
}

/// 把监听目录里的源文件移入回收站。
///
/// - Windows：`SHFileOperationW` + `FOF_ALLOWUNDO`，进系统回收站。
/// - 非 Windows：移到 app data 的 `watched-trash/`（可逆、模拟回收站）。
///
/// 应用**不负责**从系统回收站还原；用户手动还原后由扫描当新增重新收录。
#[cfg(not(target_os = "windows"))]
async fn recycle_source_file(ctx: &AppContext, path: &Path) -> Result<()> {
    use tauri::Manager;

    let trash_dir = ctx.app_handle.path().app_data_dir()?.join("watched-trash");
    ensure_dir(&trash_dir)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    let dest = trash_dir.join(format!("{}_{}", uuid::Uuid::new_v4(), name));
    std::fs::rename(path, &dest).with_context(|| format!("移出源文件失败: {path:?}"))?;
    Ok(())
}

#[cfg(target_os = "windows")]
async fn recycle_source_file(_ctx: &AppContext, path: &Path) -> Result<()> {
    let path = path.to_path_buf();
    // SHFileOperationW 会等待 Shell 响应，不能占着 tokio worker。
    tokio::task::spawn_blocking(move || recycle_bin::recycle_file(&path))
        .await
        .context("回收站阻塞任务被取消")??;
    Ok(())
}
