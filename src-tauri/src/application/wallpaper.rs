//! 壁纸相关用例：导入、删除 / 彻底删除。
//!
//! 两个删除 command 过去各自重复「预查受影响 config → 写库 → 删除联动」三步，
//! 差异仅在软删除还是硬删除，因此合并为一个用例 + 模式参数。

use std::collections::HashSet;

use anyhow::Result;
use tauri::Manager;

use super::{
    effects::{deletion, AppEffects},
    trash, video_thumbnail, AppServices,
};
use crate::context::AppContext;
use crate::entities::wallpaper;
use crate::services::watched_folder_service::VideoThumbSource;
use crate::services::{monitor_config_service, wallpaper_service};

/// 导入本地壁纸：复制入库 + 图片/GIF 缩略图生成 + 前台等待视频缩略图落盘。
pub async fn import_wallpapers(
    ctx: &AppContext,
    paths: Vec<String>,
) -> Result<Vec<wallpaper::Model>> {
    let app_data_dir = ctx.app_handle.path().app_data_dir()?;
    let wallpapers_dir = app_data_dir.join("wallpapers");
    let thumbnails_dir = app_data_dir.join("thumbnails");

    let models =
        wallpaper_service::import_batch(&ctx.db, paths, &wallpapers_dir, &thumbnails_dir).await?;
    // 前台导入：等待抽帧完成后再返回，封面对用户立即可见。
    video_thumbnail::await_video_thumbnails(
        ctx,
        models
            .iter()
            .filter(|m| m.r#type == "video")
            .map(|m| VideoThumbSource {
                id: m.id,
                file_path: m.file_path.clone(),
            })
            .collect(),
    )
    .await;
    Ok(models)
}
/// 删除方式：影响调用哪个数据层写入，联动逻辑完全相同。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeletionMode {
    /// 移入回收站（软删除）
    Trash,
    /// 彻底删除
    Purge,
}

/// 删除壁纸并联动清理桌面显示、轮播定时器与窗口。
///
/// 顺序是硬约束：必须在写库**之前**取受影响 config 的快照，
/// 因为写库会把 `monitor_configs.wallpaper_id` 置空；
/// 联动必须在写库之后，且只持一次 scheduler 锁。
pub async fn delete_wallpapers(
    svc: &AppServices<'_>,
    ids: Vec<i32>,
    mode: DeletionMode,
) -> Result<u64> {
    let deleted_ids: HashSet<i32> = ids.iter().copied().collect();

    // 1. 删除前快照：写库后 wallpaper_id 被置空，事后查不到引用关系
    let affected_configs =
        monitor_config_service::get_configs_by_wallpaper_ids(&svc.ctx.db, &ids).await?;

    // 2. 数据层写入
    let deleted = match mode {
        DeletionMode::Trash => wallpaper_service::trash_batch(&svc.ctx.db, ids).await?,
        DeletionMode::Purge => trash::purge_batch(svc.ctx, ids).await?,
    };

    // 3. 联动：先持 scheduler 锁更新 DB 与定时器，再释放 scheduler 后执行 reconcile。
    let need_reconcile = {
        let mut guard = svc.scheduler.lock().await;
        let mut fx = AppEffects::new(svc.ctx, &mut guard);
        fx.on_wallpapers_deleted(&affected_configs, &deleted_ids)
            .await
    };
    if need_reconcile {
        deletion::finish_deletion_reconcile(svc.ctx).await;
    }

    Ok(deleted)
}
