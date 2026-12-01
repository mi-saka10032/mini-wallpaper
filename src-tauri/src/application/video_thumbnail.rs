//! 视频缩略图的编排：从入库点接收新增视频，调度平台抽帧，回写 DB 并发事件。
//!
//! 两个入口：
//! - `await_video_thumbnails`：前台链路（导入 / 进夹 / 手动刷新）在 blocking
//!   线程抽帧并等待结果，返回时封面已落盘；
//! - `schedule_video_thumbnails`：后台定时任务 fire-and-forget，不阻塞调度。
//!
//! 两者都自持 COM/MF 引用计数（用完即退），完成后回写 `thumb_path`。
//! 仅后台异步链路 emit `video-thumbnail-ready`（前台封面已随结果可见，
//! 再提示「请刷新」会自相矛盾）；前端收到后只弹 toast，不自动刷新。

use std::path::PathBuf;

use tauri::async_runtime;
use tauri::Manager;

use crate::context::AppContext;
use crate::events::TypedEmit;
use crate::events::VideoThumbnailReadyPayload;
use crate::platform::display_path;
use crate::platform::video_thumbnail::{extract_batch, spawn_extract_batch};
use crate::services::wallpaper_service;
use crate::services::watched_folder_service::VideoThumbSource;

/// 把 source 转成抽帧输入：监听目录入库的 file_path 带 canonicalize 的 `\\?\`
/// 前缀（DB 内保留，asset scope 校验依赖它），但 MFCreateSourceReaderFromURL
/// 不认这个前缀，会当 UNC 网络路径解析报 ERROR_BAD_NETPATH。只在喂给 MF 前清洗。
fn prepare_items(sources: Vec<VideoThumbSource>) -> Vec<(i32, PathBuf)> {
    sources
        .into_iter()
        .map(|s| (s.id, PathBuf::from(display_path(&s.file_path))))
        .collect()
}

fn thumbnails_dir(ctx: &AppContext) -> Option<PathBuf> {
    match ctx.app_handle.path().app_data_dir() {
        Ok(dir) => Some(dir.join("thumbnails")),
        Err(e) => {
            log::warn!("[VideoThumb] 无法获取 app_data_dir: {:?}", e);
            None
        }
    }
}

/// 回写已落盘的封面路径并 emit 事件。
async fn persist_and_notify(
    db: &sea_orm::DatabaseConnection,
    app_handle: &tauri::AppHandle,
    completed: &[(i32, PathBuf)],
    notify: bool,
) {
    if completed.is_empty() {
        return;
    }
    for (id, thumb_path) in completed {
        if let Err(e) =
            wallpaper_service::set_thumb_path(db, *id, &thumb_path.to_string_lossy()).await
        {
            log::warn!("[VideoThumb] 回写 #{} 失败: {:?}", id, e);
        }
    }
    // 前台 await 链路封面已随结果可见，无需提示刷新；只有后台异步生成才提示。
    if notify {
        let ids: Vec<i32> = completed.iter().map(|(id, _)| *id).collect();
        if let Err(e) = app_handle.typed_emit(&VideoThumbnailReadyPayload { ids }) {
            log::warn!("[VideoThumb] emit 失败: {:?}", e);
        }
    }
}

/// 前台链路：等待抽帧完成后再返回。失败项保持 `thumb_path = None`，不重试。
pub async fn await_video_thumbnails(ctx: &AppContext, sources: Vec<VideoThumbSource>) {
    if sources.is_empty() {
        return;
    }
    let Some(dir) = thumbnails_dir(ctx) else {
        return;
    };
    let items = prepare_items(sources);
    let db = ctx.db.clone();
    let app_handle = ctx.app_handle.clone();
    let completed = match tokio::task::spawn_blocking(move || extract_batch(items, dir)).await {
        Ok(done) => done,
        Err(e) => {
            log::warn!("[VideoThumb] blocking 抽帧任务失败: {:?}", e);
            return;
        }
    };
    persist_and_notify(&db, &app_handle, &completed, false).await;
}

/// 后台链路：fire-and-forget 调度抽帧（定时任务用，不阻塞调用方）。
pub fn schedule_video_thumbnails(ctx: &AppContext, sources: Vec<VideoThumbSource>) {
    if sources.is_empty() {
        return;
    }
    let Some(dir) = thumbnails_dir(ctx) else {
        return;
    };
    let items = prepare_items(sources);
    let db = ctx.db.clone();
    let app_handle = ctx.app_handle.clone();

    spawn_extract_batch(
        items,
        dir,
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
