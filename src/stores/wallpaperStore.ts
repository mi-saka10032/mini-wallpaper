import { open } from "@tauri-apps/plugin-dialog";
import { create } from "zustand";
import type { Wallpaper } from "@/api/config";
import i18n from "@/i18n";
import { getCollectionWallpapers } from "@/api/collection";
import {
  getAll as fetchAllWallpapers,
  importFiles as importWallpaperFiles,
  deleteBatch as deleteWallpaperBatch,
  getSupportedExtensions as fetchSupportedExtensions,
  getById as fetchWallpaperById,
} from "@/api/wallpaper";
import { publish, Signal } from "@/stores/pubsubStore";
import { useCollectionStore } from "@/stores/collectionStore";
import { setActiveView, syncWatchedFolder, WATCHED_PATH_INVALID } from "@/api/watchedFolder";
import { toast } from "@/components/ui/toast";
import { LIBRARY_VIEW_ID } from "@/constants/views";

// 从 config 中 re-export Wallpaper 类型，方便外部使用
export type { Wallpaper } from "@/api/config";

interface WallpaperState {
  /** 全部正常壁纸（activeId === 0 时即当前视图） */
  wallpapers: Wallpaper[];
  loading: boolean;
  /** 后端返回的支持扩展名列表（懒加载缓存） */
  supportedExtensions: string[];

  /**
   * 当前视图标识：0 = 本地壁纸，>0 = 收藏夹 id（普通/智能/「我喜欢」统一走后端分流），
   * 负值为非壁纸视图（如 -1 显示器设置、TRASH_VIEW_ID 回收站），此时不拉取。
   */
  activeId: number;
  /** 当前视图的壁纸列表 */
  viewWallpapers: Wallpaper[];
  /** 新增监听目录首次入库中的全局遮罩；与壁纸导入的 loading 区分 */
  watchedImporting: boolean;
  /** 当前视图是否为监听夹的同步加载（只有它需要全屏遮罩） */
  viewLoadingReason: "watched" | null;

  fetchSupportedExtensions: () => Promise<string[]>;
  /** 监听目录首次入库期间由 Toolbar 置位，遮罩覆盖至扫描入库完成 */
  setWatchedImporting: (value: boolean) => void;
  setViewLoadingReason: (value: "watched" | null) => void;
  fetchWallpapers: () => Promise<void>;
  /** 根据 ID 列表精确刷新 store 中对应壁纸（不全量拉取） */
  refreshByIds: (ids: number[]) => Promise<void>;
  /** 局部改壁纸显示名：不发失效信号（乐观操作成功后固化） */
  applyNameChange: (id: number, name: string) => void;

  /** 切换视图并拉取对应数据（内部带竞态守卫） */
  setActiveId: (id: number) => Promise<void>;
  /**
   * 失效后统一对齐本 store 的两份快照：全局 `wallpapers` 基础缓存
   * 与当前 `viewWallpapers` 视图快照。只由 pub/sub 订阅方调用，
   * 业务 action 不自行触发任何 fetch / refresh。
   */
  sync: () => Promise<void>;
  /** 按当前 activeId 重新拉取视图数据（负值视图直接返回） */
  refreshView: () => Promise<void>;

  /** 通过系统文件选择器导入（失败时上抛，由调用方提示） */
  importWallpapers: () => Promise<ImportResult>;
  /** 按文件路径导入壁纸（Tauri 原生拖放，release 下可用） */
  importByPaths: (paths: string[]) => Promise<ImportResult>;
  /** 移入回收站（可恢复） */
  deleteWallpapers: (ids: number[]) => Promise<void>;
}

/**
 * 两条导入路径（文件选择器 / 原生拖放）统一的返回形状。
 *
 * `cancelled` 区分「用户主动取消选择」与「选了但全部失败」：
 * 前者不该弹任何提示，后者必须报错。
 */
export interface ImportResult {
  /** 成功导入的数量 */
  imported: number;
  /** 因扩展名不受支持而跳过的数量 */
  skipped: number;
  /** 用户取消了文件选择（仅 importWallpapers 可能为 true） */
  cancelled: boolean;
}

/**
 * 视图请求序号：每次发起视图拉取自增，响应回来时比对。
 *
 * 快速切换收藏夹 A→B 时，A 的响应可能后到并覆盖 B 的数据（串台）。
 * 放在模块作用域而非 store state，是因为它纯属内部簿记，
 * 放进 state 会让每次自增都触发订阅者重渲染。
 */
let viewRequestSeq = 0;

/** 未导入任何文件时的中性结果（各字段为 0、未取消） */
const EMPTY_IMPORT_RESULT: ImportResult = {
  imported: 0,
  skipped: 0,
  cancelled: false,
};

