---
name: win-desktop-embedder
description: Embed Win32 or WebView2/Tauri windows behind Windows desktop icons across Win10 (Classic Desktop) and Win11 24H2+ (Raised Desktop). Use when implementing desktop wallpaper engines, live widgets, WorkerW/Progman SetParent, negative multi-monitor coordinates, or fixing DWM non-client offset and window z-order issues on Windows. Do NOT use for macOS/Linux, standard frameless/always-on-top app windows, or D3D11/DirectComposition rendering setup (see win-d3d11-dcomp-renderer).
---

# Windows Desktop Embedder

Embed an arbitrary Win32 or WebView2 (`tao`/Tauri) window behind the Windows desktop icon layer (`SHELLDLL_DefView`) without relying on brittle Windows build-number checks.

> **Verification Baseline**: Rust `windows-sys 0.59`, tested on **Windows 10** (Classic Desktop) and **Windows 11 24H2 / 25H2** (Raised Desktop).

---

## 1. Core Architecture: Runtime Hierarchy Detection

Do **not** branch on `RtlGetVersion` build numbers (`>= 26100`); use `RtlGetVersion` only for diagnostic logging. Detect the desktop window tree at runtime by inspecting `Progman`'s extended style:

| Desktop Mode | Detection Condition | Target `WorkerW` Location | Primary Lookup |
|---|---|---|---|
| **Raised Desktop** (Win11 24H2+, Canary 26002+) | `(GetWindowLongPtrW(progman, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP) != 0` | Direct child of `Progman` (sibling below `SHELLDLL_DefView`) | `FindWindowExW(progman, NULL, "WorkerW", NULL)` |
| **Classic Desktop** (Win10, Win11 21H2–23H2) | `WS_EX_NOREDIRECTIONBITMAP` bit is `0` | Top-level window immediately after the window hosting `SHELLDLL_DefView` in Z-order | `EnumWindows` → find `FindWindowExW(hwnd, NULL, "SHELLDLL_DefView", NULL) != NULL` → `FindWindowExW(NULL, hwnd, "WorkerW", NULL)` |

### Spawning & Lookup Rules
1. Locate `Progman`: `FindWindowW("Progman", NULL)`.
2. Send undocumented spawn message `0x052C` via `SendMessageTimeoutW(..., SMTO_NORMAL, 1000, &mut result)`:
   - First attempt: `wparam = 0x0D`, `lparam = 0x01` (stable across Win10 and Win11).
   - Fallback if `WorkerW` is still missing: retry with `wparam = 0`, `lparam = 0`.
3. Look up the mode's primary path first; if missing, automatically fall back to the other path.
4. **Known OS prerequisite**: If the user disabled Windows visual animations, Explorer may refuse to spawn `WorkerW`.

---

## 2. Unified Embed Pipeline (Both Classic & Raised)

Both desktop modes execute the exact same 8-step embed sequence:

1. **Subclass `WndProc` before `SetParent`**: Intercept `WM_NCCALCSIZE` and return `0` to suppress the ~8px hidden non-client border DWM injects when reparenting. Store `HWND -> original_wndproc` in a thread-safe `HashMap<isize, isize>` (no fixed monitor slot cap). See `references/wndproc-subclass.md`.
2. **Strip window frame styles (`GWL_STYLE`)**: Clear `WS_CAPTION | WS_THICKFRAME | WS_BORDER | WS_DLGFRAME`, set `WS_CHILD | WS_VISIBLE`.
   - **`EmbedPolicy::Native` (self-created `WS_POPUP` HWND)**: **MUST** clear `WS_POPUP`. `WS_POPUP` and `WS_CHILD` are mutually exclusive per MSDN `SetParent` rules; leaving `WS_POPUP` set makes `SetParent` assign an owner instead of a true child (`GetParent` returns `0`).
   - **`EmbedPolicy::WebView` (tao/Tauri borderless window)**: Do **not** strip `WS_POPUP`—preserve tao's existing hybrid style model.
3. **Strip extended border styles (`GWL_EXSTYLE`)**: Clear `WS_EX_CLIENTEDGE | WS_EX_STATICEDGE | WS_EX_WINDOWEDGE | WS_EX_DLGMODALFRAME`, add `WS_EX_TRANSPARENT` (mouse click-through).
   - *Note for DirectComposition native windows*: After `embed_in_desktop`, call a post-embed style normalization pass to clear `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` while **keeping** `WS_EX_NOREDIRECTIONBITMAP`.
