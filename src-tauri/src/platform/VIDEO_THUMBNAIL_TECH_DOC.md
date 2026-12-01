# 视频缩略图抽取技术文档

> **模块路径**: `src-tauri/src/platform/video_thumbnail.rs`（平台实现）+ `src-tauri/src/application/video_thumbnail.rs`（编排）
> **关联代码**: `services/watched_folder_service.rs`（`VideoThumbSource` / `SyncReport.new_videos`）、`services/wallpaper_service.rs`（`set_thumb_path`）、`events.rs`（`VideoThumbnailReadyPayload`）、`api/event.ts` + `pages/main/App.tsx`（前端监听）
> **适用系统**: Windows（Media Foundation）；macOS / Linux 为空实现（`thumb_path` 保持 None，前端显示默认视频封面）
> **最后更新**: 2026-12-01
> **关联文档**: `windows/NATIVE_RENDERER_TECH_DOC.md`（桌面视频渲染用 NV12 + D3D11，本模块刻意走不同路径，理由见 §3.2）

---

## 一、模块概述

把视频壁纸的封面抽取从**前端 canvas** 移到**后端 Media Foundation**，产出 `thumbnails/{wallpaper_id}.webp`，写回 `wallpapers.thumb_path`。

### 1.1 为什么要做

改造前 `src/lib/videoThumbnail.ts` 的做法：

```
前端 <video> + convertFileSrc → seek 1s → canvas.drawImage → toBlob(WebP)
    → IPC 回传 Uint8Array → save_video_thumbnail 落盘
```

问题：

| 问题 | 说明 |
|---|---|
| 解码链路割裂 | 桌面壁纸由 MF/DXVA 解码，封面由 WebView2 内置解码器解码，两套管线可能色彩不一致 |
| 批量开销 | 10 个并发 `<video>` 同时解码 + IPC 回传字节，webview 主线程压力明显 |
| 失败不可控 | 15s 超时 + WebP→JPEG 回退，失败靠下次 refresh 补漏重试，体感不确定 |
| 前端承担了平台职责 | 抽帧本质是平台能力，不该由 UI 层实现 |

### 1.2 最终形态

```
入库点（导入 / 首次监听 / 进夹刷新 / 后台扫描）
  → application::video_thumbnail（路径清洗 + 前后台分流）
  → platform::video_thumbnail::extract_batch（一次性线程，自持 COM/MF）
      MFSourceReader(ENABLE_VIDEO_PROCESSING=1) → RGB32 单帧
      → BGR→RGB + stride/bottom-up 处理
      → image::WebPEncoder(new_lossless) → 480px WebP
  → 写 thumbnails/{id}.webp → set_thumb_path → emit（仅后台链路）
```

---

## 二、线程模型

### 2.1 COM 是线程级的，MF 引用计数是进程级的

这是本模块最重要的一条认知，直接决定实现方式：

- `CoInitializeEx` 的作用域是**调用它的线程**。每个用 COM API 的线程都要自己初始化、自己 `CoUninitialize`。项目里 renderer 线程用 STA（跑消息泵）、audio worker 用 MTA，各自独立。
- `MFStartup` / `MFShutdown` 是**进程级引用计数**，多次调用累加，减到 0 才真正关闭平台。

所以：抽帧线程自己 `CoInitializeEx(MTA)` + `MFStartup()`，用完 `MFShutdown()` + `CoUninitialize()`，与 renderer 线程持有的那份**互不干扰、不需要任何全局 OnceLock**。

### 2.2 为什么用 MTA

抽帧线程不跑 Win32 消息泵。STA 下跨单元 COM 调用需要消息队列 + `DispatchMessage`，不跑泵会永久挂起；MTA 允许同单元内任意线程直接调用，无需消息泵。项目 `decode/audio/worker.rs` 用 MTA + `IMFSourceReader` 已长期验证，同款组合。

### 2.3 RAII 与 drop 顺序

```rust
let _com = ComScope::init();   // 先声明
let _mf  = MfScope::acquire(); // 后声明
// ... 抽帧 ...
// 函数退出 → 逆序 drop：mf(MFShutdown) → com(CoUninitialize)
```

Rust 栈变量按声明逆序 drop，天然保证「先关 MF、再关 COM」，不需要显式 drop。两个 guard 都处理了 `RPC_E_CHANGED_MODE` / 初始化失败的情况，避免误释放别人的 COM 状态。

### 2.4 单向、用完即关

线程 `spawn` → 串行处理整批 → 结束。无常驻 worker、无反向控制通道、不与 renderer 的 `VideoWorkerHost` 共享任何状态。

