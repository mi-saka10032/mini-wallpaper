//! 统一桌面嵌入管线（兼容 Win10 ~ Win11 23H2 ~ Win11 24H2+）
//!
//! 无论桌面层级是 Classic（顶层 WorkerW）还是 Raised Desktop（Progman 子 WorkerW），
//! 嵌入步骤一致：
//! 1. 子类化 WndProc 拦截 WM_NCCALCSIZE，消除 DWM 注入的隐藏 NC 边框
//! 2. 清理边框样式；`EmbedPolicy::Native` 按 MSDN SetParent 规范清 `WS_POPUP`、设 `WS_CHILD`
//! 3. `SetParent` 嵌入目标 WorkerW 并刷新非客户区帧
//! 4. 将虚拟桌面坐标换算为父窗口客户区坐标后定位
//! 5. 测量 NC 偏移，非 0 时自动 MoveWindow 反向补偿

use anyhow::{bail, Result};
use log::{debug, info, warn};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetParent, GetWindowLongPtrW, GetWindowRect, MoveWindow, SetParent,
    SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, GWL_WNDPROC, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_DLGFRAME, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_STATICEDGE, WS_EX_TRANSPARENT,
    WS_EX_WINDOWEDGE, WS_POPUP, WS_THICKFRAME, WS_VISIBLE,
};

use super::wndproc::{register_subclass, restore_and_unregister, subclass_wndproc};
use super::EmbedPolicy;

/// 显示器矩形区域（虚拟桌面物理坐标 + 物理分辨率）
///
/// `x` / `y` 是相对整个虚拟桌面的左上坐标，副屏位于主屏左/上方时可能为负；
/// 嵌入为 WorkerW 子窗口后需经 [`screen_to_parent_origin`] 换算为父窗口客户区坐标。
#[derive(Debug, Clone, Copy)]
pub(super) struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// 将虚拟桌面屏幕坐标换算为父窗口客户区坐标
///
/// 当副屏位于主屏左/上方时，虚拟桌面原点与 WorkerW 左上角均为负坐标；
/// 子窗口传给 `MoveWindow` / `SetWindowPos` 的位置必须相对父窗口客户区，
/// 否则多屏壁纸会整体偏移。主屏在左上 `(0, 0)` 时换算结果与原坐标恒等。
pub(super) unsafe fn screen_to_parent_origin(
    parent: HWND,
    screen_x: i32,
    screen_y: i32,
) -> (i32, i32) {
    let mut pt = POINT {
        x: screen_x,
        y: screen_y,
    };
    if ScreenToClient(parent, &mut pt) != 0 {
        (pt.x, pt.y)
    } else {
        warn!(
            "ScreenToClient 失败 (parent={:?}, pos=({}, {}))，回退使用原始屏幕坐标",
            parent, screen_x, screen_y
        );
        (screen_x, screen_y)
    }
}

/// NC 偏移测量结果：客户区四边相对窗口的隐藏边距，外加客户区尺寸。
///
/// 用于判断 SetParent 后 DWM 是否通过 WM_NCCALCSIZE 注入了不可见边框；
/// 只要四边任一非 0 就需用 MoveWindow 反向补偿，否则壁纸会错位。
struct NcOffset {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    client_w: i32,
    client_h: i32,
}

impl NcOffset {
    fn has_offset(&self) -> bool {
        self.left != 0 || self.top != 0 || self.right != 0 || self.bottom != 0
    }
}

/// 测量窗口的 NC（非客户区）偏移
///
/// 用 GetWindowRect / GetClientRect / ClientToScreen 三者差值反推四边边距：
/// 单独问任何一个 API 都拿不到「被 DWM 注入」的不可见边框。
unsafe fn measure_nc_offset(hwnd: HWND) -> NcOffset {
    let mut win_rect: RECT = std::mem::zeroed();
    GetWindowRect(hwnd, &mut win_rect);

    let mut client_rect: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut client_rect);

    let mut client_origin = POINT { x: 0, y: 0 };
    ClientToScreen(hwnd, &mut client_origin);

    NcOffset {
        left: client_origin.x - win_rect.left,
        top: client_origin.y - win_rect.top,
        right: win_rect.right - (client_origin.x + client_rect.right),
        bottom: win_rect.bottom - (client_origin.y + client_rect.bottom),
        client_w: client_rect.right - client_rect.left,
        client_h: client_rect.bottom - client_rect.top,
    }
}

/// 子类化回滚守卫：embed_window 在 register_subclass 之后若中途失败，自动还原 WndProc
/// 并注销 subclass_map 条目，避免残留导致后续 HWND 复用踩野指针。
struct SubclassGuard {
    hwnd: HWND,
    armed: bool,
}

