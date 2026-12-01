import { lazy, Suspense, useCallback, useMemo, useState } from "react";
import {
  DndContext,
  DragOverlay,
  PointerSensor,
  closestCenter,
  useSensor,
  useSensors,
  type DragEndEvent,
} from "@dnd-kit/core";
import { SortableContext, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { FolderOpen, FolderSync, Heart, Plus, Sparkles, Star, Tags, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";

import { Separator } from "@/components/ui/separator";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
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
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { toast } from "@/components/ui/toast";
import { LIBRARY_VIEW_ID, TRASH_VIEW_ID } from "@/constants/views";
import {
  groupDragId,
  isGroupDragId,
  useSectionOrder,
  type SectionKind,
} from "./sidebar/useSectionOrder";
import { useCollectionStore, type Collection } from "@/stores/collectionStore";
import { useDialogStore } from "@/stores/dialogStore";
import { listWatchedFolders, removeWatchedFolder } from "@/api/watchedFolder";
import { memo, type FC } from "react";

import CollectionSection from "./sidebar/CollectionSection";
import SidebarNavItem from "./sidebar/SidebarNavItem";
import { usePersistedToggle } from "./sidebar/usePersistedToggle";
const SmartCollectionDialog = lazy(() => import("@/components/collection/SmartCollectionDialog"));
const TagCollectionDialog = lazy(() => import("@/components/collection/TagCollectionDialog"));

interface SidebarProps {
  activeId: number;
  onActiveIdChange: (id: number) => void;
}

const Sidebar: FC<SidebarProps> = memo(({ activeId, onActiveIdChange }) => {
  const { t } = useTranslation();
  const collections = useCollectionStore((s) => s.collections);
  const createCollection = useCollectionStore((s) => s.createCollection);
  const renameCollection = useCollectionStore((s) => s.renameCollection);
  const deleteCollection = useCollectionStore((s) => s.deleteCollection);

  // 新建/重命名 Dialog
  const [dialogMode, setDialogMode] = useState<"create" | "rename" | null>(null);
  const [dialogValue, setDialogValue] = useState("");
  const [dialogTarget, setDialogTarget] = useState<Collection | null>(null);
  const [dialogError, setDialogError] = useState("");

  // 删除确认
  const [deleteTarget, setDeleteTarget] = useState<Collection | null>(null);

  // 智能收藏夹规则对话框（创建 / 编辑）
  const [smartDialogOpen, setSmartDialogOpen] = useState(false);
  const [smartEditing, setSmartEditing] = useState<Collection | null>(null);

  // 手风琴折叠态放 localStorage（不进 DB、不与备份耦合）
  const [normalExpanded, toggleNormal] = usePersistedToggle("sidebar.normalExpanded");
  const [watchedExpanded, toggleWatched] = usePersistedToggle("sidebar.watchedExpanded");
  const [tagExpanded, toggleTag] = usePersistedToggle("sidebar.tagExpanded");
  const [tagDialogOpen, setTagDialogOpen] = useState(false);

  // 组级排序：只存 localStorage；id 前缀 group: 与组内 collection id 隔离
  const { order: sectionOrder, reorder: reorderSections } = useSectionOrder();
  const sensors = useSensors(useSensor(PointerSensor));
  const [activeSection, setActiveSection] = useState<SectionKind | null>(null);
  const sectionMeta = useMemo(
    () => ({
      normal: { Icon: Star, label: t("sidebar.collections") },
      watched: { Icon: FolderSync, label: t("watched.section") },
      tag: { Icon: Tags, label: t("tagCollection.section") },
    }),
    [t],
  );
  const handleGroupDragEnd = useCallback(
    (event: DragEndEvent) => {
      setActiveSection(null);
      const { active, over } = event;
      if (!over || !isGroupDragId(active.id) || !isGroupDragId(over.id) || active.id === over.id) {
        return;
      }
      const source = String(active.id).slice("group:".length) as SectionKind;
      const target = String(over.id).slice("group:".length) as SectionKind;
      const from = sectionOrder.indexOf(source);
      const to = sectionOrder.indexOf(target);
      if (from < 0 || to < 0) return;
      const next = [...sectionOrder];
      next.splice(to, 0, ...next.splice(from, 1));
      reorderSections(next);
    },
    [sectionOrder, reorderSections],
  );

  // 收藏夹列表由 App 的启动编排统一拉取；创建/删除/重命名后各自的 action
  // 仍会刷新，这里不再重复发起一次 getAll。

  // 打开新建 Dialog
  const openCreateDialog = useCallback(() => {
    setDialogMode("create");
    setDialogValue("");
    setDialogError("");
    setDialogTarget(null);
  }, []);

  // 打开重命名 Dialog
  const openRenameDialog = useCallback((collection: Collection) => {
    setDialogMode("rename");
    setDialogValue(collection.name);
    setDialogError("");
    setDialogTarget(collection);
  }, []);

  // 关闭 Dialog
  const closeDialog = useCallback(() => {
    setDialogMode(null);
    setDialogValue("");
    setDialogError("");
    setDialogTarget(null);
  }, []);

  // 确认 Dialog 操作
  const handleDialogConfirm = useCallback(async () => {
    const name = dialogValue.trim();
    if (!name) {
      setDialogError(t("sidebar.nameEmpty"));
      return;
    }

    if (dialogMode === "create") {
      await createCollection(name);
    } else if (dialogMode === "rename" && dialogTarget) {
      await renameCollection(dialogTarget.id, name);
    }

    closeDialog();
  }, [dialogMode, dialogValue, dialogTarget, createCollection, renameCollection, closeDialog, t]);

  // 删除确认：三种夹的后端语义不同，异常统一兜底并保证弹窗关闭
  const handleDelete = useCallback(async () => {
    if (!deleteTarget) return;
    const target = deleteTarget;
    try {
      if (activeId === target.id) {
        onActiveIdChange(LIBRARY_VIEW_ID);
      }
      if (target.kind === "tag") {
        await useCollectionStore.getState().deleteTagCollection(target.id);
      } else if (target.kind === "watched") {
        // 监听夹必须走「移除监听」级联清理 task / 源文件 / DB，
        // 直接 deleteCollection 会留下孤儿 task 与源文件。
        const folders = await listWatchedFolders();
        const folder = folders.find((f) => f.collection_id === target.id);
        if (!folder) {
          toast.error(t("watched.removeNotFound"));
          return;
        }
        await removeWatchedFolder(folder.id);
      } else {
        await deleteCollection(target.id);
      }
    } catch {
      // 三个删除入口都走 invoke，错误已由 invoke 层统一提示，这里只负责收尾
    } finally {
      setDeleteTarget(null);
    }
  }, [deleteTarget, activeId, onActiveIdChange, deleteCollection, t]);

  // 三组各自独立：内置夹置顶、普通夹一组、监听夹一组。
  // 两个 SortableCollectionList 各自持有 DndContext，天然禁止跨组拖拽。
  const builtin = collections.find((c) => c.is_builtin === 1);
  const normalCollections = collections.filter(
    (c) => c.is_builtin !== 1 && c.kind !== "watched" && c.kind !== "tag",
  );
  const watchedCollections = collections.filter((c) => c.kind === "watched");
  const tagCollections = collections.filter((c) => c.kind === "tag");

  const openCreateSmart = useCallback(() => {
    setSmartEditing(null);
    setSmartDialogOpen(true);
  }, []);

  const openEditSmart = useCallback((collection: Collection) => {
    setSmartEditing(collection);
    setSmartDialogOpen(true);
  }, []);

  const renderSection = useCallback(
    (kind: SectionKind) => {
      const common = {
        sectionKind: kind,
        activeId,
        onActiveIdChange,
        onEditSmart: openEditSmart,
        onRename: openRenameDialog,
        onDelete: setDeleteTarget,
      };
      if (kind === "normal") {
        return (
          <CollectionSection
            {...common}
            expanded={normalExpanded}
            onToggle={toggleNormal}
            label={t("sidebar.collections")}
            icon={Star}
            collections={normalCollections}
            addButton={
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button
                    variant="ghost"
                    size="icon"
                    className="size-6 text-muted-foreground hover:bg-primary-hover hover:text-foreground"
                  >
                    <Plus className="size-3" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-40">
                  <DropdownMenuItem onClick={openCreateDialog}>
                    <Star className="mr-2 size-3.5" />
                    {t("sidebar.newManualCollection")}
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={openCreateSmart}>
                    <Sparkles className="mr-2 size-3.5" />
                    {t("sidebar.newSmartCollection")}
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            }
          />
        );
      }
      if (kind === "watched") {
        return (
          <CollectionSection
            {...common}
            expanded={watchedExpanded}
            onToggle={toggleWatched}
            label={t("watched.section")}
            icon={FolderSync}
            collections={watchedCollections}
            onAdd={() => useDialogStore.getState().openWatchedFolders()}
          />
        );
      }
      return (
        <CollectionSection
          {...common}
          expanded={tagExpanded}
          onToggle={toggleTag}
          label={t("tagCollection.section")}
          icon={Tags}
          collections={tagCollections}
          onAdd={() => setTagDialogOpen(true)}
        />
      );
    },
    [
      activeId,
      onActiveIdChange,
      openEditSmart,
      openRenameDialog,
      normalCollections,
      watchedCollections,
      tagCollections,
      normalExpanded,
      toggleNormal,
      t,
      openCreateDialog,
      openCreateSmart,
      watchedExpanded,
      toggleWatched,
      tagExpanded,
      toggleTag,
    ],
  );
  return (
    <div className="flex h-full w-52 shrink-0 flex-col overflow-hidden border-r border-border/50">
      {/* 顶部固定：壁纸库 + My Favorites 单独置顶 */}
      <div className="shrink-0 p-1">
        <SidebarNavItem
          icon={FolderOpen}
          label={t("sidebar.allWallpapers")}
          active={activeId === LIBRARY_VIEW_ID}
          onClick={() => onActiveIdChange(LIBRARY_VIEW_ID)}
        />
        {builtin && (
          <SidebarNavItem
            icon={Heart}
            iconClassName="fill-[#ef4444] text-[#ef4444]"
            label={t("sidebar.builtinFavorites")}
            active={activeId === builtin.id}
            onClick={() => onActiveIdChange(builtin.id)}
          />
        )}
      </div>

      <Separator className="my-1" />

      {/* 中间可滚动：三组手风琴，组级顺序可拖拽（localStorage），组内各自排序 */}
      <DndContext
        sensors={sensors}
        collisionDetection={closestCenter}
        onDragStart={({ active }) => {
          if (isGroupDragId(active.id)) {
            setActiveSection(String(active.id).slice("group:".length) as SectionKind);
          }
        }}
        onDragCancel={() => setActiveSection(null)}
        onDragEnd={handleGroupDragEnd}
      >
        <SortableContext
          items={sectionOrder.map((kind) => groupDragId(kind))}
          strategy={verticalListSortingStrategy}
        >
          <div className="flex-1 overflow-y-auto p-1">
            {sectionOrder.map((kind, index) => (
              <div key={kind}>
                {renderSection(kind)}
                {index < sectionOrder.length - 1 && <Separator className="my-1" />}
              </div>
            ))}
          </div>
        </SortableContext>
        <DragOverlay dropAnimation={null}>
          {activeSection ? (
            <div className="flex items-center gap-1.5 rounded-md border border-primary/30 bg-primary-hover-deep px-3 py-1.5 text-xs font-medium uppercase tracking-wide fluent-shadow">
              {(() => {
                const { Icon, label } = sectionMeta[activeSection];
                return (
                  <>
                    <Icon className="size-3" />
                    <span className="truncate">{label}</span>
                  </>
                );
              })()}
            </div>
          ) : null}
        </DragOverlay>
      </DndContext>

      {/* 回收站置底，不随中间列表滚动 */}
      <div className="shrink-0 p-1">
        <SidebarNavItem
          icon={Trash2}
          label={t("sidebar.trash")}
          active={activeId === TRASH_VIEW_ID}
          onClick={() => onActiveIdChange(TRASH_VIEW_ID)}
        />
      </div>

      {/* 新建/重命名 Dialog */}
      <Dialog open={dialogMode !== null} onOpenChange={() => closeDialog()}>
        <DialogContent aria-describedby={undefined} className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>
              {dialogMode === "create" ? t("sidebar.newCollection") : t("sidebar.renameCollection")}
            </DialogTitle>
          </DialogHeader>
          <div className="py-2">
            <Input
              value={dialogValue}
              onChange={(e) => {
                setDialogValue(e.target.value);
                if (dialogError) setDialogError("");
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") handleDialogConfirm();
              }}
              placeholder={t("sidebar.enterName")}
              maxLength={32}
              autoFocus
            />
            <div className="mt-1.5 flex items-center justify-between">
              {dialogError ? <p className="text-sm text-destructive">{dialogError}</p> : <span />}
              <span className="text-xs text-muted-foreground">{dialogValue.length}/32</span>
            </div>
          </div>
          <DialogFooter>
            <Button variant="outline" onClick={closeDialog}>
              {t("sidebar.cancel")}
            </Button>
            <Button onClick={handleDialogConfirm}>{t("sidebar.confirm")}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* 删除确认 Dialog：三类收藏夹的删除语义不同，需差异化提示 */}
      <AlertDialog open={!!deleteTarget} onOpenChange={() => setDeleteTarget(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {deleteTarget?.kind === "watched"
                ? t("sidebar.deleteWatchedConfirmTitle")
                : deleteTarget?.kind === "tag"
                  ? t("sidebar.deleteTagConfirmTitle")
                  : t("sidebar.deleteConfirmTitle")}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {deleteTarget?.kind === "watched"
                ? t("sidebar.deleteWatchedConfirmDesc", { name: deleteTarget.name })
                : deleteTarget?.kind === "tag"
                  ? t("sidebar.deleteTagConfirmDesc", { name: deleteTarget.name })
                  : t("sidebar.deleteConfirmDesc", { name: deleteTarget?.name })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("sidebar.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={handleDelete}
              className="bg-destructive text-destructive-foreground hover:bg-destructive/90"
            >
              {t("sidebar.delete")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      {tagDialogOpen && (
        <Suspense fallback={null}>
          <TagCollectionDialog open={tagDialogOpen} onOpenChange={setTagDialogOpen} />
        </Suspense>
      )}

      {smartDialogOpen && (
        <Suspense fallback={null}>
          <SmartCollectionDialog
            open={smartDialogOpen}
            onOpenChange={setSmartDialogOpen}
            editing={smartEditing}
          />
        </Suspense>
      )}
    </div>
  );
});

Sidebar.displayName = "Sidebar";

export default Sidebar;