---

## 三、关键设计决策（含被否决方案）

### 3.1 为什么不用 D3D11 / DXVA

`VideoSession`（`desktop_renderer/decode/video/worker.rs`）是**持续播放**设施：D3D device + DXVA manager + 共享纹理 + keyed mutex + generation 同步。抽帧只需 1 帧，软件解码一帧的成本远小于这套设施的初始化代价。因此本模块只有一个 `MFSourceReader`，不碰 D3D。

### 3.2 为什么请求 RGB32 而不是 NV12（桌面渲染走 NV12 的原因）

桌面渲染把 NV12 双平面 SRV 直接喂给 pixel shader，YUV→RGB 在 shader 内用 `YuvCoeffs` 完成，**全程 GPU、不落地 CPU RGB**。

但抽帧的终点是 `image::WebPEncoder`，它是 CPU 软件编码器，输入必须是 RGB/RGBA 字节。两条路：

| 方案 | 评价 |
|---|---|
| MF 内部 YUV→RGB32（采用） | 开 `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING=1`，MF 插入软件转换 MFT。MSDN 原文明确这个属性「*intended for applications that process a small number of frames — for example, to create a video thumbnail*」，正是本场景 |
| 自己读 NV12 + CPU 转换 | 需要手写 NV12→RGB（约 30 行）+ stride/bottom-up 处理；实测并未比 MF 转换更稳（见 §5 的 NV12 尝试） |

**注意**：`ENABLE_VIDEO_PROCESSING` 要求 `MF_SOURCE_READER_D3D_MANAGER` 与 `MF_READWRITE_DISABLE_CONVERTERS` 为 FALSE（默认值即满足），且**不能与 `ENABLE_ADVANCED_VIDEO_PROCESSING` 同设**（见 §5.3）。

### 3.3 为什么不用 WIC / 为什么保持 WebP

- WIC 的 JPEG/PNG 编码是 **CPU 软件路径，不是 GPU 硬件编码**，且不提供 WebP encoder。引入 WIC 无收益。
- `image = 0.25.10` 已带 `codecs::webp::WebPEncoder`（**只支持无损**）。对 480px 缩略图完全够用，文件略大但编码极快。
- 保持 `.webp` 扩展名，不动前端引用与迁移约定。

### 3.4 前后台分流

| 入口 | 函数 | 行为 |
|---|---|---|
| 本地导入、监听首次收录、进夹/手动 refresh | `await_video_thumbnails` | `spawn_blocking` + `.await`，返回时封面已落盘，**不发刷新 toast** |
| 后台定时扫描 | `schedule_video_thumbnails` | `thread::spawn` fire-and-forget，完成后 emit `video-thumbnail-ready`，前端 `toast.success` 提示用户手动刷新 |

分流原因：Windows 实机验证抽帧耗时极短，前台等待反而让封面立即可见；后台任务周期性运行，不应阻塞调度器。

`extract_batch()` 是纯同步逻辑（自持 COM/MF guard），两个入口共用，零重复代码。

### 3.5 其它已定决策

- **失败不重试、不补漏**：抽帧失败保持 `thumb_path = None`，显示默认视频封面。
- **不保留前端 canvas 兜底**：`videoThumbnail.ts` 已删除。
- **无进度事件、无超时**：单帧解码失败会返回错误码而非挂死，且调用在独立线程。
- **事件只提示不强制刷新**：按用户决定，`VIDEO_THUMBNAIL_READY` 只触发 `toast.success`。

---

## 四、链路细节

### 4.1 路径清洗（监听目录）

