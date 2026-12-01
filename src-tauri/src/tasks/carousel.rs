//! 轮播定时器业务模块
//!
//! 本模块负责轮播切换的业务逻辑：
//! - `CarouselTask`：轮播任务定义，实现 `TaskSpawner` trait
//! - `carousel_key()`：生成轮播定时器的 scheduler key
//!
//! 定时器生命周期由 `TaskRegistry` 统一管理，
//! `CarouselTask` 仅持有纯业务参数 `monitor_id`，
//! `spawn` 接收调度器注入的 `AppHandle`，按需获取 db / window_manager 等共享资源。

use log::{error, warn};
use tokio::task::JoinHandle;
use tokio::time::{interval, Duration, MissedTickBehavior};

use crate::application::playlist::{self, CarouselTickOutcome};
use crate::services::monitor_config_service;
use crate::tasks::{TaskDeps, TaskSpawner};

/// 轮播定时器在 TaskRegistry 中的 key 前缀
pub const CAROUSEL_TIMER_PREFIX: &str = "carousel:";

/// 生成轮播定时器的 scheduler key
pub fn carousel_key(monitor_id: &str) -> String {
    format!("{}{}", CAROUSEL_TIMER_PREFIX, monitor_id)
}

/// 轮播任务定义
///
/// 仅持有纯业务参数 `monitor_id`，`spawn` 接收调度器注入的 `AppHandle`，
/// 按需获取 db / window_manager / emit 事件等共享资源。
pub struct CarouselTask {
    /// 驱动哪块显示器的轮播；同时是 scheduler key 的一部分（carousel:<monitor_id>）。
    pub monitor_id: String,
}

impl TaskSpawner for CarouselTask {
    /// 每块显示器一个独立任务。config 与 play_mode 每次 tick 重读，
    /// 因此设置/删除带来的变化无需重启定时器即可生效。
    fn spawn(self, deps: TaskDeps) -> JoinHandle<()> {
        let mid = self.monitor_id;
        let ctx = deps.ctx;

        tokio::spawn(async move {
            // 依赖由注册表显式注入，任务体内零反查。
            let db = &ctx.db;
            // 查询 config 获取轮播参数
            let config = match monitor_config_service::get_by_monitor_id(db, &mid).await {
                Ok(Some(c)) => c,
                Ok(None) => {
                    warn!("[Carousel] Config not found for {}, aborting start", mid);
                    return;
                }
                Err(e) => {
                    error!("[Carousel] Failed to get config for {}: {}", mid, e);
                    return;
                }
            };

            if config.collection_id.is_none() {
                warn!("[Carousel] No collection_id for {}, aborting start", mid);
                return;
            }

            let seconds = config.play_interval.max(5) as u64; // 最小 5 秒

            let mut tick = interval(Duration::from_secs(seconds));
            // 系统休眠唤醒后不该把错过的轮播一次性补齐（默认 Burst 会连跳十几张）。
            tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
            // 第一次 tick 立即触发，跳过
            tick.tick().await;

            // 连续失败计数：避免 release 下按 interval 周期无限写 error.log。
            // 达到阈值就停止本 timer，之后由配置变更触发 manage_carousel_timer 重建。
            const MAX_CONSECUTIVE_FAILURES: u32 = 3;
            let mut consecutive_failures: u32 = 0;

            loop {
                tick.tick().await;

                match playlist::advance_carousel_tick(&ctx, &mid).await {
                    CarouselTickOutcome::Continue => {
                        consecutive_failures = 0;
                    }
                    CarouselTickOutcome::Stop => break,
                    CarouselTickOutcome::Failure => {
                        consecutive_failures += 1;
                        if consecutive_failures >= MAX_CONSECUTIVE_FAILURES {
                            error!(
                                "[Carousel] {} 连续 {} 次轮播失败，停止该定时器；配置变更后会自动重建",
                                mid, MAX_CONSECUTIVE_FAILURES
                            );
                            break;
                        }
                    }
                }
            }
        })
    }
}
