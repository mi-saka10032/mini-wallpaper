---
name: win-d3d11-dcomp-renderer
description: Build a single-device D3D11 + DirectComposition multi-monitor desktop renderer on Windows to replace heavy multi-WebView2 windows. Use when creating WS_EX_NOREDIRECTIONBITMAP windows, composition flip-model swapchains, premultiplied-alpha two-pass crossfade shaders, multi-monitor extend viewports, ResizeBuffers, or DXGI DeviceLost recovery. Do NOT use for 3D game engines, cross-platform wgpu/Skia renderers, or Media Foundation decoding details (see win-mf-video-pipeline).
---

# Windows D3D11 + DirectComposition Renderer

Render images, animated GIF/WebP, and NV12 video across multiple embedded Windows desktop monitors using **one shared `ID3D11Device`** and per-monitor DirectComposition swapchains.

> **Verification Baseline**: Rust `windows 0.61`, tested on **Windows 10** and **Windows 11 24H2 / 25H2**.

---

## 1. Thread & Ownership Boundaries

Maintain a strict one-way dependency graph: `device ← render → decode`, orchestrated by a single dedicated **renderer thread**.

### Renderer Thread Initialization Order (Strict)
1. `CoInitializeEx(COINIT_APARTMENTTHREADED)` via RAII `ComScope` (STA required because this thread owns HWNDs and pumps messages; treat `S_FALSE` as owned and `RPC_E_CHANGED_MODE` as unowned).
2. `MFStartup` (process-wide refcount; **must** happen after COM init).
3. `SharedDevice::new()` → `D3D11CreateDevice` + compile 3 HLSL shaders + build 9-object `QuadPipeline` + start video worker host.
4. Per monitor: `NativeWindow::new` → `embed_in_desktop` → `window.show()` → `normalize_native_ex_style()` → `create_composition_swap_chain`.

### Why Decode Workers MUST NOT Own DirectComposition / HWNDs
DirectComposition is COM, so the constraint is architectural rather than "COM cannot cross threads":
- **HWND message pump** is thread-local to the creating thread; blocking `ReadSample` / first-frame waits in a worker freeze `WM_DISPLAYCHANGE`, `WM_DPICHANGED`, and window responsiveness.
- **`ID3D11DeviceContext`** is not thread-safe; all surfaces share one immediate context on the renderer thread.
- **Crossfade & multi-monitor sync** require one central 60fps Present loop to freeze `from`/`to` video clocks and share one `Arc` across mirror/extend surfaces.

Therefore: **decode workers only produce textures/frames; the renderer thread owns all HWNDs, swapchains, and DirectComposition trees.**

---

## 2. Hard Invariants (Frequent Failure Points)

| Invariant | Failure Mode If Violated |
|---|---|
| Declare `WS_EX_NOREDIRECTIONBITMAP` in `CreateWindowExW` | Adding it after creation leaves a GDI redirection bitmap in DWM composition, causing broken sampling on Win11 24H2+ |
| Use `CreateSwapChainForComposition` with `DXGI_FORMAT_B8G8R8A8_UNORM`, `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`, `DXGI_ALPHA_MODE_PREMULTIPLIED`, `BufferCount = 2` | BitBlt HWND swapchains are not sampled cleanly by the 24H2 desktop composition tree |
| Keep all 4 COM objects alive (`IDXGISwapChain1`, `IDCompositionDevice`, `IDCompositionTarget`, `IDCompositionVisual`) | Dropping `device`/`target`/`visual` detaches the visual from the desktop tree (black/invisible window) |
| Post-embed `normalize_native_ex_style`: clear `WS_EX_TRANSPARENT \| WS_EX_NOACTIVATE \| WS_EX_TOOLWINDOW`, keep `WS_EX_NOREDIRECTIONBITMAP` | Leaves top-level window semantics or unnecessary click-through bit on DirectComposition child |
| Present one fully transparent frame (`[0, 0, 0, 0]`) + `Commit()` right after surface creation | DirectComposition flashes opaque black before the first media frame arrives |
| Set `D3D11_CULL_NONE` in `D3D11_RASTERIZER_DESC` | Fullscreen `TRIANGLESTRIP` quad winding can get back-face culled into blank output |
| Re-bind RTV from `swap_chain.GetBuffer(0)` every frame | Flip-model swapchains rotate backbuffers after each `Present` |
| Unbind RTV (`OMSetRenderTargets(&[None], None)`) and drop `ID3D11RenderTargetView` **before** `ResizeBuffers` | `ResizeBuffers` fails with `DXGI_ERROR_INVALID_CALL` |
| Premultiplied 2-pass crossfade: Pass 1 draws `from` at `alpha = 1.0`, Pass 2 draws `to` at `alpha = progress` with `ONE / INV_SRC_ALPHA` | Applying alpha to both passes double-attenuates `from` and causes mid-fade darkening; non-premultiplied output pulls RT alpha `< 1` and darkens the desktop |
| Single `SharedDevice` for all monitors | D3D11 SRVs cannot be bound across different devices; mirror/extend groups must share one `ID3D11Device` and `QuadPipeline` |

