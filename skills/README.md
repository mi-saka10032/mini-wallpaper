# Agent Skills

Production-verified, standalone Rust/Windows Agent Skills distilled from **Mini Wallpaper**'s Windows desktop embedding, native GPU rendering, and Media Foundation video/audio pipelines.

All skills follow the open `skills/<name>/SKILL.md` progressive-disclosure standard (compatible with **Claude Code**, **Cursor**, **Codex**, **OpenCode**, and **omp**).

> **Verification Baseline**: Rust `windows 0.61` / `windows-sys 0.59`, verified on **Windows 10** (Classic Desktop) and **Windows 11 24H2 / 25H2** (Raised Desktop).

---

## Available Skills

| Skill | Target Domain | Core Value | Do NOT Use When |
|---|---|---|---|
| [`win-desktop-embedder`](./win-desktop-embedder/SKILL.md) | Win32 / WebView2 desktop icon-layer embedding | Runtime `WS_EX_NOREDIRECTIONBITMAP` detection (Win10 Classic & Win11 24H2+ Raised), `0x052C` dual-param fallback, `WM_NCCALCSIZE` WndProc subclassing, `EmbedPolicy::{Native, WebView}`, negative multi-monitor `ScreenToClient`, safe `unembed`, and 7 falsified approaches | macOS/Linux, normal frameless or always-on-top windows |
| [`win-d3d11-dcomp-renderer`](./win-d3d11-dcomp-renderer/SKILL.md) | Single-device D3D11 + DirectComposition multi-monitor renderer | Creation-time `WS_EX_NOREDIRECTIONBITMAP`, `CreateSwapChainForComposition` (`FLIP_SEQUENTIAL` + `PREMULTIPLIED`), `D3D11_CULL_NONE`, per-frame flip-model RTV rebind, `ResizeBuffers`, premultiplied 2-pass crossfade, whole-group `DeviceLost` recovery | 3D game engines, cross-platform wgpu/Skia renderers |
| [`win-mf-video-pipeline`](./win-mf-video-pipeline/SKILL.md) | Zero-FFmpeg Windows Media Foundation playback & thumbnail extraction | Dual-path split (DXVA NV12 + Keyed Mutex staging texture + `Arc::as_ptr` dedup + WASAPI vs CPU RGB32 + `ENABLE_VIDEO_PROCESSING`), COM/MF RAII drop order, `YuvCoeffs` BT.601/709 fallback, HRESULT cheat sheet | Cross-platform decoding, FFmpeg pipelines, native WebM/MKV decoding |

> Looking to contribute to **Mini Wallpaper** itself? Read [`../AGENTS.md`](../AGENTS.md) for repo-specific layering, conventions, and verification commands.

---

## How to Install / Load

### Option 1: Copy into your Agent's skills directory

```bash
# Clone the repo
git clone https://github.com/mi-saka10032/mini-wallpaper.git

# Claude Code (user-level or project-level)
cp -r mini-wallpaper/skills/* ~/.claude/skills/
# or per-project:
cp -r mini-wallpaper/skills/* ./.claude/skills/

# Cursor
cp -r mini-wallpaper/skills/* ./.cursor/skills/

# Codex / OpenCode / omp (Agent Skills standard path)
cp -r mini-wallpaper/skills/* ~/.agents/skills/
```

### Option 2: Point your Agent directly to a `SKILL.md`

When working inside a repo or referencing from GitHub, mention the skill name or path directly in your prompt (e.g., `skills/win-desktop-embedder/SKILL.md`).

---

## Prompt Examples / 调用示例

Copy and adapt these prompts to trigger the corresponding skill accurately:

### 1. `win-desktop-embedder`
- **EN**: *"Using `win-desktop-embedder`, embed our Tauri/Win32 window behind Windows desktop icons across both Win10 and Win11 24H2+, handle negative coordinates on left/top secondary monitors, eliminate the ~8px DWM non-client offset, and ensure safe unembed on exit."*
- **ZH**: *"使用 `win-desktop-embedder` skill，将我们的 Win32/WebView2 窗口嵌入 Win10 和 Win11 24H2+ 桌面图标层之下，处理多屏负坐标与 ~8px 非客户区偏移，并在退出时安全反嵌入避免全屏检测误判。"*

### 2. `win-d3d11-dcomp-renderer`
- **EN**: *"Using `win-d3d11-dcomp-renderer`, build a single-device D3D11 + DirectComposition renderer for multiple embedded desktop monitors with premultiplied 2-pass crossfade, `ResizeBuffers` on resolution change, and whole-group `DeviceLost` recovery."*
- **ZH**: *"使用 `win-d3d11-dcomp-renderer` skill，用单 D3D11 设备 + DirectComposition 实现多屏桌面渲染器，包含预乘两 pass crossfade、分辨率变化时的 `ResizeBuffers` 重建，以及整组 `DeviceLost` 恢复。"*

### 3. `win-mf-video-pipeline`
- **EN**: *"Using `win-mf-video-pipeline`, implement zero-FFmpeg Windows Media Foundation video playback (DXVA NV12 + Keyed Mutex staging texture + multi-monitor `Arc` dedup + WASAPI sidecar audio) and a separate CPU RGB32 single-frame thumbnail extractor."*
- **ZH**: *"使用 `win-mf-video-pipeline` skill，零 FFmpeg 实现 Windows Media Foundation 视频播放（DXVA NV12 + Keyed Mutex staging 纹理 + 多屏去重 + WASAPI 伴音），并独立实现 CPU RGB32 单帧缩略图抽取。"*
