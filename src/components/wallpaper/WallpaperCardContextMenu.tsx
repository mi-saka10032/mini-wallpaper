import {
  createContext,
  lazy,
  Suspense,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  FolderOpen,
  FolderPlus,
  Monitor,
  Star,
  Tag as TagIcon,
  Trash2,
  Unlink,
  Heart,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import type { Wallpaper } from "@/api/config";
import { getCollectionWallpapers } from "@/api/collection";
import { useCollectionStore } from "@/stores/collectionStore";
import { useMonitorConfigStore } from "@/stores/monitorConfigStore";
import { useFavoritesStore } from "@/stores/favoritesStore";
import { cn } from "@/lib/utils";
import { LIBRARY_VIEW_ID } from "@/constants/views";
const TagEditorDialog = lazy(() => import("@/components/tag/TagEditorDialog"));

// ============ Context 类型定义 ============

interface ContextMenuState {
  /** 打开右键菜单 */
  openContextMenu: (
    wallpaper: Wallpaper,
    event: React.MouseEvent,
    options: {
      activeId: number;
      isCollectionView: boolean;
      isWatchedCollection: boolean;
      onDelete: (id: number) => void;
      onAddToCollection: (wallpaperId: number, collectionId: number) => void;
    },
  ) => void;
}

const WallpaperCardContextMenuContext = createContext<ContextMenuState | null>(null);

/** Hook：获取全局右键菜单的 openContextMenu 方法 */
export function useWallpaperCardContextMenu() {
  const ctx = useContext(WallpaperCardContextMenuContext);
  if (!ctx) {
    throw new Error(
      "useWallpaperCardContextMenu must be used within WallpaperCardContextMenuProvider",
    );
  }
  return ctx;
}

// ============ 菜单项数据 ============

interface MenuOpenPayload {
  wallpaper: Wallpaper;
  position: { x: number; y: number };
  activeId: number;
  isCollectionView: boolean;
  isWatchedCollection: boolean;
  onDelete: (id: number) => void;
  onAddToCollection: (wallpaperId: number, collectionId: number) => void;
}

// ============ Provider 组件 ============

export const WallpaperCardContextMenuProvider: React.FC<{ children: React.ReactNode }> = ({
  children,
}) => {
  const [open, setOpen] = useState(false);
  const [payload, setPayload] = useState<MenuOpenPayload | null>(null);
  const [subMenu, setSubMenu] = useState<"setAs" | "addTo" | null>(null);

  // 单张标签编辑对话框状态
  const [tagDialogOpen, setTagDialogOpen] = useState(false);
  const [tagTargetId, setTagTargetId] = useState<number | null>(null);

  const menuRef = useRef<HTMLDivElement>(null);
  const subMenuRef = useRef<HTMLDivElement>(null);

  // 从 store 按需获取数据（P1 优化：仅在菜单打开时才消费）
  const collections = useCollectionStore((s) => s.collections);
  const manualCollections = useMemo(
    () => collections.filter((col) => col.kind === "manual"),
    [collections],
  );
  const configs = useMonitorConfigStore((s) => s.configs);
  const upsert = useMonitorConfigStore((s) => s.upsert);
  const favoriteIds = useFavoritesStore((s) => s.favoriteIds);
  const toggleFavorite = useFavoritesStore((s) => s.toggle);

  const activeConfigs = useMemo(() => configs.filter((c) => c.active), [configs]);

  // 规则驱动收藏夹（智能 / 标签）成员由 rule_json 实时求值，不在
  // collection_wallpapers 中物化。标签夹可通过摘掉标签实现「移除」，
  // 智能夹没有可复用的排除机制，因此仅对智能夹隐藏该项。
  const isSmartActive = useMemo(() => {
    if (!payload) return false;
    return collections.find((c) => c.id === payload.activeId)?.kind === "smart";
  }, [collections, payload]);

  const { t } = useTranslation();

  // 打开菜单
  const openContextMenu = useCallback(
    (
      wallpaper: Wallpaper,
      event: React.MouseEvent,
      options: {
        activeId: number;
        isCollectionView: boolean;
        isWatchedCollection: boolean;
        onDelete: (id: number) => void;
        onAddToCollection: (wallpaperId: number, collectionId: number) => void;
      },
    ) => {
      event.preventDefault();
      event.stopPropagation();
      setPayload({
        wallpaper,
        position: { x: event.clientX, y: event.clientY },
        activeId: options.activeId,
        isCollectionView: options.isCollectionView,
        isWatchedCollection: options.isWatchedCollection,
        onDelete: options.onDelete,
        onAddToCollection: options.onAddToCollection,
      });
      setSubMenu(null);
      setOpen(true);
    },
    [],
  );

  // 关闭菜单
  const closeMenu = useCallback(() => {
    setOpen(false);
    setSubMenu(null);
  }, []);

  // 点击外部关闭
  useEffect(() => {
    if (!open) return;

    const handleClickOutside = (e: MouseEvent) => {
      if (
        menuRef.current &&
        !menuRef.current.contains(e.target as Node) &&
        (!subMenuRef.current || !subMenuRef.current.contains(e.target as Node))
      ) {
        closeMenu();
      }
    };

    const handleScroll = () => closeMenu();
    const handleContextMenuOutside = (e: MouseEvent) => {
      // 如果右键点击在菜单外部，关闭当前菜单
      if (
        menuRef.current &&
        !menuRef.current.contains(e.target as Node) &&
        (!subMenuRef.current || !subMenuRef.current.contains(e.target as Node))
      ) {
        closeMenu();
      }
    };

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") closeMenu();
    };

    // 延迟绑定，避免当前右键事件立即触发关闭
    const timer = setTimeout(() => {
      document.addEventListener("mousedown", handleClickOutside);
      document.addEventListener("contextmenu", handleContextMenuOutside);
      document.addEventListener("scroll", handleScroll, true);
      document.addEventListener("keydown", handleKeyDown);
    }, 0);

    return () => {
      clearTimeout(timer);
      document.removeEventListener("mousedown", handleClickOutside);
      document.removeEventListener("contextmenu", handleContextMenuOutside);
      document.removeEventListener("scroll", handleScroll, true);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [open, closeMenu]);

  // 设置为壁纸：前端只描述「给哪个显示器设什么」，同步组扩散由后端裁决。
  // mirror/extend 下后端会单事务写全组并全量对齐配置，前端不再判断 isSyncMode。
  const handleSetAsWallpaper = useCallback(
    async (monitorId: string) => {
      if (!payload) return;
      const { wallpaper, activeId } = payload;
      const targetConfig = configs.find((c) => c.monitor_id === monitorId);
      const collectionId = activeId > LIBRARY_VIEW_ID ? activeId : null;

      if (activeId === LIBRARY_VIEW_ID) {
        if (!targetConfig?.collection_id) {
          await upsert({ monitorId, wallpaperId: wallpaper.id });
        } else {
          try {
            const wallpapersInCollection = await getCollectionWallpapers(
              targetConfig.collection_id,
            );
            const isInCollection = wallpapersInCollection.some((w) => w.id === wallpaper.id);
            if (isInCollection) {
              await upsert({ monitorId, wallpaperId: wallpaper.id });
            } else {
              await upsert({
                monitorId,
                wallpaperId: wallpaper.id,
                clearCollection: true,
                isEnabled: false,
              });
            }
          } catch {
            await upsert({
              monitorId,
              wallpaperId: wallpaper.id,
              clearCollection: true,
              isEnabled: false,
            });
          }
        }
      } else {
        if (!targetConfig?.collection_id || targetConfig.collection_id !== collectionId) {
          await upsert({ monitorId, wallpaperId: wallpaper.id, collectionId });
        } else {
          await upsert({ monitorId, wallpaperId: wallpaper.id });
        }
      }
      closeMenu();
    },
    [payload, configs, upsert, closeMenu],
  );

  // 切换收藏状态（红心 / 「我喜欢」）
  const handleToggleFavorite = useCallback(() => {
    if (!payload) return;
    toggleFavorite(payload.wallpaper.id).catch((e) =>
      console.error("[contextMenu.toggleFavorite]", e),
    );
    closeMenu();
  }, [payload, toggleFavorite, closeMenu]);

  // 打开单张标签编辑
  const handleEditTags = useCallback(() => {
    if (!payload) return;
    setTagTargetId(payload.wallpaper.id);
    setTagDialogOpen(true);
    closeMenu();
  }, [payload, closeMenu]);

  const handleRevealInFolder = useCallback(() => {
    if (!payload) return;
    revealItemInDir(payload.wallpaper.file_path).catch((e) =>
      console.error("[contextMenu.revealInFolder]", e),
    );
    closeMenu();
  }, [payload, closeMenu]);

  // 计算菜单位置：按实际渲染项数估算高度，避免贴底右击时估算偏小导致底部项被裁切。
  const menuStyle = useMemo((): React.CSSProperties => {
    if (!payload) return { display: "none" };
    const { x, y } = payload.position;
    const menuWidth = 200;
    const rowHeight = 32;
    const padding = 10;
    // 设置为壁纸 / 收藏 / 编辑标签 固定 3 项
    let itemCount = 3;
    // 添加到收藏夹：仅「全部壁纸」或监听夹（非收藏夹视图）显示
    if (!payload.isCollectionView || payload.isWatchedCollection) itemCount += 1;
    // 查看文件位置 / 删除（智能夹不显示移除项）
    itemCount += isSmartActive ? 1 : 2;
    const menuHeight = itemCount * rowHeight + padding;
    const viewportW = window.innerWidth;
    const viewportH = window.innerHeight;

    // 优先在鼠标右侧弹出
    let left = x + 2;
    let top = y;

    // 如果右侧空间不够，则在左侧弹出
    if (left + menuWidth > viewportW) {
      left = x - menuWidth - 2;
    }
    // 如果底部空间不够，向上偏移
    if (top + menuHeight > viewportH) {
      top = viewportH - menuHeight - 8;
    }
    if (top < 8) top = 8;

    return {
      position: "fixed",
      left: `${left}px`,
      top: `${top}px`,
      zIndex: 9999,
    };
  }, [payload, isSmartActive]);

  // 子菜单定位：以「被悬停的那一行」为锚点（而非整菜单顶边），
  // 并在挂载后实测行矩形，避免主菜单位入场动画缩放期间读到偏小的 rect。
  const [subMenuStyle, setSubMenuStyle] = useState<React.CSSProperties>({ display: "none" });
  const anchorRef = useRef<HTMLButtonElement | null>(null);

  useLayoutEffect(() => {
    const anchor = anchorRef.current;
    const menu = menuRef.current;
    if (!subMenu || !anchor || !menu) {
      setSubMenuStyle({ display: "none" });
      return;
    }

    const row = anchor.getBoundingClientRect();
    const menuRect = menu.getBoundingClientRect();
    const viewportW = window.innerWidth;
    const viewportH = window.innerHeight;
    const subWidth = 220;
    // 实测子菜单高度（首帧为 0 时退回保守估计）
    const subHeight = subMenuRef.current?.getBoundingClientRect().height || 160;

    // 优先贴在主菜单右侧，与悬停行顶边对齐
    let left = menuRect.right + 2;
    let top = row.top;

    if (left + subWidth > viewportW) {
      left = menuRect.left - subWidth - 2;
    }
    if (top + subHeight > viewportH) {
      top = viewportH - subHeight - 8;
    }
    if (top < 8) top = 8;

    setSubMenuStyle({
      position: "fixed",
      left: `${left}px`,
      top: `${top}px`,
      zIndex: 10000,
    });
  }, [subMenu, payload]);

  const contextValue = useMemo(() => ({ openContextMenu }), [openContextMenu]);

  return (
    <WallpaperCardContextMenuContext.Provider value={contextValue}>
      {children}

      {/* 全局单例右键菜单 */}
      {open && payload && (
        <>
          {/* 主菜单 */}
          <div
            ref={menuRef}
            style={menuStyle}
            className="min-w-[10rem] overflow-hidden rounded-md border bg-popover p-1 text-popover-foreground shadow-md animate-in fade-in-0 zoom-in-95"
          >
            {/* 设置为壁纸 */}
            <button
              ref={subMenu === "setAs" ? anchorRef : null}
              type="button"
              className={cn(
                "relative flex w-full cursor-default items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-none select-none",
                "hover:bg-accent hover:text-accent-foreground",
                activeConfigs.length === 0 && "pointer-events-none opacity-50",
              )}
              onMouseEnter={() => setSubMenu("setAs")}
            >
              <Monitor className="size-4 text-muted-foreground" />
              {t("main.setAs")}
              <span className="ml-auto text-muted-foreground">›</span>
            </button>

            {/* 收藏 / 取消收藏（内置「我喜欢」） */}
            <button
              type="button"
              className={cn(
                "relative flex w-full cursor-default items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-none select-none",
                "hover:bg-accent hover:text-accent-foreground",
              )}
              onMouseEnter={() => setSubMenu(null)}
              onClick={handleToggleFavorite}
            >
              <Heart
                className={cn(
                  "size-4",
                  favoriteIds.has(payload.wallpaper.id)
                    ? "fill-red-500 text-red-500"
                    : "text-muted-foreground",
                )}
              />
              {favoriteIds.has(payload.wallpaper.id) ? t("main.unfavorite") : t("main.favorite")}
            </button>

            {/* 编辑标签（单张，覆盖式） */}
            <button
              type="button"
              className={cn(
                "relative flex w-full cursor-default items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-none select-none",
                "hover:bg-accent hover:text-accent-foreground",
              )}
              onMouseEnter={() => setSubMenu(null)}
              onClick={handleEditTags}
            >
              <TagIcon className="size-4 text-muted-foreground" />
              {t("tags.editTitle")}
            </button>

            {/* 添加到收藏夹（仅全部壁纸视图） */}
            {(!payload.isCollectionView || payload.isWatchedCollection) && (
              <button
                ref={subMenu === "addTo" ? anchorRef : null}
                type="button"
                className={cn(
                  "relative flex w-full cursor-default items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-none select-none",
                  "hover:bg-accent hover:text-accent-foreground",
                  manualCollections.length === 0 && "pointer-events-none opacity-50",
                )}
                onMouseEnter={() => setSubMenu("addTo")}
              >
                <FolderPlus className="size-4 text-muted-foreground" />
                {t("main.addTo")}
                <span className="ml-auto text-muted-foreground">›</span>
              </button>
            )}

            <button
              type="button"
              className={cn(
                "relative flex w-full cursor-default items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-none select-none",
                "hover:bg-accent hover:text-accent-foreground",
              )}
              onMouseEnter={() => setSubMenu(null)}
              onClick={handleRevealInFolder}
            >
              <FolderOpen className="size-4 text-muted-foreground" />
              {t("main.revealInFolder")}
            </button>

            {/* 删除/移除：智能夹没有可移除的关联行，隐藏该项（标签夹走摘标签） */}
            {!isSmartActive && (
              <button
                type="button"
                className={cn(
                  "relative flex w-full cursor-default items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-none select-none",
                  "hover:bg-accent hover:text-accent-foreground",
                  (payload.isWatchedCollection || !payload.isCollectionView) &&
                    "text-destructive hover:bg-destructive/10 hover:text-destructive",
                )}
                onMouseEnter={() => setSubMenu(null)}
                onClick={() => {
                  payload.onDelete(payload.wallpaper.id);
                  closeMenu();
                }}
              >
                {payload.isWatchedCollection ? (
                  <>
                    <Trash2 className="size-4" />
                    {t("watched.moveToTrash")}
                  </>
                ) : payload.isCollectionView ? (
                  <>
                    <Unlink className="size-4 text-muted-foreground" />
                    {t("main.removeFromCollection")}
                  </>
                ) : (
                  <>
                    <Trash2 className="size-4" />
                    {t("main.delete")}
                  </>
                )}
              </button>
            )}
          </div>

          {/* 子菜单：设置为壁纸 */}
          {subMenu === "setAs" && (
            <div
              ref={subMenuRef}
              style={subMenuStyle}
              className="min-w-[10rem] max-w-[16rem] overflow-hidden rounded-md border bg-popover p-1 text-popover-foreground shadow-md animate-in fade-in-0 zoom-in-95"
            >
              {activeConfigs.map((config) => {
                const isCurrent = config.wallpaper_id === payload.wallpaper.id;
                return (
                  <button
                    key={config.monitor_id}
                    type="button"
                    disabled={isCurrent}
                    className={cn(
                      "relative flex w-full cursor-default items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-none select-none",
                      "hover:bg-accent hover:text-accent-foreground",
                      isCurrent && "pointer-events-none opacity-50",
                    )}
                    onClick={() => !isCurrent && handleSetAsWallpaper(config.monitor_id)}
                  >
                    <Monitor className="size-4 shrink-0 text-muted-foreground" />
                    <span className="max-w-40 truncate">
                      {t("main.wallpaperOf", { name: config.monitor_id })}
                    </span>
                    {isCurrent && (
                      <span className="ml-auto pl-2 text-xs text-muted-foreground">
                        {t("main.currentWallpaper")}
                      </span>
                    )}
                  </button>
                );
              })}
            </div>
          )}

          {/* 子菜单：添加到收藏夹（监听夹同样可加入手动收藏夹） */}
          {subMenu === "addTo" && (!payload.isCollectionView || payload.isWatchedCollection) && (
            <div
              ref={subMenuRef}
              style={subMenuStyle}
              className="min-w-[10rem] max-w-[14rem] overflow-hidden rounded-md border bg-popover p-1 text-popover-foreground shadow-md animate-in fade-in-0 zoom-in-95"
            >
              {manualCollections.map((col) => (
                <button
                  key={col.id}
                  type="button"
                  className="relative flex w-full cursor-default items-center gap-2 rounded-sm px-2 py-1.5 text-sm outline-none select-none hover:bg-accent hover:text-accent-foreground"
                  title={col.name}
                  onClick={() => {
                    payload.onAddToCollection(payload.wallpaper.id, col.id);
                    closeMenu();
                  }}
                >
                  <Star className="size-4 shrink-0 text-muted-foreground" />
                  <span className="max-w-32 truncate">{col.name}</span>
                </button>
              ))}
            </div>
          )}
        </>
      )}

      {/* 单张标签编辑对话框（全局单例） */}
      {tagTargetId != null && (
        <Suspense fallback={null}>
          <TagEditorDialog
            open={tagDialogOpen}
            onOpenChange={(v) => {
              setTagDialogOpen(v);
              if (!v) setTagTargetId(null);
            }}
            mode="single"
            wallpaperIds={[tagTargetId]}
          />
        </Suspense>
      )}
    </WallpaperCardContextMenuContext.Provider>
  );
};
