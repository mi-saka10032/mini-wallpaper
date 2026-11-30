import { startTransition, useCallback, useOptimistic, useState } from "react";

import { renameWallpaper } from "@/api/wallpaper";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import { splitFileName } from "@/lib/filename";
import { useWallpaperStore } from "@/stores/wallpaperStore";

interface EditableWallpaperNameProps {
  id: number;
  name: string;
  /** 展示态样式（卡片与预览底色不同，由调用方给） */
  className?: string;
  title?: string;
  /** 预览灯箱为深色背景，编辑态换用深色底以免浅色方块突兀 */
  dark?: boolean;
}

/**
 * 壁纸显示名：点击切换 Input，只编辑文件名主体，后缀固定不可改。
 *
 * 纯乐观操作：Enter 提交后本地立刻生效，成功不再拉取；失败 useOptimistic
 * 自动回退到真实值。Blur / Esc 放弃本次编辑。
 */
const EditableWallpaperName: React.FC<EditableWallpaperNameProps> = ({
  id,
  name,
  className,
  title,
  dark = false,
}) => {
  const [editing, setEditing] = useState(false);
  const { stem, ext } = splitFileName(name);
  const [draft, setDraft] = useState(stem);

  const applyNameChange = useWallpaperStore((s) => s.applyNameChange);
  const [optimisticName, setOptimisticName] = useOptimistic(
    name,
    (_current: string, next: string) => next,
  );
  const optimisticStem = splitFileName(optimisticName).stem;

  const beginEdit = useCallback(
    (e: React.MouseEvent) => {
      e.stopPropagation();
      setDraft(splitFileName(optimisticName).stem);
      setEditing(true);
    },
    [optimisticName],
  );

  const cancel = useCallback((e?: React.SyntheticEvent) => {
    e?.stopPropagation();
    setEditing(false);
  }, []);

  const commit = useCallback(
    (e: React.KeyboardEvent<HTMLInputElement>) => {
      if (e.key !== "Enter") {
        if (e.key === "Escape") cancel(e);
        return;
      }
      e.stopPropagation();
      e.preventDefault();
      const nextStem = draft.trim();
      const finalName = nextStem + ext;
      setEditing(false);
      if (!nextStem || finalName === optimisticName) return;
      startTransition(async () => {
        setOptimisticName(finalName);
        try {
          await renameWallpaper({ id, name: finalName });
          applyNameChange(id, finalName);
        } catch (err) {
          console.error("[Rename] 失败", err);
          // useOptimistic 自动回退；不弹 toast 以免与 invoke 层重复
        }
      });
    },
    [draft, ext, id, optimisticName, applyNameChange, cancel, setOptimisticName],
  );

  if (editing) {
    return (
      <span
        className={cn(
          "inline-flex h-5 min-w-0 max-w-40 items-center rounded-sm border border-ring px-1 shadow-sm",
          dark ? "border-white/20 bg-black/40 text-white/90" : "bg-background/90",
        )}
        onClick={(e) => e.stopPropagation()}
      >
        <Input
          autoFocus
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={commit}
          onBlur={cancel}
          className="h-full min-w-0 flex-1 border-0 bg-transparent p-0 text-xs! leading-none shadow-none focus-visible:ring-0"
        />
        {ext && (
          <span
            className={cn("shrink-0 text-xs", dark ? "text-white/50" : "text-muted-foreground")}
          >
            {ext}
          </span>
        )}
      </span>
    );
  }

  return (
    <button
      type="button"
      onClick={beginEdit}
      title={title ?? optimisticName}
      // 与编辑态同用 h-5 容器：切换时父容器高度恒定，卡片不抖动
      className={cn(
        "inline-flex h-5 min-w-0 max-w-40 items-center text-left underline-offset-2 hover:underline",
        className,
      )}
    >
      <span className="min-w-0 truncate">
        {optimisticStem}
        {ext && <span className="opacity-70">{ext}</span>}
      </span>
    </button>
  );
};

export default EditableWallpaperName;
