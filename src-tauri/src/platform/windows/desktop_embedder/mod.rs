//! Win32 桌面壁纸嵌入模块（兼容 Win10 ~ Win11 23H2 ~ Win11 24H2+）
//!
//! 核心原理：
//! 1. `FindWindowW("Progman")` 找到桌面管理窗口
//! 2. 运行时探测 `Progman` 是否带 `WS_EX_NOREDIRECTIONBITMAP`（区分 24H2+ Raised Desktop
//!    与 Win10 / Win11 <24H2 的 Classic Desktop），发送 `0x052C` 并按对应层级查找目标 WorkerW
//! 3. 走统一嵌入管线：WndProc 拦截 `WM_NCCALCSIZE` + 样式清理（按 `EmbedPolicy` 区分
//!    Native/WebView）+ `SetParent` + 父窗口客户区坐标换算 + NC 偏移补偿
//!
//! 模块结构：
//! - `mod.rs`     — 公共 API 入口（`embed_in_desktop` / `unembed_from_desktop` / `map_to_parent`）
//! - `workerw.rs` — 运行时桌面层级探测 + `0x052C` 触发 + WorkerW 查找
//! - `embed.rs`   — 统一嵌入管线（子类化、样式清理、SetParent、坐标换算、NC 补偿）
//! - `wndproc.rs` — WndProc 子类化基础设施（同时被 `monitor_hotplug` 复用）
//! - `version.rs` — `RtlGetVersion` 系统版本诊断日志

mod embed;
mod version;
// 提为 pub(crate)：M20 主窗口热插拔监听（monitor_hotplug）复用 register/find/restore，
// 两者共用同一份 HWND → 原始 WndProc 映射表，保证注销路径一致。
pub(crate) mod wndproc;
mod workerw;

use anyhow::{bail, Context, Result};
use log::info;
use windows_sys::core::w;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetAncestor, GetDesktopWindow, GetWindowLongPtrW, SetParent, SetWindowLongPtrW,
    SetWindowPos, GA_PARENT, GWL_EXSTYLE, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use self::embed::{embed_window, screen_to_parent_origin, MonitorRect};
use self::version::log_windows_version_once;
use self::workerw::spawn_and_find_workerw;

/// 调用方身份：WebView 与 Native 共用同一套嵌入管线，但窗口样式前提不同。
///
/// - `WebView`：tao 创建的 WS_POPUP 无边框窗口。存量方案依赖其原有混合样式，
///   SetParent 的语义不能因为原生渲染器而改变，否则等于让一条已验证可用的路径
///   静默换一种窗口模型。
/// - `Native`：我们自己创建的 WS_POPUP 窗口。SetParent 前必须清掉 WS_POPUP，
///   否则与 WS_CHILD 互斥、`GetParent` 返回 0，窗口不会真正挂进 WorkerW。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmbedPolicy {
    WebView,
    Native,
}

