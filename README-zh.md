<div align="center">

<img src="src-tauri/icons/icon.png" width="128" height="128" alt="Mini Wallpaper Logo" />

# Mini Wallpaper

🖼️ 轻量级、原生 GPU 渲染的 Windows 桌面壁纸管理工具

[![License](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Tauri](https://img.shields.io/badge/Tauri-2.0-FFC131?logo=tauri&logoColor=white)](https://v2.tauri.app/)
[![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=white)](https://react.dev/)
[![TypeScript](https://img.shields.io/badge/TypeScript-5.8-3178C6?logo=typescript&logoColor=white)](https://www.typescriptlang.org/)
[![Rust](https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Direct3D 11](https://img.shields.io/badge/Direct3D_11-DirectComposition-0078D4?logo=windows&logoColor=white)](docs/NATIVE_RENDERER_TECH_DOC.md)
[![SQLite](https://img.shields.io/badge/SQLite-SeaORM-003B57?logo=sqlite&logoColor=white)](https://www.sea-ql.org/SeaORM/)

**简体中文 | [English](README.md)**

</div>

---

## ✨ 功能特性

### 🚀 原生渲染引擎（兼容 Windows 10 & Windows 11 24H2+）
- **Direct3D 11 + DirectComposition** — 单一共享 GPU 设备将图片（`jpg`/`png`/`bmp`/`webp`）、动态 GIF 与硬件解码视频直接渲染到桌面图标层之下，替代高占用的多 WebView2 窗口
- **零 FFmpeg 原生视频与音频** — 基于 Windows Media Foundation DXVA 硬件解码（NV12）、GPU 侧 BT.601/BT.709 色彩转换、WASAPI 独立伴音与全局音量控制，支持预乘 Alpha **无缝淡入淡出（Crossfade）**
- **WebView 自动能力回退** — 对 Media Foundation 之外的容器格式（如 `webm`、`mkv`）自动回退 WebView2 渲染，跨引擎切换全程不露系统桌面
- **全版本桌面嵌入兼容** — 运行时探测 `Progman`/`WorkerW` 层级，自适应 Win10 Classic Desktop 与 Win11 24H2+ Raised Desktop，完整支持多屏负坐标布局

### 🖥️ 多显示器与桌面工作流
- **三种显示模式** — 每屏**独立**显示、多屏**镜像（Mirror）**、以及**跨屏拼接（Extend）**（整组共享同一帧时钟，跨屏接缝严格同步）
- **可视化显示器设置** — 直观的显示器布局预览，支持 `cover` / `contain` / `fill` / `center` 适配模式
- **热插拔与高 DPI 自适应** — 实时监听 `WM_DISPLAYCHANGE` / `WM_DPICHANGED`，自动重算显示器几何与视口
- **桌面场景快照（Scene Snapshots）** — 保存并一键恢复整套多屏壁纸与显示模式配置，支持直接从系统托盘切换
- **全屏应用自动暂停** — 检测到全屏游戏或应用时自动暂停视频播放与渲染，零资源抢占

### 🗂️ 壁纸库、目录监听与智能组织
- **本地导入与目录监听（Watched Folders）** — 支持文件选择器与原生拖拽导入；支持绑定外部本地目录（零文件复制、可配定时扫描周期、随时手动同步，并由 Media Foundation 原生抽取视频封面缩略图）
- **多维收藏夹体系** — 手动收藏夹、内置「我喜欢」、**标签系统与标签收藏夹**、以及**规则驱动智能收藏夹**（按类型、分辨率、方向、标签、播放次数等动态匹配）
- **轮播与图库体验** — 支持顺序轮播与**一轮不重复的环形随机播放**、带胶片条与行内重命名的灯箱预览、拖拽排序、侧栏分组拖拽、以及支持保留策略的**应用回收站**（软删除与恢复）

### ⚙️ 系统集成与细节打磨
- **Win11 Fluent 风格界面** — 明暗主题与自定义主题色、主窗口尺寸记忆、虚拟滚动网格（`@tanstack/react-virtual`）
- **全局快捷键与独立 Toast 反馈** — 可自定义快捷键（下一张 / 上一张 / 暂停恢复 / 收藏当前 / 打开主窗口），自动作用于鼠标所在活跃显示器，并弹出独立透明 Toast 反馈窗
- **全链路中英双语** — 主窗口、Toast 浮窗与系统托盘菜单均支持中英文即时切换
- **备份恢复、自启与在线更新** — 一键 ZIP 备份导入导出（SQLite 快照 + 媒体文件）、开机自启最小化到托盘、单实例保护与内置 GitHub Releases 自动更新

---

## 📸 应用截图

| 主界面 | 壁纸管理 |
|:---:|:---:|
| ![主界面](screenshots/main.png) | ![壁纸管理](screenshots/manage.png) |

| 收藏夹 | 设置 |
|:---:|:---:|
| ![收藏夹](screenshots/favorites.png) | ![设置](screenshots/settings.png) |

---

## 🛠️ 技术栈

| 层级 | 技术 |
|------|------|
| **桌面框架** | Tauri 2.0（NSIS 安装包、updater、autostart、global-shortcut、single-instance） |
| **原生渲染（Windows）** | Direct3D 11 + DirectComposition + Media Foundation（DXVA NV12 / RGB32）+ WASAPI + `turbojpeg`（`windows 0.61` / `windows-sys 0.59`） |
| **后端架构** | Rust（Edition 2021）+ Tokio + Action → 单事务 → 串行 Reconcile 引擎 |
| **数据库** | SQLite + SeaORM（含自动迁移） |
| **前端** | React 19 + TypeScript 5.8 + Vite 8 |
| **界面与样式** | Tailwind CSS 4 + Radix UI + Lucide Icons + Sonner |
| **状态与性能** | Zustand 5（发布订阅失效机制）+ `@tanstack/react-virtual` + `@dnd-kit` |
| **工程化工具** | pnpm + `oxlint` + `oxfmt` + `i18next` |

---

## 🤖 开源 Agent Skills

我们将本项目在 Rust + Windows 桌面嵌入、原生 GPU 渲染与 Media Foundation 音视频中沉淀的实机工程经验，整理为 3 份可独立复用的 **Agent Skills**（`skills/<name>/SKILL.md`），支持 **Claude Code**、**Cursor**、**Codex**、**OpenCode** 与 **omp** 直接加载：

| Skill | 适用场景与核心内容 |
|-------|------------------|
| [`win-desktop-embedder`](skills/win-desktop-embedder/SKILL.md) | Win10 Classic & Win11 24H2+ Raised Desktop 运行时探测与 `WorkerW` 嵌入、`WM_NCCALCSIZE` 子类化、多屏负坐标换算、安全反嵌入及 7 种已证伪方案清单 |
| [`win-d3d11-dcomp-renderer`](skills/win-d3d11-dcomp-renderer/SKILL.md) | 单 D3D11 设备 + DirectComposition 多屏渲染、`WS_EX_NOREDIRECTIONBITMAP`、预乘两 pass crossfade、`ResizeBuffers` 与整组 `DeviceLost` 恢复 |
| [`win-mf-video-pipeline`](skills/win-mf-video-pipeline/SKILL.md) | 零 FFmpeg 的 Media Foundation DXVA NV12 视频播放（Keyed Mutex staging 纹理 + WASAPI）与 CPU RGB32 单帧抽图、`YuvCoeffs` BT.601/709 兜底与 HRESULT 排错表 |

安装方式与可直接复制的调用示例见 [`skills/README.md`](skills/README.md)；如需参与本仓库二次开发，请参阅根目录 [`AGENTS.md`](AGENTS.md)。

---

## 📚 技术文档

- [架构重整：Action 驱动的批量 Diff 收敛](docs/ARCHITECTURE_RESTRUCTURE_PLAN.md)
- [Native Wallpaper Renderer 技术文档](docs/NATIVE_RENDERER_TECH_DOC.md)
- [Desktop Embedder 技术文档](docs/DESKTOP_EMBEDDER_TECH_DOC.md)
- [视频缩略图抽取技术文档](docs/VIDEO_THUMBNAIL_TECH_DOC.md)

---

## 🚀 快速开始

### 环境要求

- [Node.js](https://nodejs.org/) >= 22
- [pnpm](https://pnpm.io/)（v10+）
- [Rust](https://www.rust-lang.org/tools/install)（stable）
- Windows 10 / 11（原生构建；建议安装 CMake + NASM 以启用 `turbojpeg` SIMD 加速）

### 安装与运行

```bash
# 克隆仓库
git clone https://github.com/mi-saka10032/mini-wallpaper.git
cd mini-wallpaper

# 安装前端依赖
pnpm install

# 开发模式运行
pnpm tauri dev

# 构建生产版本
pnpm tauri build
```

### 检查与测试

```bash
pnpm lint
pnpm format:check
pnpm build
cargo test --manifest-path src-tauri/Cargo.toml --lib
```

---

## 📦 下载

前往 [Releases](https://github.com/mi-saka10032/mini-wallpaper/releases) 页面下载最新版本的 Windows 安装包。

---

## 📄 开源协议

本项目基于 [MIT License](LICENSE) 开源。

---

<div align="center">

Made with ❤️ by [misaka10032](https://github.com/mi-saka10032)

</div>
