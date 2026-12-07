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
let _listenersPromise: Promise<void> | null = null;
let _retryTimer: number | null = null;
let _retryAttempts = 0;

const MAX_INIT_RETRIES = 3;
const INIT_RETRY_BASE_MS = 2000;

function cleanupListeners() {
  _eventUnlisten?.();
  _eventUnlisten = null;
  _configRefreshUnlisten?.();
  _configRefreshUnlisten = null;
}

function clearRetryTimer() {
  if (_retryTimer !== null) {
    window.clearTimeout(_retryTimer);
    _retryTimer = null;
  }
}

// HMR 安全：开发环境下模块热替换时清理事件监听器与重试定时器
if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    clearRetryTimer();
    cleanupListeners();
    _initialized = false;
    _initPromise = null;
    _listenersPromise = null;
    _retryAttempts = 0;
  });
}

export const useMonitorConfigStore = create<MonitorConfigState>((set, get) => {
  // 事件监听与首次 getMonitorConfigs 解耦：即便首次拉取失败，两路监听也会尽量挂上；
  // 若注册本身失败则清掉半截监听，由启动退避重试或后续 fetchConfigs/upsert 自愈。
  const ensureListeners = async (): Promise<void> => {
    if (_eventUnlisten && _configRefreshUnlisten) return;
    if (_listenersPromise) return _listenersPromise;

    _listenersPromise = (async () => {
      try {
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

        if (!_configRefreshUnlisten) {
          _configRefreshUnlisten = await listen(EVENTS.MONITOR_CONFIG_REFRESHED, async () => {
            const configs = await getMonitorConfigs();
            set({ configs });
          });
        }
      } catch (e) {
        cleanupListeners();
        throw e;
      } finally {
        _listenersPromise = null;
      }
    })();

    return _listenersPromise;
  };

  const scheduleInitRetry = () => {
    if (_initialized || _retryTimer !== null || _retryAttempts >= MAX_INIT_RETRIES) return;
    const delay = INIT_RETRY_BASE_MS * 2 ** _retryAttempts;
    _retryAttempts += 1;
    _retryTimer = window.setTimeout(() => {
      _retryTimer = null;
      void get()
        .init()
        .catch((e) => {
          console.error("[monitorConfigStore.init] retry failed:", e);
        });
    }, delay);
  };

  return {
    configs: [],
    loading: false,

    init: async () => {
      if (_initialized) return;
      if (_initPromise) return _initPromise;

      _initPromise = (async () => {
        set({ loading: true });
        try {
          // 监听注册与首拉解耦并行：首拉失败不影响监听挂载，监听失败也不阻断数据拉取。
          const [configsResult, listenersResult] = await Promise.allSettled([
            getMonitorConfigs(),
            ensureListeners(),
          ]);

          if (configsResult.status === "fulfilled") {
            set({ configs: configsResult.value });
            // 启动所有满足条件的轮播定时器
            try {
              await invoke(COMMANDS.START_TIMERS);
            } catch (e) {
              console.error("[monitorConfigStore.init] start_timers failed:", e);
            }
          }

          if (configsResult.status === "rejected" || listenersResult.status === "rejected") {
            _initialized = false;
            scheduleInitRetry();
            const err =
              configsResult.status === "rejected"
                ? configsResult.reason
                : (listenersResult as PromiseRejectedResult).reason;
            throw err;
          }

          clearRetryTimer();
          _retryAttempts = 0;
          _initialized = true;
        } finally {
          _initPromise = null;
          set({ loading: false });
        }
      })();

      return _initPromise;
    },

    fetchConfigs: async () => {
      // 兜底自愈：若启动期监听未能挂上，后续任意刷新都会自动补挂。
      void ensureListeners().catch(() => {});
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
      await get().fetchConfigs();
      return config;
    },

    remove: async (id, _monitorId) => {
      await deleteMonitorConfig(id);
      set((state) => ({
        configs: state.configs.filter((c) => c.id !== id),
      }));
    },
  };
});
