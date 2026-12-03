import { startTransition, useCallback, useEffect, useOptimistic, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { FolderPlus, RefreshCw, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";

import { Button } from "@/components/ui/button";
import PopConfirm from "@/components/ui/pop-confirm";
import { Separator } from "@/components/ui/separator";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { toast } from "@/components/ui/toast";
import { formatInterval } from "@/hooks/useMonitorConfig";
import { cn } from "@/lib/utils";
import {
  addWatchedFolder,
  listWatchedFolders,
  removeWatchedFolder,
  setWatchedEnabled,
  setWatchedInterval,
  syncWatchedFolder,
  WATCHED_PATH_INVALID,
} from "@/api/watchedFolder";
import type { AddWatchedFolderResult, WatchedFolderView } from "@/api/config";
import { useWallpaperStore } from "@/stores/wallpaperStore";

interface WatchedFoldersDialogProps {
  /** 新增成功后关闭本弹窗，由外层打开独立的名称确认弹窗 */
  onAdded: (result: AddWatchedFolderResult, elapsedMs: number) => void;
  onClose: () => void;
  /** 首次入库期间开启全局遮罩 */
  setImporting: (value: boolean) => void;
}

/** 扫描周期候选（毫秒）；展示文案复用全局时间格式，随界面语言变化 */
const INTERVAL_OPTIONS = [60_000, 180_000, 300_000, 600_000, 1_800_000, 3_600_000] as const;

const WatchedFoldersDialog: React.FC<WatchedFoldersDialogProps> = ({
  onAdded,
  onClose,
  setImporting,
}) => {
  const { t } = useTranslation();
  const [folders, setFolders] = useState<WatchedFolderView[]>([]);
  const [busy, setBusy] = useState(false);
  // 乐观值：switch / select 立刻反映用户操作，DB 写入和 refresh 在后台完成。
  const [optimisticFolders, applyOptimistic] = useOptimistic(
    folders,
    (state, patch: { id: number; enabled?: boolean; scan_interval_ms?: number }) =>
      state.map((f) => (f.id === patch.id ? { ...f, ...patch } : f)),
  );
  const noticeItems = t("watched.noticeItems", { returnObjects: true }) as string[];

  const refresh = useCallback(async () => {
    try {
      setFolders(await listWatchedFolders());
    } catch (e) {
      console.error("[Watched] list failed", e);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const handleAdd = useCallback(async () => {
    const selected = await openDialog({ directory: true, multiple: false });
    if (typeof selected !== "string") return;
    setBusy(true);
    setImporting(true);
    const started = performance.now();
    try {
      const result = await addWatchedFolder(selected);
      const elapsedMs = performance.now() - started;
      // 先关弹窗，再让外层弹独立的名称确认弹窗：
      // 两个 Dialog 不在同一层级，避免遮罩叠加导致点击穿透。
      onClose();
      onAdded(result, elapsedMs);
    } catch {
      // invoke() 已自动 toast，这里不再重复提示
    } finally {
      setImporting(false);
      setBusy(false);
    }
  }, [onAdded, onClose, setImporting]);

  const handleRescan = useCallback(
    async (folder: WatchedFolderView) => {
      if (folder.collection_id === null) return;
      setBusy(true);
      try {
        const report = await syncWatchedFolder(folder.collection_id);
        toast.success(t("watched.rescanDone", { count: report.added }));
        if (report.added > 0 || report.updated > 0 || report.removed > 0) {
          const store = useWallpaperStore.getState();
          // 同步全局基础缓存，否则 Monitor 缩略图 / 全部文件网格看不到新图。
          await store.fetchWallpapers();
          // 若当前正看这个监听夹，网格也要跟着刷新（弹窗是模态，遮罩被挡住）。
          if (store.activeId === folder.collection_id) {
            await store.refreshView();
          }
        }
        await refresh();
      } catch (e) {
        const message = String(e);
        toast.error(message.includes(WATCHED_PATH_INVALID) ? t("watched.pathInvalid") : message);
        await refresh();
      } finally {
        setBusy(false);
      }
    },
    [refresh, t],
  );

  const handleRemove = useCallback(
    async (folder: WatchedFolderView) => {
      setBusy(true);
      try {
        await removeWatchedFolder(folder.id);
        await refresh();
      } catch {
        // invoke() 已自动 toast，这里不再重复提示
      } finally {
        setBusy(false);
      }
    },
    [refresh],
  );

  const handleToggle = useCallback(
    async (folder: WatchedFolderView, enabled: boolean) => {
      setBusy(true);
      startTransition(async () => {
        applyOptimistic({ id: folder.id, enabled });
        try {
          await setWatchedEnabled({ id: folder.id, enabled });
          await refresh();
        } catch {
          // invoke() 已自动 toast，这里不再重复提示
          await refresh();
        } finally {
          setBusy(false);
        }
      });
    },
    [refresh, applyOptimistic],
  );

  const handleInterval = useCallback(
    async (folder: WatchedFolderView, ms: number) => {
      setBusy(true);
      startTransition(async () => {
        applyOptimistic({ id: folder.id, scan_interval_ms: ms });
        try {
          await setWatchedInterval({ id: folder.id, intervalMs: ms });
          await refresh();
        } catch {
          // invoke() 已自动 toast，这里不再重复提示
          await refresh();
        } finally {
          setBusy(false);
        }
      });
    },
    [refresh, applyOptimistic],
  );

  return (
    <DialogContent className="flex max-h-[85vh] flex-col sm:max-w-2xl">
      <DialogHeader>
        <DialogTitle>{t("watched.title")}</DialogTitle>
        <DialogDescription asChild>
          <ul className="list-disc space-y-1 pl-4 text-left text-sm text-muted-foreground">
            {noticeItems.map((item) => (
              <li key={item}>{item}</li>
            ))}
          </ul>
        </DialogDescription>
      </DialogHeader>

      {/* 固定最大高度并开启滚动，目录再多也不会把弹窗撑出屏幕 */}
      <div className="min-h-[80px] max-h-[360px] flex-1 space-y-2 overflow-y-auto pr-1">
        {optimisticFolders.length === 0 && (
          <p className="py-6 text-center text-sm text-muted-foreground">{t("watched.empty")}</p>
        )}
        {optimisticFolders.map((folder) => (
          <div key={folder.id} className="rounded-md border border-border/50 p-2.5 text-sm">
            <div className="flex items-center gap-2">
              <span
                className={cn(
                  "shrink-0 rounded px-1.5 py-0.5 text-xs",
                  folder.valid === 1
                    ? "bg-primary/10 text-primary"
                    : "bg-destructive/10 text-destructive",
                )}
              >
                {folder.valid === 1 ? t("watched.valid") : t("watched.invalid")}
              </span>
              <span className="min-w-0 flex-1 truncate" title={folder.path}>
                {folder.path}
              </span>
              {folder.valid === 1 && (
                <Button
                  variant="ghost"
                  size="icon-xs"
                  disabled={busy}
                  title={t("watched.rescan")}
                  onClick={() => void handleRescan(folder)}
                >
                  <RefreshCw className="size-3.5" />
                </Button>
              )}
              <PopConfirm
                title={t("watched.removeConfirmTitle")}
                description={folder.name}
                confirmText={t("watched.remove")}
                cancelText={t("sidebar.cancel")}
                confirmVariant="destructive"
                align="end"
                side="bottom"
                onConfirm={() => void handleRemove(folder)}
              >
                <Button variant="ghost" size="icon-xs" disabled={busy} title={t("watched.remove")}>
                  <Trash2 className="size-3.5" />
                </Button>
              </PopConfirm>
            </div>
            <div className="mt-2 flex items-center gap-3 border-t border-border/50 pt-2">
              <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <Switch
                  checked={folder.enabled}
                  disabled={busy || folder.valid === 0}
                  onCheckedChange={(v) => void handleToggle(folder, v)}
                  aria-label={t("watched.enable")}
                />
                {t("watched.enable")}
              </label>
              <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <span>{t("watched.interval")}</span>
                <Select
                  value={String(folder.scan_interval_ms)}
                  onValueChange={(value) => void handleInterval(folder, Number(value))}
                  disabled={busy || !folder.enabled}
                >
                  <SelectTrigger
                    size="sm"
                    className="h-6 gap-1 px-1.5 text-xs"
                    aria-label={t("watched.interval")}
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {INTERVAL_OPTIONS.map((ms) => (
                      <SelectItem key={ms} value={String(ms)}>
                        {formatInterval(ms / 1000, t)}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            </div>
            {folder.valid === 0 && (
              <p className="mt-1.5 text-xs text-destructive/80">{t("watched.invalidHint")}</p>
            )}
          </div>
        ))}
      </div>

      <Separator />

      {/* 唯一功能入口：底部居中 */}
      {/* DialogFooter 默认有 sm:justify-end，必须用同断点类覆盖才真正居中 */}
      <DialogFooter className="justify-center sm:justify-center">
        <Button disabled={busy} onClick={() => void handleAdd()}>
          <FolderPlus className="size-4" />
          {t("watched.add")}
        </Button>
      </DialogFooter>
    </DialogContent>
  );
};

export default WatchedFoldersDialog;
