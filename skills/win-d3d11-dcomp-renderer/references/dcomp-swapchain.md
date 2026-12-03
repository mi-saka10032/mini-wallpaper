# DirectComposition SwapChain, ResizeBuffers & DeviceLost Reference

Verified with `windows 0.61` on Windows 10 and Windows 11 24H2/25H2.

## 1. Window Creation (`WS_EX_NOREDIRECTIONBITMAP` at Creation Time)

```rust
let hwnd = unsafe {
    CreateWindowExW(
        WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        CLASS_NAME,
        WINDOW_NAME,
        WS_POPUP,
        rect.x,
        rect.y,
        rect.width,
        rect.height,
        None,
        None,
        Some(instance.into()),
        None,
    )?
};
```

After `embed_in_desktop(..., EmbedPolicy::Native)` and `ShowWindow(hwnd, SW_SHOWNA)`, strip top-level/click-through extended bits while preserving `WS_EX_NOREDIRECTIONBITMAP`:

```rust
let old_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
let new_ex = old_ex
    & !(WS_EX_TRANSPARENT.0 as isize)
    & !(WS_EX_NOACTIVATE.0 as isize)
    & !(WS_EX_TOOLWINDOW.0 as isize);
SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex);
SetWindowPos(
    hwnd, None, 0, 0, 0, 0,
    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
)?;
```

## 2. Creating Composition SwapChain + DirectComposition Tree

```rust
pub struct CompositionSwapChain {
    pub swap_chain: IDXGISwapChain1,
    pub device: IDCompositionDevice,
    pub target: IDCompositionTarget,
    pub visual: IDCompositionVisual,
}

pub fn create_composition_swap_chain(
    device: &ID3D11Device,
    hwnd: HWND,
    width: u32,
    height: u32,
) -> Result<CompositionSwapChain> {
    // Obtain factory from the exact same adapter that created `device`.
    let dxgi_device: IDXGIDevice = device.cast()?;
    let adapter = unsafe { dxgi_device.GetAdapter()? };
    let factory: IDXGIFactory2 = unsafe { adapter.GetParent()? };
    let device_unknown: IUnknown = device.cast()?;

    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        Stereo: FALSE,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
        Flags: 0,
    };

    let swap_chain: IDXGISwapChain1 = unsafe {
        factory.CreateSwapChainForComposition(&device_unknown, &desc, None::<&IDXGIOutput>)?
    };

    let comp_device: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_device)? };
    let comp_target = unsafe { comp_device.CreateTargetForHwnd(hwnd, true)? };
    let comp_visual = unsafe { comp_device.CreateVisual()? };

    let content: IUnknown = swap_chain.cast()?;
    unsafe {
        comp_visual.SetContent(&content)?;
        comp_target.SetRoot(&comp_visual)?;
        comp_device.Commit()?;
    }

    Ok(CompositionSwapChain {
        swap_chain,
        device: comp_device,
        target: comp_target,
        visual: comp_visual,
    })
}
```

## 3. Flip-Model RTV Rebind & `ResizeBuffers`

```rust
fn bind_current_backbuffer(&mut self) -> Result<()> {
    unsafe {
        self.context
            .OMSetRenderTargets(Some(&[None]), None::<&ID3D11DepthStencilView>);
    }
    self.render_target = None;

    let back_buffer: ID3D11Texture2D = unsafe { self.swap_chain.GetBuffer(0)? };
    let mut rtv: Option<ID3D11RenderTargetView> = None;
    unsafe {
        self.device.CreateRenderTargetView(&back_buffer, None, Some(&mut rtv))?;
    }
    let rtv = rtv.context("CreateRenderTargetView failed")?;
    unsafe {
        self.context
            .OMSetRenderTargets(Some(&[Some(rtv.clone())]), None::<&ID3D11DepthStencilView>);
    }
    self.render_target = Some(rtv);
    Ok(())
}

pub fn update_rect(&mut self, rect: MonitorRect) -> Result<()> {
    if self.rect == rect {
        return Ok(());
    }
    // MUST release all backbuffer references before ResizeBuffers.
    unsafe {
        self.context
            .OMSetRenderTargets(Some(&[None]), None::<&ID3D11DepthStencilView>);
    }
    self.render_target = None;

    self.window.set_bounds(rect)?;
    unsafe {
        self.swap_chain.ResizeBuffers(
            2,
            rect.width as u32,
            rect.height as u32,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            DXGI_SWAP_CHAIN_FLAG(0),
        )?;
    }
    self.rect = rect;
    self.bind_current_backbuffer()
}
```

## 4. Unified `DeviceLost` Detection

```rust
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DRIVER_INTERNAL_ERROR,
};

pub trait DeviceLostHResult {
    fn lost_hresult(&self) -> Option<windows::core::HRESULT>;
}

impl DeviceLostHResult for anyhow::Error {
    fn lost_hresult(&self) -> Option<windows::core::HRESULT> {
        self.chain().find_map(|cause| {
            cause.downcast_ref::<windows::core::Error>().map(|e| e.code())
        })
    }
}

impl DeviceLostHResult for windows::core::Error {
    fn lost_hresult(&self) -> Option<windows::core::HRESULT> {
        Some(self.code())
    }
}

pub fn is_device_lost<E: DeviceLostHResult>(err: &E) -> bool {
    err.lost_hresult().is_some_and(|code| {
        code == DXGI_ERROR_DEVICE_REMOVED
            || code == DXGI_ERROR_DEVICE_RESET
            || code == DXGI_ERROR_DRIVER_INTERNAL_ERROR
    })
}
```