/// 在 Windows 上查找 WorkerW 窗口并将指定 HWND 嵌入桌面层级
///
/// 参数：
/// - `hwnd`: 要嵌入的窗口句柄
/// - `monitor_x`, `monitor_y`: 该显示器在虚拟桌面中的左上角物理坐标
/// - `monitor_width`, `monitor_height`: 该显示器的物理分辨率
///
/// `policy` 控制 Native 与 WebView 各自的样式前提（见 [`EmbedPolicy`]）。
pub fn embed_in_desktop(
    hwnd: isize,
    monitor_x: i32,
    monitor_y: i32,
    monitor_width: i32,
    monitor_height: i32,
    policy: EmbedPolicy,
) -> Result<()> {
    let rect = MonitorRect {
        x: monitor_x,
        y: monitor_y,
        width: monitor_width,
        height: monitor_height,
    };

    log_windows_version_once();
    info!("开始嵌入: HWND=0x{:X}, 显示器区域={:?}", hwnd, rect);

    unsafe {
        // 1. 找到 Progman 窗口
        let progman = FindWindowW(w!("Progman"), std::ptr::null());
        if progman.is_null() {
            bail!("未找到 Progman 窗口");
        }

        // 2. 探测桌面层级、发送 0x052C 并查找目标 WorkerW
        let workerw = spawn_and_find_workerw(progman).context("WorkerW 查找失败")?;

        // 3. 执行统一嵌入管线
        embed_window(hwnd as HWND, workerw, rect, policy).context("嵌入操作失败")?;

        // 4. 显式置顶：最近一次嵌入的窗口必须盖住同一块屏幕区域的旧窗口。
        // Native↔WebView 切换时新旧窗口会短暂同时存在（新建先于旧的销毁，
        // 见 RenderCoordinator::apply_backend），SetParent 之后系统默认的
        // Z-order 没有文档保证，不能依赖它恰好把新窗口放在最上面；
        // 这里用 SWP_NOMOVE | SWP_NOSIZE 只改 Z-order、不动位置尺寸，
        // 确保「新窗口已经挡住旧窗口」这个前提恒成立，新内容画出来之前
        // 新窗口是透明的，用户透过它看到的仍是旧窗口内容，不会露出系统桌面。
        SetWindowPos(
            hwnd as HWND,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );

        // 注意：DWM 圆角裁剪（~1px）已确认无法通过任何窗口级 API 消除，
        // Overscan 方案虽能消除圆角但会导致多屏交接处溢出更明显（色差壁纸下尤为突出）。
        // 权衡后选择接受 1px 圆角溢出——面积更小、更可控。

        info!(
            "嵌入完成: HWND=0x{:X} → WorkerW={:?}, pos=({},{}), size={}x{}",
            hwnd, workerw, rect.x, rect.y, rect.width, rect.height
        );

        Ok(())
    }
}

/// 将虚拟桌面屏幕坐标换算为 `hwnd` 当前父窗口（WorkerW）的客户区相对坐标。
///
/// 供已嵌入窗口在热插拔或分辨率变化后更新几何时调用；
/// 若窗口尚未嵌入（父窗口为空或系统桌面），原样返回输入坐标。
pub fn map_to_parent(hwnd: isize, screen_x: i32, screen_y: i32) -> (i32, i32) {
    unsafe {
        let parent = GetAncestor(hwnd as HWND, GA_PARENT);
        if parent.is_null() || parent == GetDesktopWindow() {
            return (screen_x, screen_y);
        }
        screen_to_parent_origin(parent, screen_x, screen_y)
    }
}

/// 从桌面层级中移除嵌入的窗口
///
/// 必须在 `window.close()` 之前调用：还原 WndProc 需要 HWND 仍然有效，
/// 且紧随其后的 WM_CLOSE / WM_DESTROY 要能回到 tao 自己的窗口过程。
///
/// `SetParent(hwnd, NULL)` 之后、`DestroyWindow` 真正生效之前，窗口会短暂
/// 变回顶层窗口；嵌入阶段可能已经清掉了 `WS_EX_NOACTIVATE`（Native 窗口成为
/// WorkerW 子窗口后不再需要顶层窗口语义），裸露期内这个全屏幕尺寸的窗口有被系统
/// 误判为「前台全屏应用」的风险（`fullscreen_detector` 也从结果侧做了防御，见
/// `monitor_geometry::is_own_wallpaper_window`）。这里补回
/// `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`，从根上让这段裸露期内的窗口
/// 不可被激活/置为前台，双重防御。
pub fn unembed_from_desktop(hwnd: isize) {
    wndproc::restore_and_unregister(hwnd as HWND);

    unsafe {
        SetParent(hwnd as HWND, std::ptr::null_mut());

        let ex_style = GetWindowLongPtrW(hwnd as HWND, GWL_EXSTYLE);
        let guarded_ex_style = ex_style | (WS_EX_NOACTIVATE as isize) | (WS_EX_TOOLWINDOW as isize);
        SetWindowLongPtrW(hwnd as HWND, GWL_EXSTYLE, guarded_ex_style);
    }
    info!("已解除嵌入: HWND=0x{:X}", hwnd);
}
