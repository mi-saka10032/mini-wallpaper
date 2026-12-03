# AGENTS.md — Mini Wallpaper Contributor & Agent Guide

Guidance for coding agents and contributors working directly in this repository (`mini-wallpaper`).
For reusable, project-agnostic Windows/Rust desktop embedding and rendering skills extracted from this codebase, see [`skills/README.md`](skills/README.md).

---

## 1. Architecture Overview

Tauri 2 desktop wallpaper manager for Windows 10 & Windows 11 24H2+.

### Backend Layering (`src-tauri/src/`)

Dependencies flow strictly downward — **never invert**:

```text
commands/  &  platform/{tray, global_shortcut, windows/monitor_hotplug}
       │  construct AppServices::new(ctx, scheduler)
       ▼
  application/          Use-case orchestration (DB → timers → reconcile)
     ├── effects/       Side-effect handlers (action_dispatch, deletion, favorite, setting, timers, watched)
     ├── services/      Pure DB & domain logic (SQLite/SeaORM; ZERO AppContext / TaskRegistry deps)
     ├── context/       AppContext (db, unified_manager, toast_manager, play_queues, watched_syncing)
     │   └── unified_manager/   Single serialized reconcile engine (engine.rs pure, native.rs, webview.rs, monitors.rs)
     ├── tasks/         TaskRegistry (key -> JoinHandle lifecycle: carousel, watched_folder, fullscreen_detector, window_size)
     └── platform/      OS adapters (windows/desktop_embedder, windows/desktop_renderer, video_thumbnail, asset_scope, tray)
```

### Mandatory Lock Ordering (Rust)

1. **Database I/O first** (hold **no** app mutexes).
2. **`scheduler` (`Arc<Mutex<TaskRegistry>>`)** — brief lock to spawn/stop/restart timers; drop before reconciling when possible.
3. **`unified_manager` (`Mutex<UnifiedWallpaperManager>`)** — innermost lock for `reconcile(ReconcileScope)`.

Never acquire `scheduler` while holding `unified_manager`.

### Frontend Architecture (`src/`)

- **React 19 + TypeScript 5.8 + Vite 8 + Tailwind CSS 4 + Radix UI + Zustand 5**.
- **Typed IPC & Cache Invalidation**:
  - All command names & DTO types live in `src/api/config.ts`.
  - Write commands go through `src/api/invoke.ts`, which auto-toasts errors (unless `{ silent: true }`) and publishes invalidation signals via `src/stores/pubsubStore.ts` (`COMMAND_SIGNALS`).
  - `src/pages/main/App.tsx` is the single subscriber mapping `Signal.{VIEW, FAVORITES, TRASH, COLLECTIONS}` to store refreshes.
  - `src/stores/pubsubStore.ts` must **never** import business stores (prevents circular imports).
- **Multi-window Vite entries**: `index.html` (main), `wallpaper.html` (WebView fallback), `toast.html` (transparent action toast).
- **i18n**: `src/i18n/{en,zh}.json` and `src/pages/toast/toast-{en,zh}.json` (keep keys synchronized; tray labels live in `src-tauri/src/platform/tray.rs`).

---

## 2. Key Technical Constraints

- **Windows-only native code** is gated behind `#[cfg(target_os = "windows")]` (`desktop_embedder`, `desktop_renderer`, `monitor_geometry`, `monitor_hotplug`, `recycle_bin`, `video_thumbnail::windows_impl`). Non-Windows hosts can still run `cargo check` and `cargo test --lib`.
- **Adding a Tauri command**: implement in `src-tauri/src/commands/<domain>.rs`, export & register in `commands/mod.rs` (`all_handlers!`), add constant + types in `src/api/config.ts`, wrap in `src/api/<domain>.ts`, and map invalidation signals in `src/stores/pubsubStore.ts` if it mutates state.
- **Adding a Rust → Frontend event**: define `EventPayload` struct in `src-tauri/src/events.rs`, mirror in `src/api/event.ts` (`EVENTS` + `EventMap`).
- **Soft-delete invariant**: all normal wallpaper queries in Rust must go through `wallpaper_service::active()` / `not_deleted()`; never hand-write `deleted_at` filters in services.
- **Radix Dialogs without `DialogDescription`**: pass `aria-describedby={undefined}` on `<DialogContent>` to suppress console warnings (do **not** pass it when `DialogDescription` exists).

---

## 3. Verification Commands

Run after making changes:

```bash
# Frontend typecheck & production build
pnpm build

# Frontend lint & format check (oxlint / oxfmt)
pnpm lint
pnpm format:check

# Rust check & unit tests (runs pure reconcile engine + SQLite service tests cross-platform)
cargo test --manifest-path src-tauri/Cargo.toml --lib
```

---

## 4. Deep-Dive Docs & Skills

- Architecture & reconcile plan: `docs/ARCHITECTURE_RESTRUCTURE_PLAN.md`, `src-tauri/src/context/unified_manager/README.md`
- Desktop embedding: `skills/win-desktop-embedder/SKILL.md`, `docs/DESKTOP_EMBEDDER_TECH_DOC.md`
- Native D3D11/DirectComposition renderer: `skills/win-d3d11-dcomp-renderer/SKILL.md`, `src-tauri/src/platform/windows/desktop_renderer/README.md`, `docs/NATIVE_RENDERER_TECH_DOC.md`
- Media Foundation video & thumbnails: `skills/win-mf-video-pipeline/SKILL.md`, `docs/VIDEO_THUMBNAIL_TECH_DOC.md`
