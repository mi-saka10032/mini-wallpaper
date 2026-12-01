import type { Wallpaper } from "@/api/config";
import { getTags } from "@/api/tag";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import DropOverlay from "@/components/wallpaper/DropOverlay";
import VirtualGrid from "@/components/wallpaper/VirtualGrid";
import { WallpaperCard } from "@/components/wallpaper/WallpaperCard";
import { WallpaperCardContextMenuProvider } from "@/components/wallpaper/WallpaperCardContextMenu";
import { LIBRARY_VIEW_ID } from "@/constants/views";
import { useDropImport } from "@/hooks/useDropImport";
import { useImportFeedback } from "@/hooks/useImportFeedback";
import { useManageMode } from "@/hooks/useManageMode";
import { useSortMode } from "@/hooks/useSortMode";
import { useWallpaperSearch } from "@/hooks/useWallpaperSearch";
import { cn } from "@/lib/utils";
import { useCollectionStore } from "@/stores/collectionStore";
import { usePreviewStore } from "@/stores/previewStore";
import { usePubSubStore } from "@/stores/pubsubStore";
import { useWallpaperStore } from "@/stores/wallpaperStore";
import { ImagePlus, Search } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import ManageToolbar from "./ManageToolbar";
import NormalToolbar from "./NormalToolbar";
import SortToolbar from "./SortToolbar";
import StatusBar from "./StatusBar";

// 排序网格组件懒加载（包含 @dnd-kit 依赖）
const SortableGrid = lazy(() => import("@/components/wallpaper/SortableGrid"));
const TagEditorDialog = lazy(() => import("@/components/tag/TagEditorDialog"));
const SmartCollectionDialog = lazy(() => import("@/components/collection/SmartCollectionDialog"));

interface MainContentProps {
  className?: string;
  onManageModeChange?: (active: boolean) => void;
}

