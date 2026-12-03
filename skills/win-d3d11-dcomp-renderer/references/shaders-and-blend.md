# HLSL Shaders, Constant Buffer & Premultiplied Crossfade Reference

One shared `cbuffer Fade` (48 bytes = 3 × `float4`) drives both `ps_main` (BGRA image/GIF) and `ps_nv12` (NV12 video with dynamic BT.601/BT.709 × limited/full coefficients), avoiding shader permutation explosion.

## 1. HLSL Source (`vs_5_0` / `ps_5_0`)

```hlsl
struct VS_IN {
    float2 pos : POSITION;
    float2 uv  : TEXCOORD0;
};

struct VS_OUT {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VS_OUT vs_main(VS_IN input) {
    VS_OUT output;
    output.pos = float4(input.pos, 0.0, 1.0);
    output.uv = input.uv;
    return output;
}

Texture2D wallpaper : register(t0);
SamplerState linear_sampler : register(s0);

cbuffer Fade : register(b0) {
    float4 fade_params;  // x = fade_alpha, yzw reserved
    float4 yuv_params;   // x = y_offset, y = y_scale, z = r_v, w = g_u
    float4 yuv_params2;  // x = g_v, y = b_u, zw reserved
};

float4 ps_main(VS_OUT input) : SV_TARGET {
    float4 color = wallpaper.Sample(linear_sampler, input.uv);
    // Swapchain is DXGI_ALPHA_MODE_PREMULTIPLIED: output premultiplied RGB.
    color.rgb *= fade_params.x;
    color.a = fade_params.x;
    return color;
}

Texture2D y_plane  : register(t0);
Texture2D uv_plane : register(t1);

float4 ps_nv12(VS_OUT input) : SV_TARGET {
    float y = saturate((y_plane.Sample(linear_sampler, input.uv).r - yuv_params.x) * yuv_params.y);
    float2 uv = uv_plane.Sample(linear_sampler, input.uv).rg - 0.5;
    float r = saturate(y + yuv_params.z * uv.y);
    float g = saturate(y - yuv_params.w * uv.x - yuv_params2.x * uv.y);
    float b = saturate(y + yuv_params2.y * uv.x);
    return float4(float3(r, g, b) * fade_params.x, fade_params.x);
}
```

## 2. Rust `#[repr(C)]` Vertex & Constant Buffer Layout

```rust
#[repr(C)]
struct Vertex {
    position: [f32; 2], // offset 0, DXGI_FORMAT_R32G32_FLOAT
    texcoord: [f32; 2], // offset 8, DXGI_FORMAT_R32G32_FLOAT
}

#[repr(C)]
struct FadeConstants {
    alpha: f32,
    _pad0: [f32; 3],
    yuv0: [f32; 4], // [y_offset, y_scale, r_v, g_u]
    yuv1: [f32; 4], // [g_v, b_u, 0.0, 0.0]
}

// NDC quad with flipped V (D3D texture origin is top-left; NDC Y points up).
const QUAD: [Vertex; 4] = [
    Vertex { position: [-1.0, -1.0], texcoord: [0.0, 1.0] },
    Vertex { position: [ 1.0, -1.0], texcoord: [1.0, 1.0] },
    Vertex { position: [-1.0,  1.0], texcoord: [0.0, 0.0] },
    Vertex { position: [ 1.0,  1.0], texcoord: [1.0, 0.0] },
];
```

## 3. Rasterizer & Premultiplied Blend State

- **Rasterizer**: `FillMode = D3D11_FILL_SOLID`, `CullMode = D3D11_CULL_NONE` (prevents `TRIANGLESTRIP` winding mismatch from culling the quad).
- **Blend**:
  ```rust
  D3D11_RENDER_TARGET_BLEND_DESC {
      BlendEnable: BOOL(1),
      SrcBlend: D3D11_BLEND_ONE,
      DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
      BlendOp: D3D11_BLEND_OP_ADD,
      SrcBlendAlpha: D3D11_BLEND_ONE,
      DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
      BlendOpAlpha: D3D11_BLEND_OP_ADD,
      RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
  }
  ```
- **Two-Pass Crossfade Math**:
  - Pass 1 (`from`, `alpha = 1.0`): writes `(from.rgb, 1.0)` into RT.
  - Pass 2 (`to`, `alpha = t`): `ONE * (to.rgb * t) + (1 - t) * from.rgb = to * t + from * (1 - t)`; alpha = `t + (1 - t) * 1.0 = 1.0`.
- **Shader dispatch criterion**: bind `ps_nv12` when `views[1].is_some()` (UV plane present), otherwise `ps_main`.