impl SubclassGuard {
    fn new(hwnd: HWND) -> Self {
        Self { hwnd, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for SubclassGuard {
    fn drop(&mut self) {
        if self.armed {
            restore_and_unregister(self.hwnd);
        }
    }
}

/// 将目标窗口嵌入指定 WorkerW 并定位到目标显示器区域
pub(super) unsafe fn embed_window(
    hwnd: HWND,
    workerw: HWND,
    rect: MonitorRect,
    policy: EmbedPolicy,
) -> Result<()> {
    // 1. 子类化 WndProc：拦截 WM_NCCALCSIZE
    let original_proc = GetWindowLongPtrW(hwnd, GWL_WNDPROC);
    let mut subclass_guard = if original_proc != 0 {
        register_subclass(hwnd, original_proc);
        let new_proc = subclass_wndproc as *const () as isize;
        SetWindowLongPtrW(hwnd, GWL_WNDPROC, new_proc);
        debug!(
            "WndProc 已替换: orig=0x{:X}, new=0x{:X}",
            original_proc, new_proc
        );
        Some(SubclassGuard::new(hwnd))
    } else {
        warn!("GetWindowLongPtrW(GWL_WNDPROC) 返回 0，跳过子类化");
        None
    };

    // 2. 清除窗口样式中的所有边框位
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    let mut clean_style = style
        & !(WS_CAPTION as isize)
        & !(WS_THICKFRAME as isize)
        & !(WS_BORDER as isize)
        & !(WS_DLGFRAME as isize);
    if policy == EmbedPolicy::Native {
        // WS_POPUP 与 WS_CHILD 互斥（MSDN SetParent 规范，全版本通用）。
        // 原生窗口以 WS_POPUP 创建，不清掉这一位 SetParent 只会设 owner、GetParent 仍为 0。
        // WebView 窗口（tao 创建）必须保持原有混合样式，不能走这个分支。
        clean_style &= !(WS_POPUP as isize);
    }
    clean_style |= WS_CHILD as isize | WS_VISIBLE as isize;
    SetWindowLongPtrW(hwnd, GWL_STYLE, clean_style);

    // 3. 清除扩展样式边框 + 设置 Transparent（鼠标穿透）
    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let clean_ex = (ex_style
        & !(WS_EX_CLIENTEDGE as isize)
        & !(WS_EX_STATICEDGE as isize)
        & !(WS_EX_WINDOWEDGE as isize)
        & !(WS_EX_DLGMODALFRAME as isize))
        | WS_EX_TRANSPARENT as isize;
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, clean_ex);

    // 4. SWP_FRAMECHANGED 触发 WM_NCCALCSIZE（被子类化 WndProc 拦截返回 0）
    SetWindowPos(
        hwnd,
        std::ptr::null_mut(),
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
    );
    debug!("样式已清理，SWP_FRAMECHANGED 已发送");

    // 5. SetParent 嵌入
    let prev_parent = SetParent(hwnd, workerw);
    if prev_parent.is_null() {
        bail!("SetParent 失败");
    }

    // 6. 嵌入后再次 FRAMECHANGED，确保子窗口帧几何刷新
    SetWindowPos(
        hwnd,
        std::ptr::null_mut(),
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
    );

    // 7. 换算到 WorkerW 客户区坐标并定位到目标显示器
    let (local_x, local_y) = screen_to_parent_origin(workerw, rect.x, rect.y);
    MoveWindow(hwnd, local_x, local_y, rect.width, rect.height, 1);

    // 原生路径校验父子关系是否真正建立；WebView 路径保留 WS_POPUP 混合样式，
    // GetParent 语义与纯 WS_CHILD 不同，不能用同一标准判失败。
    if policy == EmbedPolicy::Native && GetParent(hwnd) != workerw {
        bail!("SetParent 后父窗口不匹配");
    }

    // 8. 验证 NC 偏移，必要时基于父窗口相对坐标补偿
    let nc = measure_nc_offset(hwnd);
    info!(
        "NC 偏移验证: L={} T={} R={} B={}, client={}x{}, target={}x{}",
        nc.left, nc.top, nc.right, nc.bottom, nc.client_w, nc.client_h, rect.width, rect.height
    );

    if nc.has_offset() {
        warn!("NC 偏移仍存在，执行 MoveWindow 补偿");
        let comp_x = local_x - nc.left;
        let comp_y = local_y - nc.top;
        let comp_w = rect.width + nc.left + nc.right;
        let comp_h = rect.height + nc.top + nc.bottom;
        MoveWindow(hwnd, comp_x, comp_y, comp_w, comp_h, 1);
        info!(
            "NC 补偿完成: pos=({}, {}), size={}x{}",
            comp_x, comp_y, comp_w, comp_h
        );
    } else {
        info!("WM_NCCALCSIZE 拦截成功，NC 偏移已消除");
    }
    if let Some(guard) = subclass_guard.as_mut() {
        guard.disarm();
    }
    Ok(())
}
