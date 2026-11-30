/** 前端 UI 内部事件（window CustomEvent，不经过 Tauri IPC）。 */
export const UI_EVENTS = {
  /** Sidebar 监听夹组的 + 请求打开 Toolbar 持有的目录监听弹窗 */
  OPEN_WATCHED_DIALOG: "ui:open-watched-dialog",
} as const;
