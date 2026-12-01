//! Windows 版本诊断日志
//!
//! 使用 ntdll.dll 的 `RtlGetVersion` 获取真实版本号（不受 manifest 兼容垫片限制），
//! 仅用于启动/嵌入日志排查，不参与桌面层级分支判断（分支由运行时探测
//! `Progman` 的 `WS_EX_NOREDIRECTIONBITMAP` 决定）。

use std::sync::Once;

use log::{info, warn};
use windows_sys::core::w;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

/// 进程生命周期内仅输出一次真实 Windows 版本信息
pub(super) fn log_windows_version_once() {
    static LOGGED: Once = Once::new();
    LOGGED.call_once(|| unsafe {
        let mut osvi: OSVERSIONINFOW = std::mem::zeroed();
        osvi.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;

        type RtlGetVersionFn = unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32;

        let ntdll = GetModuleHandleW(w!("ntdll.dll"));
        if ntdll.is_null() {
            warn!("无法获取 ntdll.dll 句柄，跳过系统版本日志");
            return;
        }

        let Some(proc) = GetProcAddress(ntdll, b"RtlGetVersion\0".as_ptr()) else {
            warn!("无法获取 RtlGetVersion，跳过系统版本日志");
            return;
        };

        let rtl_get_version: RtlGetVersionFn = std::mem::transmute(proc);
        let status = rtl_get_version(&mut osvi as *mut OSVERSIONINFOW);

        if status == 0 {
            info!(
                "Windows 真实版本: {}.{}.{}",
                osvi.dwMajorVersion, osvi.dwMinorVersion, osvi.dwBuildNumber
            );
        } else {
            warn!("RtlGetVersion 失败 (status={})", status);
        }
    });
}
