//! 视频缩略图抽取的平台抽象。
//!
//! Windows 走 Media Foundation：RGB32 单帧 → WebP，由一次性子线程执行；
//! 其它平台无实现，导入链路跳过视频封面（thumb_path 保持 None，
//! 前端显示默认视频封面）。
//!
//! ## 线程模型
//!
//! 每个抽帧线程自持 COM（MTA，不跑消息泵）与 MF 引用计数，处理完一批即退出。
//! MFStartup 是进程级引用计数，与 renderer 线程持有的那份互不干扰；
//! 栈变量声明顺序 `com` → `mf` 保证 drop 逆序（先 MFShutdown 再 CoUninitialize）。

#[cfg(not(target_os = "windows"))]
use std::path::PathBuf;

/// 同步抽取一批（供调用方在 blocking 线程中 await）。非 Windows 返回空。
#[cfg(not(target_os = "windows"))]
pub fn extract_batch(_items: Vec<(i32, PathBuf)>, _thumbnails_dir: PathBuf) -> Vec<(i32, PathBuf)> {
    vec![]
}

/// 子线程串行抽取一批视频缩略图并落盘；回调回传成功项的 `(wallpaper_id, thumb_path)`。
#[cfg(not(target_os = "windows"))]
pub fn spawn_extract_batch(
    _items: Vec<(i32, PathBuf)>,
    _thumbnails_dir: PathBuf,
    _on_done: Box<dyn FnOnce(Vec<(i32, PathBuf)>) + Send>,
) {
}

#[cfg(target_os = "windows")]
pub use windows_impl::{extract_batch, spawn_extract_batch};

#[cfg(target_os = "windows")]
mod windows_impl {
    use std::mem::ManuallyDrop;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::thread;

