# YUV → RGB Color Matrix & Nominal Range Reference

Real-world MP4 wallpapers frequently omit `MF_MT_YUV_MATRIX` and `MF_MT_VIDEO_NOMINAL_RANGE` (`GetUINT32` fails or returns `0x7FFFFFFF`). Relying purely on metadata or hardcoding BT.601 causes visible skin-tone and high-saturation color shifts on HD/2K/4K videos.

## 1. Decision Policy (Metadata First, Resolution Fallback)

| Input Attribute | Value | Decision |
|---|---|---|
| `MF_MT_YUV_MATRIX` | `1` (`MFVideoTransferMatrix_BT709`) | `bt709 = true` |
| `MF_MT_YUV_MATRIX` | `2` (`MFVideoTransferMatrix_BT601`) | `bt709 = false` |
| `MF_MT_YUV_MATRIX` | Missing / Unknown / `SMPTE240M` / `BT2020` | **`height >= 720` → `bt709 = true`**, else `bt709 = false` |
| `MF_MT_VIDEO_NOMINAL_RANGE` | `1` (`MFNominalRange_0_255` / full) | `limited = false` |
| `MF_MT_VIDEO_NOMINAL_RANGE` | Anything else (including missing) | `limited = true` (`16..235` Y, `16..240` UV) |

Keep `is_bt709(matrix: Option<u32>, height: u32) -> bool` as the single source of truth shared between coefficient calculation and diagnostic logging. Never reverse-infer BT.709 from `r_v` threshold comparisons.

## 2. Coefficient Formula (`YuvCoeffs`)

Derived from ITU-R luma weights $(K_r, K_b)$ with $K_g = 1 - K_r - K_b$:
- **BT.709**: $K_r = 0.2126,\; K_b = 0.0722$
- **BT.601**: $K_r = 0.2990,\; K_b = 0.1140$

```rust
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct YuvCoeffs {
    pub y_offset: f32,
    pub y_scale: f32,
    pub r_v: f32,
    pub g_u: f32,
    pub g_v: f32,
    pub b_u: f32,
}

impl YuvCoeffs {
    pub fn is_bt709(matrix: Option<u32>, height: u32) -> bool {
        match matrix {
            Some(1) => true,  // MFVideoTransferMatrix_BT709
            Some(2) => false, // MFVideoTransferMatrix_BT601
            _ => height >= 720,
        }
    }

    pub fn new(bt709: bool, limited: bool) -> Self {
        let (kr, kb) = if bt709 { (0.2126f32, 0.0722f32) } else { (0.299f32, 0.114f32) };
        let kg = 1.0 - kr - kb;
        let (y_offset, y_scale, uv_scale) = if limited {
            (16.0 / 255.0, 255.0 / 219.0, 255.0 / 224.0)
        } else {
            (0.0, 1.0, 1.0)
        };
        Self {
            y_offset,
            y_scale,
            r_v: uv_scale * 2.0 * (1.0 - kr),
            g_u: uv_scale * 2.0 * kb * (1.0 - kb) / kg,
            g_v: uv_scale * 2.0 * kr * (1.0 - kr) / kg,
            b_u: uv_scale * 2.0 * (1.0 - kb),
        }
    }
}
```

## 3. Shader Packing

Pack the 6 floats into two `float4` slots inside the existing `FadeConstants` cbuffer (zero extra texture/shader variants, +32 bytes per cbuffer):
- `yuv0 = [y_offset, y_scale, r_v, g_u]`
- `yuv1 = [g_v, b_u, 0.0, 0.0]`