监听目录入库的 `file_path` 来自 `canonicalize()`，Windows 上带 `\\?\` 扩展长度前缀。DB 内**保留**该形式（asset scope 校验依赖），但 `MFCreateSourceReaderFromURL` 不认这个前缀，会当 UNC 网络路径解析报 `ERROR_BAD_NETPATH`。

只在喂给 MF 前用 `platform::display_path()` 清洗（`\\?\UNC\` → `\\`、`\\?\` → 去掉）。本地导入走 `copy_to_app_dir` 生成的普通路径，不需要清洗。

### 4.2 帧读取

```
SetStreamSelection(ALL, false) → FIRST_VIDEO_STREAM, true
SetCurrentMediaType(stream, None, RGB32)
Flush(stream)                          ← 见 §5.4
SetCurrentPosition(GUID::default(), VT_I8 1s)
PropVariantClear
ReadSample(stream, 0, None, &flags, &timestamp, &sample)
```

- `MF_MT_DEFAULT_STRIDE` 必须用 `GetUINT64` 读：行可能有 padding，**负 stride 表示 bottom-up**（与历史 renderer 同款处理）。
- `ReadSample` 的 `flags` / `timestamp` 必须传有效指针，见 §5.4。
- `IMFMediaBuffer::Lock` 之后所有路径都先 `Unlock`，避免 buffer 永久锁死。
- RGB32 内存布局是 BGRA，逐像素做 BGR→RGB 并丢 alpha。

### 4.3 颜色矩阵

走 RGB32 时 YUV→RGB 由 MF 软件转换器按 `MF_MT_YUV_MATRIX` 元数据决定，**不经过项目的 `YuvCoeffs`**。而 renderer 的 NV12 shader 在元数据缺失时按 `height >= 720` 猜 BT.709。因此元数据缺失的高清视频，封面与桌面壁纸可能存在轻微色差——这是两条链路各自决策的必然结果，属已知限制，不干预。

---

## 五、踩坑修复记录

按时间顺序，包含 4 个编译错误批次、4 个运行期错误，以及 1 次整体回退。

### 5.1 第一批：Windows API 签名（编译期）

本机 macOS 无法编译 `#[cfg(windows)]` 代码；交叉编译 `cargo check --target x86_64-pc-windows-msvc` 被 `libsqlite3-sys` / `ring` / `bzip2-sys` 等原生依赖的 build script 挡住（需要 MSVC 工具链）。因此所有 Windows 代码只能靠查 `windows-0.61.3` 源码核对签名 + Windows 实机编译验证。

| 错误 | 根因 | 修复 |
|---|---|---|
| `GetUINT64` 参数数量不符 | 签名是 `GetUINT64(&key) -> Result<u64>`，不是 out 参数 | 直接取返回值 |
| `encode_wide()` 找不到 | 需要 `std::os::windows::ffi::OsStrExt` trait | 补 import |
| `SetNativeMediaType` 不存在 | 该方法在 `IMFSourceReaderEx` 上；`IMFSourceReader` 用 `SetCurrentMediaType`，且是**三参数** `(stream, None, &type)` | 改方法并补中间参数 |
| `WebPEncoder::new` 不存在 | image 0.25 只有 `new_lossless`，仅支持无损 WebP | 改用 `new_lossless` |
| `thumbnail.color()` 类型不符 | 返回 `ColorType`，`encode` 要 `ExtendedColorType` | `.into()` |
| 顶层 `Path`/`PathBuf` 未使用 | 非 Windows stub 才需要，Windows impl 内部有自己的 import | 加 `#[cfg(not(windows))]` |

**同一批里的二次事故**：第一次替换误把 `windows_impl` **内部**的 `use std::path::{Path, PathBuf}` 也加上了 `#[cfg(not(windows))]`，会导致 Windows 下类型未定义。已修正。

### 5.2 第二批：抽走共享判定后的残留（编译期）

把色彩判定抽成 `YuvCoeffs::from_media_type()` 后：

- `worker.rs` 的日志仍引用已删除的 `bt709` / `limited` 局部变量 → 编译失败。修复时一度用 `yuv.r_v > 0.714` 反推 bt709，**这是错的**（BT.601 的 r_v 约 1.40~1.60，BT.709 约 1.57~1.79，都大于 0.714）。最终抽出 `YuvCoeffs::is_bt709(matrix, height)` 作为单一真相来源，系数计算与日志都调它。
- `YuvCoeffs` 位于私有 `decode` 模块 → 从 `desktop_renderer/mod.rs` `pub(crate) use decode::YuvCoeffs` 重新导出。

> 这批错误发生在 NV12 尝试期间，该方案后来整体 revert（见 §5.6），但 `is_bt709` 抽取与 re-export 保留在 renderer 侧。

### 5.3 运行期：三个 MF 错误码（连锁反应）

| # | 错误码 | 现象 | 根因 | 修复 |
|---|---|---|---|---|
| 1 | `0xC00D36B4` `MF_E_INVALIDMEDIATYPE` | `SetCurrentMediaType(RGB32)` 被拒 | SourceReader 默认只输出解码器原生格式（多为 NV12/YUY2），**不会自动转 RGB32**。MSDN 要求设 `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING` 才插入转换 MFT | 加 basic 属性 |
| 2 | `0x80070057` `E_INVALIDARG` | `MFCreateSourceReaderFromURL` 创建失败 | 同时设了 `ENABLE_ADVANCED_VIDEO_PROCESSING`。它会拉起 XVP / video processor，缺少 D3D device manager 时直接报参数错误 | **只保留 basic 属性**，去掉 advanced |
| 3 | `0x80004003` `E_POINTER` | `ReadSample` 失败 | 见 §5.4 | Flush + 有效 out 参数 |