    use anyhow::{bail, Context, Result};
    use image::codecs::webp::WebPEncoder;
    use image::{DynamicImage, RgbImage};
    use windows::core::GUID;
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::MediaFoundation::{
        IMFAttributes, IMFMediaBuffer, IMFMediaType, IMFSample, IMFSourceReader,
        MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Video,
        MFShutdown, MFStartup, MFVideoFormat_RGB32, MFSTARTUP_FULL, MF_MT_DEFAULT_STRIDE,
        MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_ALL_STREAMS,
        MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_VERSION,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        PropVariantClear, PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::VT_I8;

    use crate::utils::fs::ensure_dir;
    /// COM 初始化守卫：抽帧线程不跑消息泵，用 MTA（与 audio worker 一致）。
    struct ComScope {
        owns: bool,
    }

    impl ComScope {
        fn init() -> Self {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
                if hr == RPC_E_CHANGED_MODE || hr.0 < 0 {
                    Self { owns: false }
                } else {
                    Self { owns: true }
                }
            }
        }
    }

    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.owns {
                unsafe { CoUninitialize() };
            }
        }
    }

    /// MF 引用计数守卫：每线程 acquire 一次，Drop 时 shutdown 一次。
    struct MfScope;

    impl MfScope {
        fn acquire() -> Result<Self> {
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }
                .context("Media Foundation 初始化失败")?;
            Ok(Self)
        }
    }

    impl Drop for MfScope {
        fn drop(&mut self) {
            if let Err(e) = unsafe { MFShutdown() } {
                log::warn!("[VideoThumb] MFShutdown 失败: {:?}", e);
            }
        }
    }

    /// seek 到 1s（100ns 单位），避开开场黑屏。
    fn seek_one_second() -> PROPVARIANT {
        PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_I8,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 {
                        hVal: 10_000_000i64,
                    },
                }),
            },
        }
    }

    /// 从 SourceReader 读一帧 RGB32，返回 RGB24 字节 + 尺寸。
    fn read_rgb32_frame(reader: &IMFSourceReader) -> Result<(Vec<u8>, u32, u32)> {
        // 与已验证的 VideoSession 一致：flags / timestamp 传有效指针。
        // 部分解码器实现会无条件写这些 out 参数，传 NULL 会返回 E_POINTER。
        let mut flags = 0u32;
        let mut timestamp = 0i64;
        let mut sample: Option<IMFSample> = None;
        unsafe {
            reader.ReadSample(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                0,
                None,
                Some(&mut flags),
                Some(&mut timestamp),
                Some(&mut sample),
            )
        }
        .context("ReadSample 失败")?;
        let _ = (flags, timestamp);
        let sample = sample.context("读到空 sample")?;

        let buffer: IMFMediaBuffer = unsafe { sample.ConvertToContiguousBuffer() }
            .context("ConvertToContiguousBuffer 失败")?;
        let mut ptr = std::ptr::null_mut();
        let mut max_len = 0u32;
        let mut cur_len = 0u32;
        unsafe { buffer.Lock(&mut ptr, Some(&mut max_len), Some(&mut cur_len)) }
            .context("MediaBuffer Lock 失败")?;
        // Lock 之后所有路径都必须先 Unlock，避免 buffer 永久锁死。
        let result = (|| -> Result<(Vec<u8>, u32, u32)> {
            let media_type: IMFMediaType =
                unsafe { reader.GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32) }
                    .context("读取媒体类型失败")?;
            let frame_size =
                unsafe { media_type.GetUINT64(&MF_MT_FRAME_SIZE) }.context("读取帧尺寸失败")?;
            let width = (frame_size >> 32) as u32;
            let height = (frame_size & 0xffff_ffff) as u32;
            if width == 0 || height == 0 || cur_len < width * height * 3 {
                bail!(
                    "RGB32 buffer 尺寸非法: {}x{} len={}",
                    width,
                    height,
                    cur_len
                );
            }
            let data = unsafe { std::slice::from_raw_parts(ptr, cur_len as usize) };
            // RGB32 行可能有 padding；负 stride 表示 bottom-up（历史 renderer 同款处理）。
            let raw_stride =
                unsafe { media_type.GetUINT64(&MF_MT_DEFAULT_STRIDE) }.unwrap_or(0) as i64;
            let row_bytes = width as usize * 4;
            let stride = if raw_stride == 0 {
                row_bytes
            } else {
                raw_stride.unsigned_abs() as usize
            };
            let bottom_up = raw_stride < 0;
            if stride < row_bytes || data.len() < stride * height as usize {
                bail!(
                    "RGB32 buffer 尺寸不足: stride={} len={}",
                    stride,
                    data.len()
                );
            }
            let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
            for row in 0..height as usize {
                let src_row = if bottom_up {
                    height as usize - 1 - row
                } else {
                    row
                };
                let line = &data[src_row * stride..src_row * stride + row_bytes];
                for px in line.chunks_exact(4) {
                    // RGB32 内存布局是 BGRA，这里做 BGR→RGB 并丢 alpha
                    rgb.push(px[2]);
                    rgb.push(px[1]);
                    rgb.push(px[0]);
                }
            }
            Ok((rgb, width, height))
        })();
        unsafe { buffer.Unlock() }.context("MediaBuffer Unlock 失败")?;
        result
    }

    /// 抽取单帧并编码为 WebP 字节。须在已 COM 初始化的线程上调用。
    fn extract_one(path: &Path) -> Result<Vec<u8>> {
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let attrs: IMFAttributes = unsafe {
            let mut value = None;
            MFCreateAttributes(&mut value, 2)?;
            let value = value.context("MFCreateAttributes 失败")?;
            // SourceReader 默认只输出解码器原生格式（多为 NV12/YUY2），
            // 直接请求 RGB32 会得 MF_E_INVALIDMEDIATYPE。
            // MSDN：ENABLE_VIDEO_PROCESSING 正是「YUV→RGB-32 软件转换」，
            // 且明确写着面向「抽取少量帧，例如创建视频缩略图」的场景。
            // 它要求 D3D_MANAGER / DISABLE_CONVERTERS 为 FALSE（默认值即满足），
            // 不能与 ADVANCED_VIDEO_PROCESSING 同设（后者会拉起 XVP，缺少
            // D3D device manager 时 MFCreateSourceReaderFromURL 直接 E_INVALIDARG）。
            value.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            value
        };
        let reader: IMFSourceReader =
            unsafe { MFCreateSourceReaderFromURL(windows::core::PCWSTR(wide.as_ptr()), &attrs) }
                .with_context(|| format!("MF 无法打开视频: {}", path.display()))?;

        unsafe {
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, true)?;

            // 请求 RGB32：MF 内部完成 YUV→RGB，绕开 NV12/DXVA 重管线。
            let media_type: IMFMediaType = MFCreateMediaType()?;
            media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            media_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                None,
                &media_type,
            )?;

            // 与 VideoSession::seek_zero 一致：先 Flush 丢弃在途 sample，再定位。
            // 不 Flush 直接 seek 会让解码器状态错乱，ReadSample 可能返回 E_POINTER。
            reader.Flush(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)?;
            let mut seek = seek_one_second();
            reader.SetCurrentPosition(&GUID::default(), &seek)?;
            PropVariantClear(&mut seek)?;
        }

        let (rgb, width, height) = read_rgb32_frame(&reader)?;
        let image = RgbImage::from_raw(width, height, rgb).context("构造 RGB 图像失败")?;
        let thumbnail = DynamicImage::ImageRgb8(image).thumbnail(480, 480);
        let mut encoded = Vec::new();
        WebPEncoder::new_lossless(&mut encoded)
            .encode(
                thumbnail.as_bytes(),
                thumbnail.width(),
                thumbnail.height(),
                thumbnail.color().into(),
            )
            .context("WebP 编码失败")?;
        Ok(encoded)
    }

    /// 同步抽取一整批，返回成功项。调用方须保证本线程已初始化 COM/MF
    /// （本模块的两个入口都会建立 guard）。由 blocking 线程调用以免阻塞 async runtime。
    pub fn extract_batch(
        items: Vec<(i32, PathBuf)>,
        thumbnails_dir: PathBuf,
    ) -> Vec<(i32, PathBuf)> {
        if let Err(e) = ensure_dir(&thumbnails_dir) {
            log::warn!("[VideoThumb] 创建缩略图目录失败: {:#}", e);
            return vec![];
        }
        // 声明顺序即 drop 逆序：mf 先 shutdown，com 后 uninitialize。
        let _com = ComScope::init();
        let _mf = match MfScope::acquire() {
            Ok(guard) => guard,
            Err(e) => {
                log::warn!("[VideoThumb] MF 初始化失败，跳过整批: {:?}", e);
                return vec![];
            }
        };
        let mut done = Vec::new();
        for (id, path) in items {
            match extract_one(&path) {
                Ok(bytes) => {
                    let thumb_path = thumbnails_dir.join(format!("{id}.webp"));
                    match std::fs::write(&thumb_path, &bytes) {
                        Ok(()) => done.push((id, thumb_path)),
                        Err(e) => log::warn!("[VideoThumb] 写入 #{} 失败: {:?}", id, e),
                    }
                }
                Err(e) => log::warn!("[VideoThumb] 抽取 #{} 失败: {:?}", id, e),
            }
        }
        done
    }

    /// 子线程 fire-and-forget 处理整批（后台定时任务用）；完成后回调成功项，
    /// 线程结束即释放 COM/MF 引用计数。
    pub fn spawn_extract_batch(
        items: Vec<(i32, PathBuf)>,
        thumbnails_dir: PathBuf,
        on_done: Box<dyn FnOnce(Vec<(i32, PathBuf)>) + Send>,
    ) {
        thread::spawn(move || {
            let done = extract_batch(items, thumbnails_dir);
            on_done(done);
        });
    }
}