---

## 3. Three-Layer Content State & Idle Tick Discipline

Each `RenderSurface` maintains three media slots:
- **`wallpaper`**: Currently displayed media (remains `from` during crossfade).
- **`transition`**: `{ to, to_fit_mode, started_at }` — active fade target; renderer freezes both `from` and `to` video clocks until `finish_transition` promotes `to`.
- **`pending`**: Latest-only queue (capacity 1, overwrite on rapid switch). Never use an unbounded FIFO—each queued video holds DXVA/SourceReader GPU resources and causes memory spikes.

### Frame Pacing & Startup Clearing
- Only run 16ms continuous ticks when `needs_continuous_frames()` is true (video, animated GIF/WebP, or active/pending crossfade). Static images idle to save GPU/CPU.
- When `has_wallpaper && !has_drawable_frame()` (e.g., video waiting for first decoded frame), clear RTV to transparent `[0.0, 0.0, 0.0, 0.0]` so the system wallpaper shows through instead of green/black frames.

---

## 4. `DeviceLost` Whole-Group Recovery

Check both `bind_current_backbuffer()` (wrapped in `anyhow::Error`—walk `.chain()` for `windows::core::Error`) and `swap_chain.Present()` (`windows::core::Error`) against:
- `DXGI_ERROR_DEVICE_REMOVED`
- `DXGI_ERROR_DEVICE_RESET`
- `DXGI_ERROR_DRIVER_INTERNAL_ERROR`

When **any** monitor reports device lost:
1. **Never retry a single surface**—every SRV and swapchain on `SharedDevice` is invalid simultaneously.
2. Destroy **all** surfaces (`OMSetRenderTargets(None)` → clear media → idempotent `unembed_from_desktop` → drop `NativeWindow`), drop `SharedDevice`, discard frame caches, and invalidate in-flight image decode generations.
3. Invoke an injected `DeviceLostHandler` callback so upper layers notify the UI and clean up any WebView2 fallback windows.
4. Rebuild `SharedDevice` and surfaces lazily on the next command.

---

## 5. Multi-Monitor Extend & Dual-Backend Switching

- **Extend viewport**: Compute the union rect across **all** active monitors (including ones without wallpaper yet). Recompute and push group viewports whenever any monitor's geometry, backend, or display mode changes.
- **Cross-backend switch (Native ↔ WebView)**: Create and embed the new backend on top (`HWND_TOP`) → push content → wait a short grace period (~50ms for Native, ~300ms for WebView) → tear down old backend. Snapshot `(previous_backend, previous_wid)` *before* switching so cross-backend switches always hard-cut (`crossfade = false`).

---

## 6. Reference Templates

- `references/dcomp-swapchain.md` — `NativeWindow` creation, `CreateSwapChainForComposition` + DirectComposition binding, `ResizeBuffers`, and `DeviceLost` helper
- `references/shaders-and-blend.md` — Exact HLSL (`vs_main`, `ps_main`, `ps_nv12`), 48-byte `#[repr(C)] FadeConstants`, `QuadPipeline` blend/rasterizer config