### 5.4 关键根因：与 VideoSession 的两处差异

`E_POINTER` 一度被误判为「RGB32 转换链状态错乱」，实际是**与格式无关的读帧流程差异**。逐参数对比已长期验证的 `VideoSession::read_sample` / `seek_zero`：

```rust
// VideoSession（验证过）
reader.Flush(stream)?;                                    // ① 先丢在途 sample
reader.SetCurrentPosition(&GUID::default(), &position)?;
reader.ReadSample(stream, 0, None,
    Some(&mut flags), Some(&mut timestamp), Some(&mut sample))?;  // ② 有效指针

// 改造前（报错）
reader.SetCurrentPosition(&GUID::default(), &seek)?;     // 缺 Flush
reader.ReadSample(stream, 0, None,
    None, None, Some(&mut sample))?;                      // flags/timestamp 传 NULL
```

- `pdwStreamFlags` / `pllTimestamp` 在 MSDN 上是可选参数，但**部分解码器实现会无条件写这些 out 参数**，传 NULL 即返回 `E_POINTER`。
- 不 `Flush` 直接 seek，解码器内部状态错乱。

两处都对齐 VideoSession 后，本地导入抽帧成功。**教训：连续的错误码如果跨多种配置都出现，先做参数级逐行对比，不要急着换架构。**

### 5.5 运行期：监听目录路径

`ERROR_BAD_NETPATH`（找不到网络路径）只发生在新增目录监听，本地导入正常。根因是 `\\?\` 前缀（详见 §4.1）。修复：只在抽帧边界 `display_path()` 清洗，DB 不动。

### 5.6 一次整体回退：NV12 方案

连续 3 个 MF 错误后，误判为「MF 的 RGB32 转换链在这台机器上根本走不通」，改成**原生 NV12 + CPU `YuvCoeffs` 转 RGB**（复用 renderer 的色彩系数）并重写整个模块。

结果 `E_POINTER` 依旧 —— 证明根因**不在色彩转换**（RGB32 和 NV12 两条完全不同的转换路径报同一个错），而在 §5.4 的读帧流程。按用户决定整体 revert 到 `E_POINTER` 版本，从那里对齐 VideoSession 修复。

**这次回退的价值**：把嫌疑范围从「转换链」收敛到「seek / ReadSample」，直接定位真因。同时留下一个正确产物——`YuvCoeffs::is_bt709()` 的单一真相来源抽取保留在 renderer 侧。

### 5.7 其它判断偏差（设计阶段）

| 误判 | 纠正 |
|---|---|
| 「WIC 能硬件编码 JPEG」 | WIC 是 CPU 软件编解码，不提供 WebP encoder，且无 GPU 加速 |
| 「字节导入链路已弃用，可删」 | 实际 `MainContent.handleDropImport` 仍在用；但用户指出 release 下 Tauri 原生拖拽可用、应提供路径而非字节流，代码证据（`__TAURI_INTERNALS__` 时 HTML5 通道主动 return）确认它是死代码，最终删除 |
| 「问题 4 组内拖拽失效是嵌套 DndContext」 | 实际写库成功、UI 未重绘，根因是 `renderSection` 的 `useCallback` 依赖数组漏了 collections；单一 DndContext 改动被回退 |

---

## 六、验证与已知限制

### 6.1 验证方式

- macOS 侧：97 个 Rust 单测、`cargo check`（非 Windows）、`tsc`、`oxlint`、`vite build`、`git diff --check`
- Windows 代码：**只能**靠实机编译运行验证。交叉编译 target 已安装但被原生依赖 build script 阻断（需 MSVC 工具链）
- 实机验证结论：本地导入、新增目录监听、进夹/手动 refresh、后台扫描均成功；抽帧耗时极短，因此前台链路改为 await

### 6.2 已知限制

1. **色彩一致性**：元数据缺失的高清视频，封面（MF 软件转换按元数据决定矩阵）与桌面壁纸（shader 按 ≥720P 猜 709）可能有轻微色差。见 §4.3。
2. **WebP 无损**：image 0.25 不支持有损 WebP，480px 封面文件略大于前端 `toBlob(webp, 0.85)` 的产物。
3. **格式兼容性**：`ENABLE_VIDEO_PROCESSING` 依赖系统注册的软件转换 MFT；个别编码（部分 HEVC/AV1）若仍不支持 RGB32 输出，按既定决策保持默认封面、不重试、不降级。
4. **非 Windows 空实现**：`extract_batch` 返回空向量，不产生封面。