const MainContent: React.FC<MainContentProps> = ({ className, onManageModeChange }) => {
  const { t } = useTranslation();

  // 视图数据直接取自 store，不再由 App 自上而下灌入：
  // activeId 变化时 store 内部已完成拉取（含竞态守卫），这里只消费结果。
  const activeId = useWallpaperStore((s) => s.activeId);
  const wallpapers = useWallpaperStore((s) => s.viewWallpapers);

  const isCollectionView = activeId > 0;
  const collectionId = isCollectionView ? activeId : null;
  const isEmpty = wallpapers.length === 0;

  // 智能收藏夹成员由规则实时求值，不物化到 collection_wallpapers，
  // 因此手动拖拽排序无落库目标（reorder 会静默失败），需屏蔽排序入口；
  // 其「管理」入口也不再进入壁纸管理模式，而是直接编辑规则（见 smartDialogOpen）。
  const collections = useCollectionStore((s) => s.collections);
  const activeCollection = useMemo(
    () => (isCollectionView ? (collections.find((c) => c.id === activeId) ?? null) : null),
    [isCollectionView, collections, activeId],
  );
  const isSmartCollection = activeCollection?.kind === "smart";
  const isWatchedCollection = activeCollection?.kind === "watched";
  const isTagCollection = activeCollection?.kind === "tag";
  // 标签夹与智能夹一样按规则实时求值，不物化成员 → 屏蔽手动排序 / 添加壁纸
  const isRuleDriven = isSmartCollection || isTagCollection;

  // 规则夹的规则是否为空（无任何条件）：在渲染期外解析一次，避免 JSX 内重复 JSON.parse。
  const hasEmptyRule = useMemo(() => {
    if (!isRuleDriven || !activeCollection?.rule_json) return false;
    try {
      return (JSON.parse(activeCollection.rule_json).rules ?? []).length === 0;
    } catch {
      return false;
    }
  }, [isRuleDriven, activeCollection?.rule_json]);

  // 标签夹与 tag 严格 1:1，规则固定为「tag includes_any [tagId]」；
  // 移除成员时复用标签链路（untagWallpapers），无需物化关联行。
  const tagId = useMemo(() => {
    if (!isTagCollection || !activeCollection?.rule_json) return null;
    try {
      const rules = JSON.parse(activeCollection.rule_json).rules ?? [];
      const tagRule = rules.find((r: { field?: string }) => r.field === "tag");
      const first = tagRule?.value?.[0];
      return typeof first === "number" ? first : null;
    } catch {
      return null;
    }
  }, [isTagCollection, activeCollection?.rule_json]);

  // 标签夹改名只改 collection.name，不同步改 tag.name；
  // 左上角标签展示始终按 tagId 查真实 tag 名称，并在标签或收藏夹变更后静默同步。
  const viewVersion = usePubSubStore((s) => s.viewVersion);
  const collectionsVersion = usePubSubStore((s) => s.collectionsVersion);
  const [tagNameMap, setTagNameMap] = useState<Map<number, string>>(() => new Map());

  useEffect(() => {
    if (!isTagCollection || tagId === null) return;
    let cancelled = false;
    void getTags()
      .then((tags) => {
        if (cancelled) return;
        setTagNameMap((prev) => {
          if (prev.size === tags.length && tags.every((tag) => prev.get(tag.id) === tag.name)) {
            return prev;
          }
          return new Map(tags.map((tag) => [tag.id, tag.name]));
        });
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [isTagCollection, tagId, viewVersion, collectionsVersion]);

  const tagName = tagId !== null ? tagNameMap.get(tagId) : undefined;

  // ===== 独立 hooks 组合 =====
  const manage = useManageMode({
    isCollectionView,
    collectionId,
    isWatchedCollection,
    isTagCollection,
    tagId,
    onManageModeChange,
  });

  const sort = useSortMode({
    wallpapers,
    collectionId,
    onManageModeChange,
  });

  const search = useWallpaperSearch({ activeId });

  // 批量标签编辑对话框
  const [tagDialogOpen, setTagDialogOpen] = useState(false);

  // 智能收藏夹规则编辑对话框（替代智能收藏夹下的壁纸管理模式）
  const [smartDialogOpen, setSmartDialogOpen] = useState(false);

  // ===== 进入/退出模式时联动搜索重置 =====
  const enterManageMode = useCallback(() => {
    manage.enterManageMode();
    search.resetManageSearch();
    search.resetNormalSearch();
  }, [manage.enterManageMode, search.resetManageSearch, search.resetNormalSearch]);

  const exitManageMode = useCallback(async () => {
    const exited = await manage.exitManageMode();
    if (exited) search.resetManageSearch();
  }, [manage.exitManageMode, search.resetManageSearch]);

  const enterSortMode = useCallback(() => {
    sort.enterSortMode();
    search.resetNormalSearch();
  }, [sort.enterSortMode, search.resetNormalSearch]);

  // ===== displayWallpapers 计算（组件层交叉逻辑） =====
  const displayWallpapers = useMemo(() => {
    // 排序模式：使用 localOrder
    if (sort.sortMode && sort.localOrder) {
      return sort.localOrder;
    }
    // 管理模式：过滤 pending + 搜索排序
    if (manage.manageMode) {
      let source = wallpapers;
      if (isCollectionView && manage.pendingRemovals.length > 0) {
        source = source.filter((w) => !manage.pendingRemovals.includes(w.id));
      }
      if (!isCollectionView && manage.pendingDeletions.length > 0) {
        source = source.filter((w) => !manage.pendingDeletions.includes(w.id));
      }
      return search.getFilteredWallpapers(source);
    }
    // 常态模式：normalKeyword 过滤
    return search.getNormalFilteredWallpapers(wallpapers);
  }, [
    sort.sortMode,
    sort.localOrder,
    manage.manageMode,
    manage.pendingRemovals,
    manage.pendingDeletions,
    wallpapers,
    isCollectionView,
    search.getFilteredWallpapers,
    search.getNormalFilteredWallpapers,
  ]);

  const wallpaperIds = useMemo(() => displayWallpapers.map((w) => w.id), [displayWallpapers]);

  // 用 ref 持有网格「实际展示」的列表：点击时按 id 在该列表里定位，
  // 保证灯箱播放列表与用户看到的网格口径一致（含关键词过滤 / 排序）。
  const displayRef = useRef(displayWallpapers);
  displayRef.current = displayWallpapers;

  // 视图数据刷新后同步给灯箱，驱动「锚点 id 消失」的重定位；
  // syncList 内部只在预览打开期间生效，关闭时是空操作。
  useEffect(() => {
    usePreviewStore.getState().syncList(displayWallpapers);
  }, [displayWallpapers]);

  // ===== 稳定的单个删除回调（避免内联函数导致 WallpaperCard memo 失效） =====
  const handleSingleDelete = useCallback(
    (id: number) => manage.handleDeleteRequest([id]),
    [manage.handleDeleteRequest],
  );

  // ===== 卡片点击 =====
  const handleCardClick = useCallback(
    (wp: Wallpaper, _index: number, _e: React.MouseEvent) => {
      if (sort.sortMode) return;
      if (manage.manageMode) {
        manage.toggleSelect(wp.id);
      } else {
        const list = displayRef.current;
        const realIndex = list.findIndex((w) => w.id === wp.id);
        usePreviewStore.getState().open(list, realIndex !== -1 ? realIndex : _index);
      }
    },
    [sort.sortMode, manage.manageMode, manage.toggleSelect],
  );

  // ===== 拖拽导入（H5 drag）=====
  // 白名单：只有「全部壁纸」栏允许导入。收藏夹 / 设置面板 / 回收站等视图一律禁用，
  // 用 activeId === LIBRARY_VIEW_ID 而非「排除收藏夹」，新增特殊视图时默认不开放导入。
  const dropEnabled =
    activeId === LIBRARY_VIEW_ID && !manage.manageMode && !sort.sortMode && !search.loading;

  // 原生拖放反馈（批量导入时 success 里的数量是唯一的进度参照）
  const { notify: notifyImport, notifyError } = useImportFeedback();

  // Tauri 原生拖放：拿到路径，走与「点击导入」相同的后端链路
  const handleDropImportPaths = useCallback(
    async (paths: string[]) => {
      try {
        notifyImport(await useWallpaperStore.getState().importByPaths(paths));
      } catch (e) {
        notifyError(e);
      }
    },
    [notifyImport, notifyError],
  );

  const { isDragOver, dragHandlers } = useDropImport({
    enabled: dropEnabled,
    onImportPaths: handleDropImportPaths,
  });

  // 排序模式下的网格内容（懒加载 SortableGrid，包含 @dnd-kit）
  const sortableGridContent = (
    <Suspense fallback={null}>
      <SortableGrid
        wallpapers={displayWallpapers}
        wallpaperIds={wallpaperIds}
        activeId={activeId}
        manageMode={manage.manageMode}
        selectedIds={manage.selectedIds}
        isCollectionView={isCollectionView}
        isWatchedCollection={isWatchedCollection}
        onDragEnd={sort.handleDragEnd}
        onClick={handleCardClick}
        onDelete={handleSingleDelete}
        onAddToCollection={manage.handleAddToCollection}
      />
    </Suspense>
  );

  // 非排序模式下的网格内容（支持虚拟滚动）
  const virtualGridContent = (
    <VirtualGrid
      items={displayWallpapers}
      getKey={(wp) => wp.id}
      className="h-full p-4"
      resetKey={activeId}
      forceDisable={false}
      renderItem={(wp, index) => (
        <WallpaperCard
          wallpaper={wp}
          index={index}
          activeId={activeId}
          manageMode={manage.manageMode}
          selected={manage.selectedIds.has(wp.id)}
          isCollectionView={isCollectionView}
          isWatchedCollection={isWatchedCollection}
          onClick={handleCardClick}
          onDelete={handleSingleDelete}
          onAddToCollection={manage.handleAddToCollection}
        />
      )}
    />
  );

  return (
    <WallpaperCardContextMenuProvider>
      <div className={cn("flex flex-1 flex-col overflow-hidden", className)}>
        {/* 操作栏 */}
        <div className="flex h-10 shrink-0 items-center gap-2 border-b border-border/50 px-4">
          {sort.sortMode ? (
            <SortToolbar
              orderDirty={sort.orderDirty}
              onCancel={sort.cancelSortMode}
              onSave={sort.exitSortMode}
            />
          ) : manage.manageMode ? (
            <ManageToolbar
              selectedCount={manage.selectedIds.size}
              keyword={search.keyword}
              sortField={search.sortField}
              sortOrder={search.sortOrder}
              isCollectionView={isCollectionView}
              pendingRemovalsCount={manage.pendingRemovals.length}
              pendingDeletionsCount={manage.pendingDeletions.length}
              onSelectAll={() => manage.selectAll(displayWallpapers)}
              onClearSelection={manage.clearSelection}
              onKeywordChange={search.setKeyword}
              onSortFieldChange={search.setSortField}
              onSortOrderToggle={() =>
                search.setSortOrder(search.sortOrder === "asc" ? "desc" : "asc")
              }
              onDeleteSelected={() => manage.handleDeleteRequest(Array.from(manage.selectedIds))}
              onManageTags={() => setTagDialogOpen(true)}
              onCancel={manage.cancelManageMode}
              onDone={exitManageMode}
              submitting={manage.submitting}
            />
          ) : (
            <NormalToolbar
              isCollectionView={isCollectionView}
              isRuleDriven={isRuleDriven}
              isWatchedCollection={isWatchedCollection}
              isTagCollection={isTagCollection}
              tagName={tagName}
              isEmpty={isEmpty}
              searchExpanded={search.searchExpanded}
              normalKeyword={search.normalKeyword}
              collectionId={collectionId}
              collectionWallpapers={wallpapers}
              onRefresh={() => useWallpaperStore.getState().fetchWallpapers()}
              onSync={() => void useWallpaperStore.getState().refreshView()}
              onSearchExpand={() => search.setSearchExpanded(true)}
              onSearchCollapse={() => search.setSearchExpanded(false)}
              onNormalKeywordChange={search.setNormalKeyword}
              onEnterSortMode={enterSortMode}
              onEnterManageMode={enterManageMode}
              onEditSmartRule={() => setSmartDialogOpen(true)}
              onPickerConfirm={() => search.resetNormalSearch()}
            />
          )}
        </div>
        {/* 内容区。导入期间刻意不替换网格：VirtualGrid 一旦卸载，内部滚动容器
            的 scrollTop 会随 DOM 一起销毁，重新挂载后回顶；全屏蒙层由 App 叠加。 */}
        <div
          className={cn(
            "relative min-h-0 flex-1",
            isEmpty || displayWallpapers.length === 0 || sort.isDragEnabled
              ? "overflow-y-auto p-4"
              : "overflow-hidden",
          )}
          {...dragHandlers}
        >
          {hasEmptyRule ? (
            <div className="flex h-full items-center justify-center">
              <p className="text-sm text-muted-foreground">{t("tagCollection.emptyRule")}</p>
            </div>
          ) : isEmpty ? (
            <div className="flex h-full items-center justify-center">
              <div className="flex flex-col items-center gap-3 text-foreground/40">
                <ImagePlus className="size-12" strokeWidth={1} />
                <p className="text-sm">
                  {isWatchedCollection
                    ? t("main.emptyWatched")
                    : isSmartCollection
                      ? t("main.emptySmart")
                      : isTagCollection
                        ? t("main.emptyTag")
                        : isCollectionView
                          ? t("main.emptyCollection")
                          : t("main.emptyAll")}
                </p>
              </div>
            </div>
          ) : displayWallpapers.length === 0 ? (
            <div className="flex h-full items-center justify-center">
              <div className="flex flex-col items-center gap-3 text-foreground/40">
                <Search className="size-10" strokeWidth={1} />
                <p className="text-sm">{t("grid.noResults")}</p>
              </div>
            </div>
          ) : sort.isDragEnabled ? (
            sortableGridContent
          ) : (
            virtualGridContent
          )}

          {/* 拖拽导入蒙层（仅启用时根据 isDragOver 显示） */}
          {dropEnabled && <DropOverlay visible={isDragOver} />}
        </div>
        {/* 底部状态栏 */}
        <StatusBar
          manageMode={manage.manageMode}
          sortMode={sort.sortMode}
          selectedCount={manage.selectedIds.size}
          displayCount={displayWallpapers.length}
          totalCount={wallpapers.length}
          keyword={search.keyword}
          normalKeyword={search.normalKeyword}
          pendingRemovalsCount={manage.pendingRemovals.length}
          pendingDeletionsCount={manage.pendingDeletions.length}
        />
        {/* 删除确认：监听夹走软删除，语义为「移入回收站」而非「从收藏夹移除」 */}
        <AlertDialog open={manage.deleteDialogOpen} onOpenChange={manage.setDeleteDialogOpen}>
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>
                {isWatchedCollection
                  ? t("main.deleteConfirmTitle")
                  : isCollectionView
                    ? t("main.removeConfirmTitle")
                    : t("main.deleteConfirmTitle")}
              </AlertDialogTitle>
              <AlertDialogDescription>
                {isWatchedCollection
                  ? t("main.deleteConfirmDesc", { count: manage.pendingDeleteIds.length })
                  : isCollectionView
                    ? t("main.removeConfirmDesc", { count: manage.pendingDeleteIds.length })
                    : t("main.deleteConfirmDesc", { count: manage.pendingDeleteIds.length })}
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel disabled={manage.submitting}>{t("main.cancel")}</AlertDialogCancel>
              <AlertDialogAction
                disabled={manage.submitting}
                onClick={(event) => {
                  event.preventDefault();
                  void manage.handleDeleteConfirm().catch(() => {});
                }}
                className={
                  isCollectionView && !isWatchedCollection
                    ? ""
                    : "bg-destructive text-destructive-foreground hover:bg-destructive/90"
                }
              >
                {isWatchedCollection
                  ? t("watched.moveToTrash")
                  : isCollectionView
                    ? t("main.remove")
                    : t("main.delete")}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
        {tagDialogOpen && (
          <Suspense fallback={null}>
            <TagEditorDialog
              open={tagDialogOpen}
              onOpenChange={setTagDialogOpen}
              mode="batch"
              wallpaperIds={Array.from(manage.selectedIds)}
            />
          </Suspense>
        )}
        {isSmartCollection && smartDialogOpen && (
          <Suspense fallback={null}>
            <SmartCollectionDialog
              open={smartDialogOpen}
              onOpenChange={setSmartDialogOpen}
              editing={activeCollection}
            />
          </Suspense>
        )}
      </div>
    </WallpaperCardContextMenuProvider>
  );
};

export default MainContent;
