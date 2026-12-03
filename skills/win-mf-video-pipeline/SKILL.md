---
name: win-mf-video-pipeline
description: Implement zero-FFmpeg Windows Media Foundation video playback (GPU DXVA NV12 + Keyed Mutex + WASAPI audio) and single-frame video thumbnail extraction (CPU RGB32 + WebP). Use when building native Windows video decoding with IMFSourceReader, IMFDXGIDeviceManager, BT.601/709 YUV color conversion, or troubleshooting MF HRESULTs (MF_E_INVALIDMEDIATYPE, E_INVALIDARG, E_POINTER, OUTPUTHAZARD, ERROR_BAD_NETPATH). Do NOT use when cross-platform decoding, FFmpeg, or WebM/MKV native decoding is required.
---

# Windows Media Foundation Video Pipeline

Two deliberately separate zero-FFmpeg pipelines using Windows Media Foundation (`windows 0.61`), verified on **Windows 10** and **Windows 11 24H2 / 25H2**.

---

## 1. Path Selection: Playback vs Thumbnail Extraction

Never force single-frame thumbnail extraction through the heavy DXVA/D3D11 playback pipeline, and never force continuous desktop playback through CPU RGB32 conversion.

| Dimension | Realtime Desktop Playback | Single-Frame Thumbnail Extraction |
|---|---|---|
| **Format** | Hardware DXVA → **NV12** (GPU Y/UV planes) | Software converter → **RGB32** (BGRA CPU buffer) |
| **SourceReader Attribute** | `IMFDXGIDeviceManager` + `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS` | **`MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING = 1` ONLY** |
| **Color Conversion** | GPU `ps_nv12` shader via `YuvCoeffs` cbuffer | MF internal software converter |
| **Thread / COM Model** | Dedicated persistent video worker + independent audio worker (MTA) | Short-lived worker / `spawn_blocking` thread (MTA) |
| **Audio** | Independent `IMFSourceReader` → PCM → WASAPI shared mode | Disabled (`MF_SOURCE_READER_ALL_STREAMS = false`, select first video stream only) |
| **Supported Containers** | Native MF containers (`mp4`, `m4v`, `mov`, `avi`, `wmv`, `asf`, `3gp*`); fall back to WebView for `webm`/`mkv` | Same MF containers; skip unsupported formats gracefully |

---

## 2. COM & Media Foundation Thread Discipline

1. **STA vs MTA**:
   - Renderer thread (owns HWNDs/message pump): `COINIT_APARTMENTTHREADED` (STA).
   - Video thumbnail & audio worker threads (no message pump): `COINIT_MULTITHREADED` (MTA).
2. **RAII reverse drop order (Critical)**: Declare `_com = ComScope::init()` **before** `_mf = MfScope::acquire()` in the same scope so Rust drops `_mf` (`MFShutdown`) **before** `_com` (`CoUninitialize`).
3. **`CoInitializeEx` return values**:
   - `S_OK` or `S_FALSE` (incremented refcount on same apartment model) → `owns = true`, must call `CoUninitialize()` on drop.
   - `RPC_E_CHANGED_MODE` or any negative HRESULT → `owns = false`, do **not** call `CoUninitialize()`.
4. **`MFStartup` is process-wide refcounted**: Separate worker threads can safely acquire/shutdown their own `MfScope` alongside a long-lived renderer thread.

---

## 3. Critical Invariants & HRESULT Troubleshooting

