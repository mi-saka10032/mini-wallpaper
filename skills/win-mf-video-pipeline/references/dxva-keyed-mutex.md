# DXVA Keyed Mutex Protocol, Multi-Monitor Dedup & WASAPI Sync Reference

Verified with `windows 0.61` on Windows 10 and Windows 11 24H2/25H2.

## 1. Keyed Mutex Texture Handoff (Single & Multi-Monitor)

Even on a **single monitor**, keyed mutex synchronization is mandatory because two separate D3D11 devices on two threads share the frame:
- **Video worker thread**: owns an independent `ID3D11Device` (with `VIDEO_SUPPORT`) bound to `IMFDXGIDeviceManager` for DXVA decode + `VideoProcessorBlt`.
- **Renderer thread**: owns `SharedDevice` (`ID3D11Device` + immediate `ID3D11DeviceContext`) and opens the shared texture via NT handle (`OpenSharedResource`).

### Avoiding `VIDEOPROCESSORBLT_OUTPUTHAZARD` (`0x80070057`)
Never target the keyed-mutex shared texture directly with `VideoProcessorBlt` (the driver may schedule Blt on another GPU context that does not hold the mutex). Use a worker-private staging NV12 texture keyed by `(width, height)`:

```text
key 0 = worker owns write access
key 1 = renderer owns read access

Worker thread (VideoSession::process_sample):
  1. VideoProcessorBlt(src -> worker_staging_nv12)          // plain texture, NO keyed mutex
  2. if AcquireSync(0, 0).is_err() -> return Ok(false)      // keep sample, retry next tick
  3. CopyResource(shared_nv12, worker_staging_nv12)
  4. context.Flush()
  5. ReleaseSync(1) on success (or ReleaseSync(0) on error)

Renderer thread (VideoPlayback::begin_frame):
  1. if !state.ready -> return                              // prevent green zero-NV12 frame
  2. if AcquireSync(1, 0).is_err() -> return                // non-blocking: keep previous local frame
  3. CopyResource(local_nv12, shared_nv12)
  4. context.Flush()
  5. ReleaseSync(0)
  6. frame_ready = true                                     // Y/UV SRVs are now safe to sample
```

## 2. Multi-Monitor Frame-Level Deduplication

In `mirror` / `extend` modes, multiple `RenderSurface`s hold clones of the **same** `Arc<Mutex<VideoPlayback>>` (matched via `VideoIdentity(path, file_len, mtime)`).

Before drawing all surfaces in a frame, deduplicate by pointer identity:

```rust
let mut seen = HashSet::new();
for surface in surfaces.values() {
    for arc in surface.video_arcs() {
        let ptr = Arc::as_ptr(arc) as usize;
        if seen.insert(ptr) {
            if let Ok(mut playback) = arc.lock() {
                playback.begin_frame();
            }
        }
    }
}
```

If you call `begin_frame()` per monitor without deduplicating, Monitor 1 consumes `key 1` and releases `key 0`; Monitor 2's `AcquireSync(1, 0)` fails, leaving Monitor 2 stale or black.

Apply the same `Arc::as_ptr` deduplication for:
- `reset_clock` / `seek_zero` after crossfade finishes (avoids double-flushing the same `SourceReader`)
- `set_volume` and `set_paused` synchronization

## 3. Sidebar WASAPI Audio Thread (Clock-Mastered by Video)

- Video clock is the **sole master**; audio is an optional sidecar (`AudioPlayback::open` returns `Option<Self>`, so missing audio tracks or audio device failures never block video playback).
- Run a dedicated MTA thread owning its own `IMFSourceReader` (PCM/float) + WASAPI `IAudioClient` (`AUDCLNT_SHAREMODE_SHARED`, 200ms buffer = `2_000_000` 100ns) + `IAudioRenderClient` + `ISimpleAudioVolume`.
- Cap ring buffer (`MAX_RING_BYTES = 1 MiB`) so fast decode cannot grow memory unboundedly.
- Start audio **paused at position 0** (`paused = AtomicBool::new(true)`) so it never bleeds sound before fade-in finishes.
- Expose audio playback position as `Arc<AtomicU64>` (100ns units). Renderer checks drift only every **5 seconds** and issues `AudioCommand::Seek(video_time)` only when `|audio_pos - video_pos| > 100ms` (no per-frame audio chasing).
