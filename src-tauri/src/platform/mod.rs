//! 平台适配层
//!
//! 按操作系统分层：`windows` 仅在 Windows 目标下编译，承载窗口嵌入等平台
//! 相关实现；`wallpaper_renderer` 是跨平台的渲染契约与 backend 选择逻辑；
//! `global_shortcut` / `tray` 为各平台共用的能力封装。

#[cfg(target_os = "windows")]
pub mod windows;

pub mod asset_scope;
pub mod global_shortcut;
pub mod tray;
pub mod video_thumbnail;
pub mod wallpaper_renderer;

/// 展示用路径：Windows 的 canonicalize 会带 `\\?\` 扩展长度前缀，
/// 对 Shell API 与用户都不友好；DB 内仍存 canonical 形式供 asset scope 校验。
/// 平台差异只在这里收敛一次。
pub fn display_path(path: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        windows::recycle_bin::strip_extended_prefix(path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        path.to_string()
    }
}