4. **Flush frame geometry**: `SetWindowPos(..., SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE)`.
5. **Reparent**: `SetParent(hwnd, workerw)` (fail if return is null).
6. **Second `SWP_FRAMECHANGED`**: Trigger `WM_NCCALCSIZE` again under the new parent.
7. **Coordinate conversion + positioning**:
   - Monitor coordinates from `MONITORINFOEXW` are virtual-desktop physical pixels and can be **negative** when a secondary monitor sits left of or above the primary monitor.
   - Always convert `(rect.x, rect.y)` with `ScreenToClient(workerw, &mut pt)` before calling `MoveWindow(hwnd, local_x, local_y, rect.width, rect.height, 1)`.
   - For `EmbedPolicy::Native`, assert `GetParent(hwnd) == workerw`.
8. **Measure & compensate residual NC offset + force Z-order**:
   - Compute residual insets via `GetWindowRect`, `GetClientRect`, and `ClientToScreen(hwnd, {0,0})`. If any edge is non-zero, call `MoveWindow(hwnd, local_x - left, local_y - top, width + left + right, height + top + bottom, 1)`.
   - Force `SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)` so newly embedded windows deterministically cover older windows during seamless backend switches (e.g. Native ↔ WebView).

---

## 3. Runtime Repositioning & Safe Unembed

### Repositioning After Hotplug / Resolution Change
Never pass raw virtual-desktop coordinates to `SetWindowPos` on an embedded child. Query the current parent via `GetAncestor(hwnd, GA_PARENT)`; if non-null and not `GetDesktopWindow()`, convert via `ScreenToClient(parent, &mut pt)` first.

### Safe `unembed_from_desktop(hwnd)` Order (Critical)
Must run **before** `DestroyWindow` / `window.close()`:
1. **Restore original `WndProc` first, then remove from map** while holding the map lock. Reversing this order creates a race window where incoming messages miss the map and bypass tao's `WndProc`; skipping removal leaks stale entries that cause wild-pointer jumps when Windows recycles the `HWND`.
2. Call `SetParent(hwnd, NULL)`.
3. **Re-apply `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` immediately**: Between `SetParent(hwnd, NULL)` and `DestroyWindow`, the full-screen window briefly becomes a top-level window. Without these flags, fullscreen-app detectors can false-positive on your own dying wallpaper window.

### Startup Deadlock Warning (Tauri / GUI Loops)
`SendMessageTimeoutW(progman, 0x052C, ...)` is synchronous IPC. In Tauri 2, calling `embed_in_desktop` inside `setup` via `block_on` before the main event loop starts can deadlock/stall startup. Always spawn embedding asynchronously after `setup` returns, and offload blocking Win32 calls via `spawn_blocking`.

---

## 4. Falsified Approaches & Known Limitations

Do **not** waste time re-attempting these verified dead ends:

| Attempted Approach | Why It Fails |
|---|---|
| `DWMWA_WINDOW_CORNER_PREFERENCE` | Ignored on `WS_CHILD` windows |
| `DWMWA_NCRENDERING_POLICY` | Does not disable compositor-level corner clipping |
| `SetWindowRgn` | Ignored by DWM composition pipeline |
| `DwmExtendFrameIntoClientArea` | No effect on embedded child windows |
| Direct child of `Progman` + Z-order timer | High-frequency flicker; unstable on Win11 25H2 |
| Frontend CSS margin/transform compensation | WebView viewport is clipped to the HWND client area |
| Overscan (inflating window rect by 2–4px) | Eliminates ~1px corners, but bleeds visibly across adjacent multi-monitor seams |

**Accepted limitation**: Win11 24H2/25H2 DWM enforces ~1px top-corner rounding on embedded child surfaces with no window-level opt-out API. Accept ~1px corner rounding rather than breaking multi-monitor seams with overscan.

---

## 5. Reference Templates

Read `references/wndproc-subclass.md` when implementing:
- Thread-safe `OnceLock<Mutex<HashMap<isize, isize>>>` subclass registry + `subclass_wndproc`
- `NcOffset` measurement (`GetWindowRect` / `GetClientRect` / `ClientToScreen`)
- `RtlGetVersion` manifest-bypassing diagnostic probe
