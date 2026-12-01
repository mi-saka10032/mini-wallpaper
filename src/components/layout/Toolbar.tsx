import { lazy, Suspense, useCallback, useEffect, useState } from "react";
import { FolderSync, Monitor, Plus, Settings } from "lucide-react";
import { useTranslation } from "react-i18next";
import { UI_EVENTS } from "@/constants/uiEvents";
import { SETTINGS_VIEW_ID } from "@/constants/views";
import { Button } from "@/components/ui/button";
import { Dialog, DialogTrigger } from "@/components/ui/dialog";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useImportFeedback } from "@/hooks/useImportFeedback";
import { useWallpaperStore } from "@/stores/wallpaperStore";
import type { AddWatchedFolderResult } from "@/api/config";
import WindowControls from "./WindowControls";
import ThemeToggle from "./ThemeToggle";
import LanguageToggle from "./LanguageToggle";
import AccentColorToggle from "./AccentColorToggle";
import UpdateToast from "./UpdateToast";

const GlobalSettingsDialog = lazy(() => import("@/components/settings/GlobalSettingsPanel"));
const WatchedFoldersDialog = lazy(() => import("@/components/collection/WatchedFoldersDialog"));
const WatchedNameDialog = lazy(() => import("@/components/collection/WatchedNameDialog"));

interface ToolbarProps {
  onActiveIdChange: (id: number) => void;
}

const Toolbar: React.FC<ToolbarProps> = ({ onActiveIdChange }) => {
  const { t } = useTranslation();
  const importWallpapers = useWallpaperStore((s) => s.importWallpapers);
  const setWatchedImporting = useWallpaperStore((s) => s.setWatchedImporting);
  const { notify, notifyError } = useImportFeedback();

  // 监听目录弹窗与名称确认弹窗互相独立：新增成功后先关前者，再开后者。
  const [watchedOpen, setWatchedOpen] = useState(false);

  // Sidebar 监听夹组的 + 复用本组件持有的目录监听弹窗
  useEffect(() => {
    const open = () => setWatchedOpen(true);
    window.addEventListener(UI_EVENTS.OPEN_WATCHED_DIALOG, open);
    return () => window.removeEventListener(UI_EVENTS.OPEN_WATCHED_DIALOG, open);
  }, []);
  const [nameOpen, setNameOpen] = useState(false);
  const [created, setCreated] = useState<{
    id: number;
    name: string;
    images: number;
    videos: number;
    elapsedMs: number;
  } | null>(null);

  // 文件选择器导入。与拖拽两条通道共用同一套提示：
  // 成功弹数量（批量时这是唯一能知道导入了几个的地方），取消则静默。
  const handleImport = useCallback(async () => {
    try {
      notify(await importWallpapers());
    } catch (e) {
      notifyError(e);
    }
  }, [importWallpapers, notify, notifyError]);

  const handleWatchedAdded = useCallback((result: AddWatchedFolderResult, elapsedMs: number) => {
    setCreated({
      id: result.collection_id,
      name: result.collection_name,
      images: result.image_count,
      videos: result.video_count,
      elapsedMs,
    });
    setNameOpen(true);
  }, []);

  return (
    <div
      data-tauri-drag-region
      className="toolbar-primary flex h-12 shrink-0 items-center border-b border-primary-foreground/15 bg-primary px-3"
    >
      {/* 左侧操作按钮 */}
      <div className="flex items-center gap-1">
        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              variant="ghost"
              size="sm"
              onClick={handleImport}
              className="gap-1.5 text-primary-foreground/70 hover:text-primary-foreground hover:bg-transparent"
            >
              <Plus className="size-4" />
              <span className="text-sm">{t("toolbar.import")}</span>
            </Button>
          </TooltipTrigger>
          <TooltipContent>{t("toolbar.importTip")}</TooltipContent>
        </Tooltip>
        {/* 目录监听：与导入一样带文字标签 */}
        <Dialog open={watchedOpen} onOpenChange={setWatchedOpen}>
          <Tooltip>
            <TooltipTrigger asChild>
              <DialogTrigger asChild>
                <Button
                  variant="ghost"
                  size="sm"
                  className="gap-1.5 text-primary-foreground/70 hover:text-primary-foreground hover:bg-transparent"
                >
                  <FolderSync className="size-4" />
                  <span className="text-sm">{t("watched.title")}</span>
                </Button>
              </DialogTrigger>
            </TooltipTrigger>
            <TooltipContent>{t("toolbar.watchedTip")}</TooltipContent>
          </Tooltip>
          {watchedOpen && (
            <Suspense fallback={null}>
              <WatchedFoldersDialog
                onAdded={handleWatchedAdded}
                onClose={() => setWatchedOpen(false)}
                setImporting={setWatchedImporting}
              />
            </Suspense>
          )}
        </Dialog>
        <Button
          variant="ghost"
          size="sm"
          onClick={() => onActiveIdChange(SETTINGS_VIEW_ID)}
          className="gap-1.5 text-primary-foreground/70 hover:text-primary-foreground hover:bg-transparent"
        >
          <Monitor className="size-4" />
          <span className="text-sm">{t("toolbar.monitor")}</span>
        </Button>
      </div>

      {/* 中间拖拽区域 */}
      <div data-tauri-drag-region className="flex-1" />

      {/* 右侧语言切换 + 主题切换 + 窗口控制 */}
      <div className="relative flex items-center gap-0.5">
        {/* 新版本提示浮窗：锚定在设置图标下方 */}
        <UpdateToast />
        <LanguageToggle />
        <ThemeToggle />
        <AccentColorToggle />
        <Dialog>
          <Tooltip>
            <TooltipTrigger asChild>
              <DialogTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  className="size-8 text-primary-foreground/70 hover:text-primary-foreground hover:bg-transparent"
                >
                  <Settings className="size-4" />
                </Button>
              </DialogTrigger>
            </TooltipTrigger>
            <TooltipContent>{t("sidebar.globalSettings")}</TooltipContent>
          </Tooltip>
          <Suspense fallback={null}>
            <GlobalSettingsDialog />
          </Suspense>
        </Dialog>
        <WindowControls />
      </div>

      {created && (
        <Suspense fallback={null}>
          <WatchedNameDialog
            open={nameOpen}
            onOpenChange={setNameOpen}
            collectionId={created.id}
            defaultName={created.name}
            imageCount={created.images}
            videoCount={created.videos}
            elapsedMs={created.elapsedMs}
          />
        </Suspense>
      )}
    </div>
  );
};

export default Toolbar;
