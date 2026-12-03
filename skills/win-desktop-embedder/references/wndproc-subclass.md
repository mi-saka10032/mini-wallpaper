# WndProc Subclassing & NC Offset Measurement Reference

Minimal `windows-sys 0.59` templates verified on Windows 10 and Windows 11 24H2/25H2.

## 1. Dynamic Subclass Registry (`wndproc.rs`)

```rust
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, SetWindowLongPtrW, GWL_WNDPROC, WM_NCCALCSIZE,
};

fn subclass_map() -> &'static Mutex<HashMap<isize, isize>> {
    static MAP: OnceLock<Mutex<HashMap<isize, isize>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register_subclass(hwnd: HWND, original_proc: isize) {
    if let Ok(mut map) = subclass_map().lock() {
        map.insert(hwnd as isize, original_proc);
    }
}

pub fn find_original_wndproc(hwnd: HWND) -> Option<isize> {
    subclass_map()
        .lock()
        .ok()
        .and_then(|map| map.get(&(hwnd as isize)).copied())
}

/// Restore original WndProc BEFORE removing from the map while holding the lock.
pub fn restore_and_unregister(hwnd: HWND) {
    let hwnd_val = hwnd as isize;
    let Ok(mut map) = subclass_map().lock() else {
        return;
    };
    let Some(&original_proc) = map.get(&hwnd_val) else {
        return;
    };
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_WNDPROC, original_proc);
    }
    map.remove(&hwnd_val);
}

pub unsafe extern "system" fn subclass_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCALCSIZE {
        return 0;
    }
    if let Some(original_proc) = find_original_wndproc(hwnd) {
        type WndProcFn = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
        let fn_ptr: WndProcFn = std::mem::transmute(original_proc as usize);
        CallWindowProcW(Some(fn_ptr), hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
```

## 2. Measuring & Compensating Hidden DWM Non-Client Insets

```rust
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect, MoveWindow};

struct NcOffset {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl NcOffset {
    fn has_offset(&self) -> bool {
        self.left != 0 || self.top != 0 || self.right != 0 || self.bottom != 0
    }
}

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
    }
}

unsafe fn position_and_compensate(
    hwnd: HWND,
    workerw: HWND,
    screen_x: i32,
    screen_y: i32,
    width: i32,
    height: i32,
) {
    let mut pt = POINT { x: screen_x, y: screen_y };
    let (local_x, local_y) = if ScreenToClient(workerw, &mut pt) != 0 {
        (pt.x, pt.y)
    } else {
        (screen_x, screen_y)
    };

    MoveWindow(hwnd, local_x, local_y, width, height, 1);

    let nc = measure_nc_offset(hwnd);
    if nc.has_offset() {
        MoveWindow(
            hwnd,
            local_x - nc.left,
            local_y - nc.top,
            width + nc.left + nc.right,
            height + nc.top + nc.bottom,
            1,
        );
    }
}
```

## 3. Diagnostic OS Version Probe (`RtlGetVersion`)

Use only for logging (bypasses manifest compatibility shims that lie via `GetVersionExW`); never use it to branch Raised vs Classic desktop logic:

```rust
use windows_sys::core::w;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

unsafe fn query_real_windows_version() -> Option<(u32, u32, u32)> {
    let mut osvi: OSVERSIONINFOW = std::mem::zeroed();
    osvi.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
    type RtlGetVersionFn = unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32;

    let ntdll = GetModuleHandleW(w!("ntdll.dll"));
    if ntdll.is_null() {
        return None;
    }
    let proc = GetProcAddress(ntdll, b"RtlGetVersion\0".as_ptr())?;
    let rtl_get_version: RtlGetVersionFn = std::mem::transmute(proc);
    (rtl_get_version(&mut osvi) == 0)
        .then_some((osvi.dwMajorVersion, osvi.dwMinorVersion, osvi.dwBuildNumber))
}
```
