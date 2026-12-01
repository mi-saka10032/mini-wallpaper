import { create } from "zustand";

/**
 * 跨组件弹窗开关的单一数据源。
 *
 * 侧边栏的「+」与工具栏持有的监听目录弹窗不在同一棵组件子树里，
 * 用 window 自定义事件桥接会让开关状态无处可查、也无法被别处复用；
 * 收敛到 store 后两端只读写同一个布尔值。
 */
interface DialogState {
  watchedFoldersOpen: boolean;
  setWatchedFoldersOpen: (open: boolean) => void;
  openWatchedFolders: () => void;
}

export const useDialogStore = create<DialogState>((set) => ({
  watchedFoldersOpen: false,
  setWatchedFoldersOpen: (open) => set({ watchedFoldersOpen: open }),
  openWatchedFolders: () => set({ watchedFoldersOpen: true }),
}));