/** 拉取当前视图的壁纸列表；前后两次 fetch 都走它，保证口径一致 */
async function fetchViewList(activeId: number): Promise<Wallpaper[]> {
  // 负值视图（显示器设置 / 回收站）不由本 store 负责，调用方已提前返回
  return activeId === LIBRARY_VIEW_ID ? fetchAllWallpapers() : getCollectionWallpapers(activeId);
}

/**
 * 视图数据拉取：监听夹进夹时先做一次 sync，再统一拉一次。
 * 抽帧已完全移至后端，不再按 thumb_path 补漏或二次 fetch。
 * 快速切夹由 viewRequestSeq 守卫丢弃过期响应。
 */
async function fetchViewData(activeId: number): Promise<Wallpaper[] | null> {
  if (activeId < 0) return null;
  const isWatched =
    activeId > LIBRARY_VIEW_ID &&
    useCollectionStore.getState().collections.find((c) => c.id === activeId)?.kind === "watched";
  if (isWatched) {
    const report = await syncWatchedFolder(activeId);
    // 监听夹 sync 可能新增/改/删壁纸：全局基础缓存 wallpapers 需同步，
    // 否则 Monitor 缩略图、单张下拉框、picker 等读取 wallpapers 处都缺数据。
    // 直接全量重取（不经过 Signal.VIEW，避免 refreshView→sync 死循环）。
    if (report.added > 0 || report.updated > 0 || report.removed > 0) {
      await useWallpaperStore.getState().fetchWallpapers();
    }
  }
  return fetchViewList(activeId);
}

