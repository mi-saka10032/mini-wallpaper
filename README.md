<div align="center">

<img src="src-tauri/icons/icon.png" width="128" height="128" alt="Mini Wallpaper Logo" />

# Mini Wallpaper

🖼️ A lightweight, native-rendered Windows desktop wallpaper manager

[![License](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Tauri](https://img.shields.io/badge/Tauri-2.0-FFC131?logo=tauri&logoColor=white)](https://v2.tauri.app/)
[![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=white)](https://react.dev/)
[![TypeScript](https://img.shields.io/badge/TypeScript-5.8-3178C6?logo=typescript&logoColor=white)](https://www.typescriptlang.org/)
[![Rust](https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Direct3D 11](https://img.shields.io/badge/Direct3D_11-DirectComposition-0078D4?logo=windows&logoColor=white)](docs/NATIVE_RENDERER_TECH_DOC.md)
[![SQLite](https://img.shields.io/badge/SQLite-SeaORM-003B57?logo=sqlite&logoColor=white)](https://www.sea-ql.org/SeaORM/)

**[简体中文](README-zh.md) | English**

</div>

---

## ✨ Features

### 🚀 Native Rendering Engine (Windows 10 & Windows 11 24H2+)
- **Direct3D 11 + DirectComposition** — Single shared GPU device renders images (`jpg`/`png`/`bmp`/`webp`), animated GIFs, and hardware-decoded videos directly behind desktop icons, replacing heavy multi-WebView2 windows
- **Zero-FFmpeg Native Video & Audio** — Hardware DXVA NV12 decoding via Windows Media Foundation, GPU BT.601/BT.709 color conversion, WASAPI audio with global volume control, and smooth premultiplied-alpha **crossfade transitions**
- **Automatic WebView Fallback** — Seamlessly falls back to WebView2 for containers outside Media Foundation (e.g. `webm`, `mkv`) without exposing the desktop during switches
- **Full Win10 & Win11 24H2+ Compatibility** — Runtime `Progman`/`WorkerW` hierarchy detection supporting both Classic Desktop and Raised Desktop with negative multi-monitor coordinates

### 🖥️ Multi-Monitor & Desktop Workflows
- **Display Modes** — Independent per-monitor wallpapers, **Mirror**, and **Extend** (single image/video seamlessly spanned across all monitors with shared frame clock)
- **Visual Monitor Layout & Fit Modes** — Interactive monitor visualizer with `cover` / `contain` / `fill` / `center` fit modes
- **Monitor Hotplug & DPI Awareness** — Real-time `WM_DISPLAYCHANGE` / `WM_DPICHANGED` adaptation
- **Desktop Scene Snapshots** — Save and one-click restore complete multi-monitor setups (display mode, collections, wallpapers, intervals) from the app or system tray
- **Fullscreen Auto-Pause** — Automatically pauses video playback and rendering when a fullscreen app or game is detected

### 🗂️ Library, Watched Folders & Organization
- **Local Import & Watched Folders** — Import via file dialog or native drag-and-drop, or link external **Watched Folders** (zero file duplication, configurable background sync interval, manual rescan, and native Media Foundation video thumbnail extraction)
- **Rich Collection System** — Manual collections, built-in **My Favorites**, **Tag Collections**, and rule-driven **Smart Collections** (filter by type, resolution, orientation, tags, play count, etc.)
- **Smooth Rotation & Gallery** — Sequential playback and repeat-free **shuffle deck** random playback, lightbox preview with filmstrip & inline rename, drag-and-drop sorting, sidebar section reordering, and soft-delete **Recycle Bin** with retention policy

### ⚙️ System Integration & UX
- **Win11 Fluent UI** — Light/dark themes, customizable accent colors, persisted main window size, and virtualized grid (`@tanstack/react-virtual`)
- **Global Shortcuts & Toast Feedback** — Customizable hotkeys (Next / Previous / Pause / Favorite / Open Main) targeting the active monitor under the cursor, with independent transparent toast notifications
- **Bilingual UI & Tray** — Full English & Simplified Chinese support across main window, toasts, and system tray menu
- **Backup, Auto-Start & In-App Updates** — One-click ZIP backup/restore (SQLite snapshot + media), launch minimized to tray on startup, single-instance guard, and built-in GitHub Releases updater

---

## 📸 Screenshots

| Main View | Manage View |
|:---:|:---:|
| ![Main](screenshots/main.png) | ![Manage](screenshots/manage.png) |

| Favorites | Settings |
|:---:|:---:|
| ![Favorites](screenshots/favorites.png) | ![Settings](screenshots/settings.png) |

---

## 🛠️ Tech Stack

| Layer | Technology |
|-------|-----------|
| **Desktop Framework** | Tauri 2.0 (NSIS installer, updater, autostart, global-shortcut, single-instance) |
| **Native Rendering (Windows)** | Direct3D 11 + DirectComposition + Media Foundation (DXVA NV12 / RGB32) + WASAPI + `turbojpeg` (`windows 0.61` / `windows-sys 0.59`) |
| **Backend Architecture** | Rust (Edition 2021) + Tokio + Action → Transaction → Serial Reconcile Engine |
| **Database** | SQLite + SeaORM (with migrations) |
| **Frontend** | React 19 + TypeScript 5.8 + Vite 8 |
| **UI & Styling** | Tailwind CSS 4 + Radix UI + Lucide Icons + Sonner |
| **State & Performance** | Zustand 5 (pub/sub invalidation) + `@tanstack/react-virtual` + `@dnd-kit` |
| **Tooling** | pnpm + `oxlint` + `oxfmt` + `i18next` |

---

## 🤖 Open-Source Agent Skills

We extracted the hardest-won Windows Rust desktop embedding, GPU rendering, and Media Foundation patterns from this project into 3 standalone **Agent Skills** (`skills/<name>/SKILL.md`), ready for **Claude Code**, **Cursor**, **Codex**, **OpenCode**, and **omp**:

| Skill | What It Covers |
|-------|----------------|
| [`win-desktop-embedder`](skills/win-desktop-embedder/SKILL.md) | Win10 Classic & Win11 24H2+ Raised Desktop `WorkerW` embedding, `WM_NCCALCSIZE` subclassing, negative multi-monitor coordinates, safe unembed, and 7 falsified approaches |
| [`win-d3d11-dcomp-renderer`](skills/win-d3d11-dcomp-renderer/SKILL.md) | Single-device D3D11 + DirectComposition multi-monitor renderer, `WS_EX_NOREDIRECTIONBITMAP`, premultiplied 2-pass crossfade, `ResizeBuffers`, and `DeviceLost` recovery |
| [`win-mf-video-pipeline`](skills/win-mf-video-pipeline/SKILL.md) | Zero-FFmpeg Media Foundation DXVA NV12 playback (Keyed Mutex staging texture + WASAPI) & CPU RGB32 thumbnail extraction, `YuvCoeffs` BT.601/709 fallback, and HRESULT cheat sheet |

See [`skills/README.md`](skills/README.md) for installation commands and ready-to-copy prompts, or [`AGENTS.md`](AGENTS.md) if you are contributing directly to this repository.

---

## 📚 Technical Documentation

- [Architecture Restructure & Reconcile Plan](docs/ARCHITECTURE_RESTRUCTURE_PLAN.md)
- [Native Wallpaper Renderer Tech Doc](docs/NATIVE_RENDERER_TECH_DOC.md)
- [Desktop Embedder Tech Doc](docs/DESKTOP_EMBEDDER_TECH_DOC.md)
- [Video Thumbnail Extraction Tech Doc](docs/VIDEO_THUMBNAIL_TECH_DOC.md)

---

## 🚀 Getting Started

### Prerequisites

- [Node.js](https://nodejs.org/) >= 22
- [pnpm](https://pnpm.io/) (v10+)
- [Rust](https://www.rust-lang.org/tools/install) (stable)
- Windows 10 / 11 (for native build; CMake + NASM recommended for `turbojpeg` SIMD)

### Install & Run

```bash
# Clone the repository
git clone https://github.com/mi-saka10032/mini-wallpaper.git
cd mini-wallpaper

# Install frontend dependencies
pnpm install

# Run in development mode
pnpm tauri dev

# Build for production
pnpm tauri build
```

### Checks & Tests

```bash
pnpm lint
pnpm format:check
pnpm build
cargo test --manifest-path src-tauri/Cargo.toml --lib
```

---

## 📦 Download

Visit the [Releases](https://github.com/mi-saka10032/mini-wallpaper/releases) page to download the latest Windows installer.

---

## 📄 License

This project is licensed under the [MIT License](LICENSE).

---

<div align="center">

Made with ❤️ by [misaka10032](https://github.com/mi-saka10032)

</div>
