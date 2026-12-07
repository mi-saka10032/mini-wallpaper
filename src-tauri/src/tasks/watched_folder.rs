//! 目录监听后台任务：每个开启监听的路径一个独立任务。
//!
//! `key = watched_scan:{folder_id}`（对齐 carousel 的 `carousel:{monitor_id}`）。
//! task 存在即启用，不存在即关闭；进夹时由 `set_active_view` 停掉对应 task，
//! 出夹时只补启缺失的 task——存量 task 的 sleep 计时不被打乱。
//!
//! 每轮先 sleep 再执行，因此「开启开关 / 改周期 / 重启 task」都不会立刻扫描。

use std::time::Duration;

use tokio::task::JoinHandle;

use crate::application::watched_folder;
use crate::tasks::{TaskDeps, TaskSpawner};

/// 监听扫描任务在 TaskRegistry 中的 key 前缀
pub const WATCHED_SCAN_PREFIX: &str = "watched_scan:";

pub fn watched_scan_key(folder_id: i32) -> String {
    format!("{}{}", WATCHED_SCAN_PREFIX, folder_id)
}

pub struct WatchedFolderTask {
    pub folder_id: i32,
    pub interval_ms: i64,
}

impl TaskSpawner for WatchedFolderTask {
    fn spawn(self, deps: TaskDeps) -> JoinHandle<()> {
        let folder_id = self.folder_id;
        // 前端只给有限选项，后端再 clamp 防篡改；下限 1 分钟避免空转。
        let interval = Duration::from_millis(self.interval_ms.clamp(60_000, 3_600_000) as u64);
        let ctx = deps.ctx;

        tokio::spawn(async move {
            loop {
                tokio::time::sleep(interval).await;
                let started = std::time::Instant::now();
                match watched_folder::probe_and_sync_one(&ctx, folder_id).await {
                    Ok(watched_folder::ProbeOutcome::Synced(report)) => {
                        log::info!(
                            "[Watched] refresh folder={folder_id} added={} updated={} removed={} elapsed={:?}",
                            report.added,
                            report.updated,
                            report.removed,
                            started.elapsed()
                        );
                    }
                    Ok(watched_folder::ProbeOutcome::Stop) => {
                        log::info!(
                            "[Watched] 目录已失效/关闭/移除，停止后台扫描任务 folder={folder_id}"
                        );
                        break;
                    }
                    Err(e) => log::warn!("[Watched] 后台扫描失败 folder={folder_id}: {e:#}"),
                }
            }
        })
    }
}