| Error / Symptom | Root Cause | Fix |
|---|---|---|
| `0xC00D36B4` (`MF_E_INVALIDMEDIATYPE`) on `SetCurrentMediaType(MFVideoFormat_RGB32)` | `IMFSourceReader` outputs decoder-native format (NV12/YUY2) by default and will not insert a color converter | Set `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING = 1` on `IMFAttributes` |
| `0x80070057` (`E_INVALIDARG`) on `MFCreateSourceReaderFromURL` | Combined `ENABLE_ADVANCED_VIDEO_PROCESSING` without a D3D device manager (activates XVP) | Use **only** `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING` for CPU RGB32 extraction; never mix with `ADVANCED` |
| `0x80070057` (`VIDEOPROCESSORBLT_OUTPUTHAZARD`) during DXVA playback | `VideoProcessorBlt` wrote directly into a keyed-mutex shared texture from a driver-switched GPU context | Blt into a **worker-private staging NV12 texture** (no mutex), then `CopyResource` into the keyed-mutex shared texture. See `references/dxva-keyed-mutex.md` |
| `0x80004003` (`E_POINTER`) on `ReadSample` after seek | Missing `Flush` before `SetCurrentPosition`, OR passing `None` (`NULL`) for `pdwStreamFlags` / `pllTimestamp` (some MFT decoders write them unconditionally) | Always call `reader.Flush(stream)?` before `SetCurrentPosition`, and pass valid `&mut flags` and `&mut timestamp` pointers to `ReadSample` |
| `ERROR_BAD_NETPATH` opening watched/canonicalized files | Rust `Path::canonicalize()` on Windows adds `\\?\` extended-length prefix; `MFCreateSourceReaderFromURL` misparses it as a UNC network path | Strip `\\?\` (and map `\\?\UNC\` → `\\`) right before feeding the path to MF; keep canonical paths in DB/asset scope |
| Upside-down or skewed RGB32 thumbnails | Negative `MF_MT_DEFAULT_STRIDE` (bottom-up DIB) or padded row stride; RGB32 memory layout is **BGRA** | Read `MF_MT_DEFAULT_STRIDE as i64`: `bottom_up = raw < 0`, `stride = raw.unsigned_abs()`; flip row index when `bottom_up` and swizzle `[px[2], px[1], px[0]]` |
| Green flash before first video frame | Sampling zero-initialized NV12 texture (`Y=0, U=0, V=0` converts to dark green) | Gate rendering on `state.ready && frame_ready`; clear RTV to transparent `[0,0,0,0]` until first `CopyResource` completes |
| One monitor plays, second mirror/extend monitor is black | Calling `AcquireSync(1, 0)` per monitor on the same shared `VideoPlayback` `Arc` | Deduplicate `begin_frame()` per frame by `Arc::as_ptr(&playback)` so `AcquireSync(1)` → `CopyResource` → `ReleaseSync(0)` executes **once** per video per frame |
| Washed-out / shifted colors on 1080p/2K/4K videos | Hardcoded BT.601 shader; real-world MP4 files often omit `MF_MT_YUV_MATRIX` (`0x7FFFFFFF`) | Use metadata-first + `height >= 720` → BT.709 fallback (`YuvCoeffs`). See `references/yuv-coeffs.md` |

---

## 4. Thumbnail Extraction Sequence (`extract_one`)

1. Clean `\\?\` prefix (`display_path`) → UTF-16 null-terminated path.
2. `MFCreateAttributes` → `SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)`.
3. `MFCreateSourceReaderFromURL(wide, &attrs)`.
4. `SetStreamSelection(ALL_STREAMS, false)` → `SetStreamSelection(FIRST_VIDEO_STREAM, true)`.
5. `SetCurrentMediaType(FIRST_VIDEO_STREAM, None, &rgb32_media_type)` (3-argument signature on `IMFSourceReader`).
6. `Flush(FIRST_VIDEO_STREAM)` → `SetCurrentPosition(&GUID::default(), &seek_1s)` (`PROPVARIANT` `VT_I8 = 10_000_000` in 100ns units to skip black intros) → `PropVariantClear(&mut seek)`.
7. `ReadSample` with valid `flags`/`timestamp` pointers → `ConvertToContiguousBuffer` → `Lock` → unpack BGRA respecting `MF_MT_DEFAULT_STRIDE` → **always `Unlock()` before returning** → resize (`thumbnail(480, 480)`) → encode WebP (`WebPEncoder::new_lossless` in `image 0.25`).

---

## 5. Reference Templates

- `references/dxva-keyed-mutex.md` — Keyed mutex handoff (`AcquireSync(0/1)`), staging texture pattern, `Arc::as_ptr` multi-monitor dedup, and WASAPI low-frequency drift sync
- `references/yuv-coeffs.md` — `YuvCoeffs` derivation (`BT.601`/`BT.709` × `limited`/`full`) and metadata-first + resolution fallback rules
