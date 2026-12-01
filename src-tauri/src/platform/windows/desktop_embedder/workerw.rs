//! WorkerW 唤醒与查找（自适应 Win10 / Win11 21H2~23H2 / Win11 24H2+）
//!
//! 不依赖 Windows Build 号硬编码分流，而是按微软说明在运行时探测 `Progman` 的
//! `WS_EX_NOREDIRECTIONBITMAP` 扩展样式区分两类桌面窗口层级：
//!
//! - **Raised Desktop（Win11 24H2+，含 Canary 26002+）**：
//!   `Progman` 带 `WS_EX_NOREDIRECTIONBITMAP`，`SHELLDLL_DefView` 与目标 `WorkerW`
//!   均为 `Progman` 的直接子窗口 → 优先 `FindWindowExW(Progman, NULL, "WorkerW", NULL)`。
//! - **Classic Desktop（Win10 全版本 / Win11 21H2~23H2 / 经典 Shell）**：
//!   `EnumWindows` 找到包含 `SHELLDLL_DefView` 的顶层窗口（图标层），取其在 Z-order 上
//!   **下一个（下方）** 同级 `WorkerW` → `FindWindowExW(NULL, icon_host, "WorkerW", NULL)`。
//!
//! 两条路径互为 fallback，并在 `(0x0D, 0x01)` 未命中时用 `(0, 0)` 补发一次 `0x052C`。

use anyhow::{anyhow, Result};
use log::{info, warn};
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetWindowLongPtrW, SendMessageTimeoutW, GWL_EXSTYLE, SMTO_NORMAL,
    WS_EX_NOREDIRECTIONBITMAP,
};

const WORKERW_CLASS: *const u16 = w!("WorkerW");
const SHELL_DEFVIEW_CLASS: *const u16 = w!("SHELLDLL_DefView");

/// 检测 Progman 是否处于 Win11 24H2+ 的 Raised Desktop 架构
unsafe fn is_raised_desktop(progman: HWND) -> bool {
    let ex_style = GetWindowLongPtrW(progman, GWL_EXSTYLE);
    (ex_style & WS_EX_NOREDIRECTIONBITMAP as isize) != 0
}

/// 向 Progman 发送未公开消息 `0x052C` 触发 Explorer 分离壁纸层 WorkerW
unsafe fn send_spawn_workerw(progman: HWND, wparam: usize, lparam: isize) {
    let mut _result: usize = 0;
    SendMessageTimeoutW(
        progman,
        0x052C,
        wparam,
        lparam,
        SMTO_NORMAL,
        1000,
        &mut _result as *mut usize,
    );
}

/// Raised Desktop 路径：直接查找 Progman 的子窗口 WorkerW
unsafe fn find_workerw_child(progman: HWND) -> Option<HWND> {
    let w = FindWindowExW(
        progman,
        std::ptr::null_mut(),
        WORKERW_CLASS,
        std::ptr::null(),
    );
    if w.is_null() {
        None
    } else {
        Some(w)
    }
}

/// Classic Desktop 路径：遍历顶层窗口找图标层（含 SHELLDLL_DefView），
/// 取其 Z-order 下一个顶层 WorkerW 兄弟窗口（位于图标层之后、Progman 之上）
unsafe fn find_workerw_classic() -> Option<HWND> {
    let mut found: HWND = std::ptr::null_mut();

    unsafe extern "system" fn enum_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let shell_view = FindWindowExW(
            hwnd,
            std::ptr::null_mut(),
            SHELL_DEFVIEW_CLASS,
            std::ptr::null(),
        );

        if !shell_view.is_null() {
            // FindWindowExW(NULL, hwnd, "WorkerW", NULL) 返回 Z-order 上紧随 hwnd 之后的顶层 WorkerW
            let workerw =
                FindWindowExW(std::ptr::null_mut(), hwnd, WORKERW_CLASS, std::ptr::null());
            if !workerw.is_null() {
                *(lparam as *mut HWND) = workerw;
                return 0; // 已找到，提前终止枚举
            }
        }
        1 // 继续枚举
    }

    EnumWindows(Some(enum_callback), &mut found as *mut HWND as LPARAM);
    if found.is_null() {
        None
    } else {
        Some(found)
    }
}

/// 按探测到的桌面模式查找 WorkerW，失败时自动尝试另一条路径兜底
unsafe fn find_workerw_for_mode(progman: HWND, raised: bool) -> Option<HWND> {
    if raised {
        if let Some(w) = find_workerw_child(progman) {
            info!("WorkerW 查找命中 Raised 路径 (Progman 子窗口): {:?}", w);
            return Some(w);
        }
        warn!("Raised 路径未找到 Progman 子 WorkerW，fallback 到 Classic 顶层查找");
        find_workerw_classic()
    } else {
        if let Some(w) = find_workerw_classic() {
            info!("WorkerW 查找命中 Classic 路径 (顶层兄弟窗口): {:?}", w);
            return Some(w);
        }
        warn!("Classic 路径未找到顶层 WorkerW，fallback 到 Progman 子窗口查找");
        find_workerw_child(progman)
    }
}

/// 触发 WorkerW 创建并返回壁纸嵌入目标窗口句柄
pub(super) unsafe fn spawn_and_find_workerw(progman: HWND) -> Result<HWND> {
    let raised = is_raised_desktop(progman);
    info!(
        "桌面层级探测: {} (Progman=0x{:X})",
        if raised {
            "Raised Desktop (WS_EX_NOREDIRECTIONBITMAP)"
        } else {
            "Classic Desktop"
        },
        progman as usize
    );

    // 优先使用社区验证在 Win10 / Win11 均稳定的 (0x0D, 0x01) 参数；
    // 未命中时补发 (0, 0) 兜底，兼容旧版或特殊 Shell 行为。
    send_spawn_workerw(progman, 0x0D, 0x01);
    if let Some(workerw) = find_workerw_for_mode(progman, raised) {
        return Ok(workerw);
    }

    warn!("0x052C(0xD, 0x1) 后未找到 WorkerW，使用 (0, 0) 重试");
    send_spawn_workerw(progman, 0, 0);
    find_workerw_for_mode(progman, raised).ok_or_else(|| {
        anyhow!("未找到桌面 WorkerW 窗口（若系统关闭了窗口动画效果，Explorer 可能不创建 WorkerW）")
    })
}
