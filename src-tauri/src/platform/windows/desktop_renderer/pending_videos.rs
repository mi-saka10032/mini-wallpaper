//! 渲染线程上的异步视频打开队列。
//!
//! 单路打开状态机在 `PendingVideoSession`；本模块只负责多路请求的登记、
//! 按显示器取消、逐帧轮询和回执。`poll()` 只返回已就绪的结果，失败在内部回执。
//! 不碰 `surfaces`：挂屏仍由渲染循环决定。

use std::time::Instant;

use super::decode::{PendingVideoSession, VideoOpenPoll, VideoPlayback};
use super::render::SharedDevice;
use super::{send_ack, Ack};
use crate::platform::wallpaper_renderer::{FitMode, RendererErrorCode, RuntimeErrorHandler};

/// `poll()` 产出的「已打开、可挂屏」结果。
pub(crate) struct ReadyVideo {
    pub playback: VideoPlayback,
    pub monitor_ids: Vec<String>,
    pub fit_mode: FitMode,
    pub crossfade: bool,
    pub now: Instant,
    pub ack: Option<Ack>,
}

struct PendingVideoRequest {
    pending: PendingVideoSession,
    monitor_ids: Vec<String>,
    fit_mode: FitMode,
    crossfade: bool,
    ack: Option<Ack>,
}

/// 渲染线程追踪中的异步视频打开请求。
pub(crate) struct PendingVideoOpens {
    requests: Vec<PendingVideoRequest>,
}

impl PendingVideoOpens {
    pub fn new() -> Self {
        Self {
            requests: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.requests.is_empty()
    }

    /// 登记一路已经发起的非阻塞打开。
    pub fn begin(
        &mut self,
        pending: PendingVideoSession,
        monitor_ids: Vec<String>,
        fit_mode: FitMode,
        crossfade: bool,
        ack: Option<Ack>,
    ) {
        self.requests.push(PendingVideoRequest {
            pending,
            monitor_ids,
            fit_mode,
            crossfade,
            ack,
        });
    }

    /// 移除与 `targets` 重叠的打开目标；目标全部被覆盖时丢弃并回 Ok。
    /// 会话析构会补发 `CloseSession`。
    pub fn cancel(&mut self, targets: &[String]) {
        let mut i = 0;
        while i < self.requests.len() {
            self.requests[i]
                .monitor_ids
                .retain(|mid| !targets.iter().any(|t| t == mid));
            if self.requests[i].monitor_ids.is_empty() {
                let removed = self.requests.remove(i);
                send_ack(removed.ack, Ok(()));
            } else {
                i += 1;
            }
        }
    }

    /// 推进所有在途打开。失败优先回 ack；接收端已丢弃时走运行时错误回调。
    /// 调用方只消费 `ReadyVideo` 并挂屏。
    pub fn poll(
        &mut self,
        shared: &SharedDevice,
        on_runtime_error: &RuntimeErrorHandler,
    ) -> Vec<ReadyVideo> {
        let mut ready = Vec::new();
        let mut i = 0;
        while i < self.requests.len() {
            match shared.poll_pending_video(&mut self.requests[i].pending) {
                VideoOpenPoll::Pending => i += 1,
                VideoOpenPoll::Ready(playback) => {
                    let req = self.requests.remove(i);
                    ready.push(ReadyVideo {
                        playback,
                        monitor_ids: req.monitor_ids,
                        fit_mode: req.fit_mode,
                        crossfade: req.crossfade,
                        now: Instant::now(),
                        ack: req.ack,
                    });
                }
                VideoOpenPoll::Failed(err) => {
                    let req = self.requests.remove(i);
                    let message = format!("视频解码失败: {:#}", err);
                    log::error!("[Renderer] {}", message);
                    deliver_error_ack(req.ack, message, on_runtime_error);
                }
            }
        }
        ready
    }

    /// 丢弃全部在途打开并回 Err。用于设备丢失和渲染线程退出。
    pub fn drain(&mut self, message: &str) {
        for req in self.requests.drain(..) {
            send_ack(req.ack, Err(message.to_string()));
        }
    }
}

impl Drop for PendingVideoOpens {
    fn drop(&mut self) {
        self.drain("渲染线程退出，视频加载未完成");
    }
}

/// 优先经命令 ack 回传错误；若调用方因超时已 drop receiver，则走运行时错误回调通知前端。
fn deliver_error_ack(
    ack: Option<Ack>,
    message: String,
    on_runtime_error: &RuntimeErrorHandler,
) {
    match ack {
        Some(tx) => {
            if tx.send(Err(message.clone())).is_err() {
                on_runtime_error(RendererErrorCode::DecodeFailed, message);
            }
        }
        None => on_runtime_error(RendererErrorCode::DecodeFailed, message),
    }
}
