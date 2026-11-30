use std::sync::Arc;

use tauri::{Manager, State};
use tokio::sync::Mutex;

use crate::application::wallpaper::DeletionMode;
use crate::application::{
    video_thumbnail as video_thumbnail_use_case, wallpaper as wallpaper_use_cases, AppServices,
};
use crate::context::AppContext;
use crate::dto::wallpaper_dto::{
    DeleteWallpapersRequest, ImportWallpapersRequest, RenameWallpaperRequest,
};
use crate::dto::Validated;
use crate::entities::wallpaper;
use crate::services::wallpaper_service;
use crate::services::watched_folder_service::VideoThumbSource;
use crate::tasks::registry::TaskRegistry;

use super::error::CommandResult;

/// 获取支持的壁纸文件扩展名列表
#[tauri::command]
pub fn get_supported_extensions() -> Vec<String> {
    wallpaper_service::get_supported_extensions()
}

/// 获取壁纸列表
#[tauri::command]
pub async fn get_wallpapers(
    ctx: State<'_, Arc<AppContext>>,
) -> CommandResult<Vec<wallpaper::Model>> {
    let app_ctx: &AppContext = ctx.inner();
    Ok(wallpaper_service::get_all(&app_ctx.db).await?)
}

/// 根据 ID 获取单个正常壁纸。回收站内的记录视为不存在。
///
/// 恢复和彻底删除走各自的回收站接口。壁纸窗口重新加载时只应拿到仍可播放的记录。
#[tauri::command]
pub async fn get_wallpaper(
    ctx: State<'_, Arc<AppContext>>,
    id: i32,
) -> CommandResult<Option<wallpaper::Model>> {
    let app_ctx: &AppContext = ctx.inner();
    Ok(wallpaper_service::get_active_by_id(&app_ctx.db, id).await?)
}

/// 导入壁纸（接收文件路径数组，复制到应用目录，生成缩略图，写入数据库）
///
/// 图片/GIF 缩略图在此生成；视频缩略图由前端 canvas 抽帧后通过
/// 视频缩略图由后端抽帧子线程异步写入。
#[tauri::command]
pub async fn import_wallpapers(
    ctx: State<'_, Arc<AppContext>>,
    req: Validated<ImportWallpapersRequest>,
) -> CommandResult<Vec<wallpaper::Model>> {
    let req = req.into_inner();
    let app_ctx: &AppContext = ctx.inner();
    let app_data_dir = app_ctx.app_handle.path().app_data_dir()?;

    let wallpapers_dir = app_data_dir.join("wallpapers");
    let thumbnails_dir = app_data_dir.join("thumbnails");

    let models =
        wallpaper_service::import_batch(&app_ctx.db, req.paths, &wallpapers_dir, &thumbnails_dir)
            .await?;
    // 抽帧异步调度：不阻塞导入结果返回；失败项保持 thumb_path 为空。
    video_thumbnail_use_case::schedule_video_thumbnails(
        app_ctx,
        models
            .iter()
            .filter(|m| m.r#type == "video")
            .map(|m| VideoThumbSource {
                id: m.id,
                file_path: m.file_path.clone(),
            })
            .collect(),
    );
    Ok(models)
}

/// 批量删除壁纸 —— 语义为「移入回收站」（软删除 + 窗口/定时器联动）
///
/// 不删除磁盘文件、不解除收藏夹与标签关联，以便恢复。但仍会解除
/// `monitor_configs.wallpaper_id` 引用并触发联动：正在显示的壁纸进了回收站，
/// 桌面必须立刻切走或清空，这一用户可感知行为与硬删除时保持一致。
///
/// 删除后的联动逻辑委托给 `TaskRegistry::on_wallpapers_deleted`，
/// Command 层只负责数据操作 + 一行调度器调用。
#[tauri::command]
pub async fn delete_wallpapers(
    ctx: State<'_, Arc<AppContext>>,
    scheduler: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<DeleteWallpapersRequest>,
) -> CommandResult<u64> {
    let svc = AppServices::new(ctx.inner(), scheduler.inner());
    Ok(
        wallpaper_use_cases::delete_wallpapers(&svc, req.into_inner().ids, DeletionMode::Trash)
            .await?,
    )
}

/// 获取回收站内的壁纸列表（按移入时间倒序）
#[tauri::command]
pub async fn get_trashed_wallpapers(
    ctx: State<'_, Arc<AppContext>>,
) -> CommandResult<Vec<wallpaper::Model>> {
    let app_ctx: &AppContext = ctx.inner();
    Ok(wallpaper_service::get_trashed(&app_ctx.db).await?)
}

/// 从回收站恢复壁纸（批量）
///
/// 恢复后壁纸重新出现在主网格，并按 `max(sort_order) + 1` 追加回原收藏夹末尾。
/// 无需调度器联动：恢复不会改变任何显示器当前的绑定状态。
#[tauri::command]
pub async fn restore_wallpapers(
    ctx: State<'_, Arc<AppContext>>,
    req: Validated<DeleteWallpapersRequest>,
) -> CommandResult<u64> {
    let req = req.into_inner();
    let app_ctx: &AppContext = ctx.inner();
    Ok(wallpaper_service::restore_batch(&app_ctx.db, req.ids).await?)
}

/// 彻底删除壁纸（不可恢复：删数据库记录 + 关联 + 磁盘文件）
///
/// 目标壁纸已在回收站中，其 `monitor_configs` 引用在移入时已被解除，
/// 故此处仍走一次联动以覆盖「直接对未入回收站记录调用」的边界情形。
#[tauri::command]
pub async fn purge_wallpapers(
    ctx: State<'_, Arc<AppContext>>,
    scheduler: State<'_, Arc<Mutex<TaskRegistry>>>,
    req: Validated<DeleteWallpapersRequest>,
) -> CommandResult<u64> {
    let svc = AppServices::new(ctx.inner(), scheduler.inner());
    Ok(
        wallpaper_use_cases::delete_wallpapers(&svc, req.into_inner().ids, DeletionMode::Purge)
            .await?,
    )
}

/// 清空回收站（彻底删除其中全部壁纸，不可恢复）
#[tauri::command]
pub async fn empty_trash(ctx: State<'_, Arc<AppContext>>) -> CommandResult<u64> {
    let app_ctx: &AppContext = ctx.inner();
    Ok(crate::application::trash::empty_trash(app_ctx).await?)
}

/// 重命名壁纸（只改显示名，不动源文件）。
#[tauri::command]
pub async fn rename_wallpaper(
    ctx: State<'_, Arc<AppContext>>,
    req: Validated<RenameWallpaperRequest>,
) -> CommandResult<()> {
    let req = req.into_inner();
    let name = req.name.trim();
    if name.is_empty() {
        return Err("壁纸名称不能为空".into());
    }
    wallpaper_service::rename(&ctx.db, req.id, name).await?;
    Ok(())
}
