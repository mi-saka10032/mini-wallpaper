import { create } from "zustand";
import { listen, EVENTS } from "@/api/event";
import type { MonitorConfig } from "@/api/config";
import { getMonitorConfigs, upsertMonitorConfig, deleteMonitorConfig } from "@/api/monitorConfig";
import { invoke } from "@/api/invoke";
import { COMMANDS } from "@/api/config";
import { useWallpaperStore } from "@/stores/wallpaperStore";

interface MonitorConfigState {
  configs: MonitorConfig[];
  loading: boolean;
  /** 初始化：检测显示器 → 批量 upsert active → 创建壁纸窗口 → 监听事件 */
  init: () => Promise<void>;
  fetchConfigs: () => Promise<void>;
  upsert: (params: {
    monitorId: string;
    wallpaperId?: number | null;
    collectionId?: number | null;
    clearCollection?: boolean;
    fitMode?: string;
    playMode?: string;
    playInterval?: number;
    isEnabled?: boolean;
    active?: boolean;
  }) => Promise<MonitorConfig>;
  remove: (id: number, monitorId?: string) => Promise<void>;
}

let _eventUnlisten: (() => void) | null = null;
let _configRefreshUnlisten: (() => void) | null = null;
let _initialized = false;
let _initPromise: Promise<void> | null = null;

function cleanupListeners() {
  _eventUnlisten?.();
  _eventUnlisten = null;
  _configRefreshUnlisten?.();
  _configRefreshUnlisten = null;
}

// HMR 安全：开发环境下模块热替换时清理事件监听器
if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    cleanupListeners();
    _initialized = false;
    _initPromise = null;
  });
}

export const useMonitorConfigStore = create<MonitorConfigState>((set) => ({
  configs: [],
  loading: false,

  init: async () => {
    if (_initialized) return;
    if (_initPromise) return _initPromise;

    _initPromise = (async () => {
      set({ loading: true });
      try {
        // 架构重整 Phase 3：显示器检测与壁纸窗口创建已由 Rust 侧
        // UnifiedWallpaperManager 在 setup 阶段完成，前端只读取配置用于展示。
        const configs = await getMonitorConfigs();
        set({ configs });

        // 启动所有满足条件的轮播定时器
        try {
          await invoke(COMMANDS.START_TIMERS);
        } catch (e) {
          console.error("[monitorConfigStore.init] start_timers failed:", e);
        }

        // 监听 thumbnail-changed 事件（主窗口缩略图更新）
        if (!_eventUnlisten) {
          _eventUnlisten = await listen(
            EVENTS.THUMBNAIL_CHANGED,
            ({ monitor_id, wallpaper_id }) => {
              set((state) => ({
                configs: state.configs.map((c) =>
                  c.monitor_id === monitor_id ? { ...c, wallpaper_id } : c,
                ),
              }));
              // 旁路写入（快捷键/轮播/托盘）可能切到基础缓存未覆盖的壁纸：
              // 兜底按 id 补拉，避免 Monitor 缩略图一直显示占位。
              const wpStore = useWallpaperStore.getState();
              if (!wpStore.wallpapers.some((w) => w.id === wallpaper_id)) {
                void wpStore.refreshByIds([wallpaper_id]).catch(() => {});
              }
            },
          );
        }

        // 监听 monitor-config-refreshed 事件（后端删除操作导致 config 变更，重新拉取）
        if (!_configRefreshUnlisten) {
          _configRefreshUnlisten = await listen(EVENTS.MONITOR_CONFIG_REFRESHED, async () => {
            const configs = await getMonitorConfigs();
            set({ configs });
          });
        }

        _initialized = true;
      } catch (e) {
        // 首次拉取或监听注册失败时复位状态并清理半截监听，允许后续重试。
        cleanupListeners();
        _initialized = false;
        throw e;
      } finally {
        _initPromise = null;
        set({ loading: false });
      }
    })();

    return _initPromise;
  },

  fetchConfigs: async () => {
    set({ loading: true });
    try {
      const configs = await getMonitorConfigs();
      set({ configs });
    } finally {
      set({ loading: false });
    }
  },

  upsert: async (params) => {
    // 后端单点裁决同步组：mirror/extend 下这一条请求会写全组所有 active 屏，
    // 因此本地状态必须全量刷新，不能只更新返回的基准屏（否则其它屏缩略图滞后）。
    const config = await upsertMonitorConfig(params);
    await useMonitorConfigStore.getState().fetchConfigs();
    return config;
  },

  remove: async (id, _monitorId) => {
    await deleteMonitorConfig(id);
    set((state) => ({
      configs: state.configs.filter((c) => c.id !== id),
    }));
  },
}));
