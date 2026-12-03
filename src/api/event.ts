import { listen as tauriListen, type UnlistenFn } from "@tauri-apps/api/event";

/** Tauri 事件名常量 */
export const EVENTS = {
  WALLPAPER_CHANGED: "wallpaper-changed",
  /** 主窗口缩略图更新事件（由 timer_manager 轮播切换时发送给 app_handle） */
  THUMBNAIL_CHANGED: "thumbnail-changed",
  /** 视频缩略图生成完成（前端只提示，不自动刷新） */
  VIDEO_THUMBNAIL_READY: "video-thumbnail-ready",
  BACKUP_PROGRESS: "backup-progress",
  FULLSCREEN_CHANGED: "fullscreen-changed",
  /** extend 模式视频同步：master 窗口广播 currentTime，slave 窗口对齐 */
  VIDEO_SYNC: "video-sync",
  /** 全局音量变更事件（后端 setting effect 广播给所有壁纸窗口） */
  VOLUME_CHANGED: "volume-changed",
  /** fitMode 变更事件（后端发送给指定壁纸窗口） */
  FIT_MODE_CHANGED: "fit-mode-changed",
  /** displayMode 变更事件（后端发送给指定壁纸窗口） */
  DISPLAY_MODE_CHANGED: "display-mode-changed",
  /** 壁纸清空事件（壁纸被删除且无后续壁纸可切换时，通知壁纸窗口清空显示） */
  WALLPAPER_CLEARED: "wallpaper-cleared",
  /** 显示器配置刷新事件（后端删除操作导致 config 变更，通知主窗口重新拉取） */
  MONITOR_CONFIG_REFRESHED: "monitor-config-refreshed",
  /** 应用设置刷新事件（场景恢复等后端直接改 app_settings 后通知主窗口重取） */
  APP_SETTINGS_REFRESHED: "app-settings-refreshed",
  /** 动作反馈 Toast 事件（后端 dispatch_action 完成后通知前端显示反馈） */
  ACTION_TOAST: "action-toast",
  /** 收藏归属变更事件（壁纸被加入/移出内置「我喜欢」收藏夹时发送） */
  FAVORITES_CHANGED: "favorites-changed",
  RENDERER_ERROR: "renderer-error",
  /** extend 视口（M20：Rust 按目标屏 DPI 算好 CSS 像素后定向推送） */
  EXTEND_VIEWPORT: "extend-viewport",
  /** 监听目录生命周期变化（新建 / 移除 / 路径失效清库删夹） */
  WATCHED_FOLDERS_CHANGED: "watched-folders-changed",
  /** 后台扫描等旁路写入改变壁纸集合（只刷基础快照，不重同步其它监听夹） */
  WALLPAPERS_CHANGED: "wallpapers-changed",
} as const;

/** 壁纸变更事件 payload */
export interface WallpaperChangedPayload {
  monitor_id: string;
  wallpaper_id: number;
}

/** 缩略图变更事件 payload（主窗口使用） */
export interface ThumbnailChangedPayload {
  monitor_id: string;
  wallpaper_id: number;
}

/** 备份进度事件 payload */
export interface BackupProgressPayload {
  current: number;
  total: number;
}

/** 全屏状态变更事件 payload */
export interface FullscreenChangedPayload {
  is_fullscreen: boolean;
}

/** 音量变更事件 payload */
export interface VolumeChangedPayload {
  volume: number;
}

/** fitMode 变更事件 payload */
export interface FitModeChangedPayload {
  monitor_id: string;
  fit_mode: string;
}

/** displayMode 变更事件 payload */
export interface DisplayModeChangedPayload {
  monitor_id: string;
  display_mode: string;
}

/** 壁纸清空事件 payload */
export interface WallpaperClearedPayload {
  monitor_id: string;
}

/** 视频同步事件 payload（extend 模式跨窗口帧同步） */
export interface VideoSyncPayload {
  current_time: number;
}

/** 动作反馈 Toast 事件 payload */
export interface ActionToastPayload {
  /** 动作标识（camelCase，如 "next"、"togglePause"） */
  action: string;
  /** 人类可读的反馈消息 */
  message: string;
}

/** 收藏归属变更事件 payload */
export interface FavoritesChangedPayload {
  /** 被切换的壁纸 ID */
  wallpaper_id: number;
  /** 切换后的状态：true = 已收藏，false = 已取消收藏 */
  favorited: boolean;
}

export interface RendererErrorPayload {
  monitor_id: string | null;
  wallpaper_id: number | null;
  code: string;
  message: string;
}

/** 事件 → payload 类型映射 */
export interface EventMap {
  [EVENTS.WALLPAPER_CHANGED]: WallpaperChangedPayload;
  [EVENTS.THUMBNAIL_CHANGED]: ThumbnailChangedPayload;
  [EVENTS.VIDEO_THUMBNAIL_READY]: { ids: number[] };
  [EVENTS.BACKUP_PROGRESS]: BackupProgressPayload;
  [EVENTS.FULLSCREEN_CHANGED]: FullscreenChangedPayload;
  [EVENTS.VIDEO_SYNC]: VideoSyncPayload;
  [EVENTS.VOLUME_CHANGED]: VolumeChangedPayload;
  [EVENTS.FIT_MODE_CHANGED]: FitModeChangedPayload;
  [EVENTS.DISPLAY_MODE_CHANGED]: DisplayModeChangedPayload;
  [EVENTS.WALLPAPER_CLEARED]: WallpaperClearedPayload;
  [EVENTS.MONITOR_CONFIG_REFRESHED]: Record<string, never>;
  [EVENTS.APP_SETTINGS_REFRESHED]: Record<string, never>;
  [EVENTS.ACTION_TOAST]: ActionToastPayload;
  [EVENTS.FAVORITES_CHANGED]: FavoritesChangedPayload;
  [EVENTS.RENDERER_ERROR]: RendererErrorPayload;
  [EVENTS.EXTEND_VIEWPORT]: ExtendViewportPayload;
  [EVENTS.WATCHED_FOLDERS_CHANGED]: { invalidated_collection_id: number | null };
  [EVENTS.WALLPAPERS_CHANGED]: Record<string, never>;
}

/** extend 视口 payload（字段单位已是 CSS 像素，前端零计算） */
export interface ExtendViewportPayload {
  offsetX: number;
  offsetY: number;
  totalWidth: number;
  totalHeight: number;
  monitorWidth: number;
  monitorHeight: number;
}

/**
 * 类型安全的 listen 封装
 * 事件名和 payload 类型由 EventMap 自动推导
 */
export function listen<K extends keyof EventMap>(
  event: K,
  handler: (payload: EventMap[K]) => void,
): Promise<UnlistenFn> {
  return tauriListen<EventMap[K]>(event, (e) => handler(e.payload));
}
