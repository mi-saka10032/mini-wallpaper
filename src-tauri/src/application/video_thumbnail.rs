//! 视频缩略图的编排：从入库点接收新增视频，调度平台抽帧，回写 DB 并发事件。
//!
//! 抽帧在独立子线程执行（Windows 下自持 COM/MF 引用计数，用完即退），
//! 不阻塞导入结果返回。抽帧完成后切回 async 运行时写 `thumb_path` 并 emit
//! `video-thumbnail-ready`，前端收到后只提示用户、不自动刷新。

use std::path::PathBuf;

use tauri::async_runtime;
use tauri::Manager;

use crate::context::AppContext;
use crate::events::TypedEmit;
use crate::events::VideoThumbnailReadyPayload;
use crate::platform::display_path;
use crate::platform::video_thumbnail::spawn_extract_batch;
use crate::services::wallpaper_service;
use crate::services::watched_folder_service::VideoThumbSource;

/// 调度一批视频抽帧（fire-and-forget）。
///
/// 传入的 `sources` 只包含本次新增的视频；失败项保持 `thumb_path = None`，
/// 不重试、不补漏。空列表直接返回，不创建线程。
pub fn schedule_video_thumbnails(ctx: &AppContext, sources: Vec<VideoThumbSource>) {
    if sources.is_empty() {
        return;
    }
    // 监听目录入库的 file_path 带 canonicalize 的 `\\?\` 前缀（DB 内保留，
    // asset scope 校验依赖它），但 MFCreateSourceReaderFromURL 不认这个前缀，
    // 会当 UNC 网络路径解析报 ERROR_BAD_NETPATH。只在喂给 MF 前清洗。
    let items: Vec<(i32, PathBuf)> = sources
        .into_iter()
        .map(|s| (s.id, PathBuf::from(display_path(&s.file_path))))
        .collect();
    let thumbnails_dir = match ctx.app_handle.path().app_data_dir() {
        Ok(dir) => dir.join("thumbnails"),
        Err(e) => {
            log::warn!("[VideoThumb] 无法获取 app_data_dir: {:?}", e);
            return;
        }
    };
    let db = ctx.db.clone();
    let app_handle = ctx.app_handle.clone();

    spawn_extract_batch(
        items,
        thumbnails_dir,
        Box::new(move |completed| {
            if completed.is_empty() {
                return;
            }
            let ids: Vec<i32> = completed.iter().map(|(id, _)| *id).collect();
            async_runtime::spawn(async move {
                for (id, thumb_path) in &completed {
                    if let Err(e) =
                        wallpaper_service::set_thumb_path(&db, *id, &thumb_path.to_string_lossy())
                            .await
                    {
                        log::warn!("[VideoThumb] 回写 #{} 失败: {:?}", id, e);
                    }
                }
                if let Err(e) = app_handle.typed_emit(&VideoThumbnailReadyPayload { ids }) {
                    log::warn!("[VideoThumb] emit 失败: {:?}", e);
                }
            });
        }),
    );
}