export const useWallpaperStore = create<WallpaperState>((set, get) => ({
  wallpapers: [],
  loading: false,
  supportedExtensions: [],
  activeId: LIBRARY_VIEW_ID,
  viewWallpapers: [],
  watchedImporting: false,
  viewLoadingReason: null,

  setWatchedImporting: (value) => set({ watchedImporting: value }),
  setViewLoadingReason: (value) => set({ viewLoadingReason: value }),

  /**
   * 获取支持的扩展名（带缓存，仅首次调用时请求后端）。失败直接上抛，
   * 返回空数组会让调用方静默返回「没有可导入的文件」，与真实错误相互矛盾。
   */
  fetchSupportedExtensions: async () => {
    const cached = get().supportedExtensions;
    if (cached.length > 0) return cached;

    const extensions = await fetchSupportedExtensions();
    set({ supportedExtensions: extensions });
    return extensions;
  },

  fetchWallpapers: async () => {
    const list = await fetchAllWallpapers();
    // activeId 为本地壁纸时 wallpapers 就是当前视图，同步更新避免两份数据不一致
    set((state) =>
      state.activeId === LIBRARY_VIEW_ID
        ? { wallpapers: list, viewWallpapers: list }
        : { wallpapers: list },
    );
    // 视频抽帧由后端在导入 / 监听夹同步时自行完成，这里不再补抽：
    // 新增目录后立刻触发会让大批量入库卡住 UI。
  },

  setActiveId: async (id: number) => {
    if (get().activeId === id) return;
    // 通知后端暂停该夹的后台 diff（fire-and-forget，失败不影响 UI）
    setActiveView(id);
    set({ activeId: id });
    await get().refreshView();
  },

  sync: async () => {
    const activeId = get().activeId;
    // 负值视图（回收站 / 显示器设置）下 refreshView 直接返回，但全局基础缓存
    // 仍要对齐：恢复 / 清空都发生在回收站视图，picker 依赖这份列表。
    // activeId 为本地壁纸时 fetchWallpapers 会同时写入 viewWallpapers，一次查询足矣。
    if (activeId <= LIBRARY_VIEW_ID) {
      await get().fetchWallpapers();
      return;
    }
    // 收藏夹视图：基础缓存与当前视图是两次不同查询，都要重取
    await Promise.all([get().fetchWallpapers(), get().refreshView()]);
  },

  refreshView: async () => {
    const activeId = get().activeId;
    const seq = ++viewRequestSeq;
    // 只有监听夹的 refresh 需要全屏遮罩（同步 + 抽帧可能耗时）；
    // 本地库 / 普通夹 / 智能夹只拉一次，短暂加载不该闪遮罩。
    const isWatchedView =
      activeId > LIBRARY_VIEW_ID &&
      useCollectionStore
        .getState()
        .collections.some((c) => c.id === activeId && c.kind === "watched");
    if (isWatchedView) set({ viewLoadingReason: "watched" });

    if (activeId < 0) {
      return;
    }

    try {
      const list = await fetchViewData(activeId);
      // 响应回来时若已不是最新请求（用户又切了视图），丢弃本次结果
      if (seq !== viewRequestSeq) return;
      if (list === null) return;
      set(
        activeId === LIBRARY_VIEW_ID
          ? { wallpapers: list, viewWallpapers: list }
          : { viewWallpapers: list },
      );
    } catch (err) {
      const message = typeof err === "string" ? err : ((err as Error)?.message ?? String(err));
      if (message.includes(WATCHED_PATH_INVALID)) {
        set({ viewLoadingReason: null });
        // 进入夹/刷新时才发现路径失效：toast + 强制回本地壁纸栏 + 刷新夹列表。
        toast.error(i18n.t("watched.pathInvalid"));
        void useWallpaperStore.getState().setActiveId(LIBRARY_VIEW_ID);
        publish([Signal.VIEW, Signal.COLLECTIONS]);
        return;
      }
      throw err;
    } finally {
      if (seq === viewRequestSeq) set({ viewLoadingReason: null });
    }
  },

  applyNameChange: (id, name) =>
    set((state) => ({
      wallpapers: state.wallpapers.map((w) => (w.id === id ? { ...w, name } : w)),
      viewWallpapers: state.viewWallpapers.map((w) => (w.id === id ? { ...w, name } : w)),
    })),

  refreshByIds: async (ids: number[]) => {
    const results = await Promise.all(ids.map((id) => fetchWallpaperById(id)));
    const found = results.filter((wp): wp is Wallpaper => wp !== null);
    // viewWallpapers 只替换已存在项：它是当前视图成员快照，追加会让
    // 不属于本视图的壁纸混入网格。
    const replaceIn = (list: Wallpaper[]) => {
      const updated = [...list];
      for (const wp of found) {
        const idx = updated.findIndex((w) => w.id === wp.id);
        if (idx >= 0) updated[idx] = wp;
      }
      return updated;
    };
    // wallpapers 是全局基础缓存：旁路写入（后台扫描/抽帧）产生的缺失项
    // 必须追加，否则 Monitor 缩略图兜底时永远查不到。
    const upsertBase = (list: Wallpaper[]) => {
      const updated = [...list];
      for (const wp of found) {
        const idx = updated.findIndex((w) => w.id === wp.id);
        if (idx >= 0) updated[idx] = wp;
        else updated.push(wp);
      }
      return updated;
    };
    set((state) => ({
      wallpapers: upsertBase(state.wallpapers),
      viewWallpapers: replaceIn(state.viewWallpapers),
    }));
  },

  importWallpapers: async () => {
    const extensions = await get().fetchSupportedExtensions();
    if (extensions.length === 0) return EMPTY_IMPORT_RESULT;

    const selected = await open({
      multiple: true,
      filters: [
        {
          name: i18n.t("main.wallpaperFiles"),
          extensions,
        },
      ],
    });

    if (!selected || selected.length === 0) {
      return { ...EMPTY_IMPORT_RESULT, cancelled: true };
    }

    set({ loading: true });
    try {
      const paths = selected as string[];
      const imported = await importWallpaperFiles(paths);

      // 新壁纸是否命中当前智能夹由后端实时求值，视图与基础缓存
      // 统一由 invoke 的失效信号驱动 sync() 重取，这里不再自行刷新

      // 选择器已按扩展名过滤，正常不会出现 skipped；保留字段以统一形状
      return { imported: imported.length, skipped: 0, cancelled: false };
    } finally {
      set({ loading: false });
    }
  },

  /**
   * 按路径导入（Tauri 原生拖放），与点击导入共用后端 import_wallpapers。
   *
   * 后端 `prepare_wallpaper_files` 用 `std::fs::copy` 做文件级拷贝，进程内存
   * 占用与文件大小无关；数量也不设限——`import_batch` 已用 buffer_unordered
   * 按 CPU 核数限并发。前端仅按扩展名预筛，目的是给出「N 个文件格式不支持」
   * 的准确计数，真正的类型校验仍在后端 detect_file_type。
   */
  importByPaths: async (paths: string[]) => {
    const extensions = await get().fetchSupportedExtensions();
    const extensionSet = new Set(extensions);

    const matched: string[] = [];
    let skipped = 0;
    for (const p of paths) {
      const ext = p.split(".").pop()?.toLowerCase() ?? "";
      if (extensionSet.has(ext)) matched.push(p);
      else skipped += 1;
    }

    if (matched.length === 0) {
      return { imported: 0, skipped, cancelled: false };
    }

    try {
      set({ loading: true });
      const imported = await importWallpaperFiles(matched);

      return { imported: imported.length, skipped, cancelled: false };
    } finally {
      set({ loading: false });
    }
  },

  deleteWallpapers: async (ids: number[]) => {
    // 统一删除链路：任何来源的壁纸都先软删除进应用回收站；
    // 「彻底删除」时再按 is_external 分流（本地物理删 / 监听进系统回收站）。
    const count = await deleteWallpaperBatch(ids);
    console.log(`[Trash] ${count} wallpapers moved to trash`);
  },
}));
