import { useCallback, useEffect, useState } from "react";
import { Tags } from "lucide-react";
import { useTranslation } from "react-i18next";

import { getTags } from "@/api/tag";
import type { TagWithCount } from "@/api/config";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { useCollectionStore } from "@/stores/collectionStore";

interface TagCollectionDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

/**
 * 新建标签收藏夹：上方展示已有标签（新建入口收敛于此），
 * 下方输入标签名，确认后后端原子创建 tag + 绑定的标签夹。
 */
const TagCollectionDialog: React.FC<TagCollectionDialogProps> = ({ open, onOpenChange }) => {
  const { t } = useTranslation();
  const createTagCollection = useCollectionStore((s) => s.createTagCollection);
  const collections = useCollectionStore((s) => s.collections);

  const [tags, setTags] = useState<TagWithCount[]>([]);
  const [name, setName] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!open) return;
    getTags()
      .then(setTags)
      .catch((e) => console.error("[TagCollection] load tags failed", e));
    setName("");
    setError("");
  }, [open]);

  // 重名校验：同时排除已建标签夹（tag 名与标签夹名一一绑定）
  const handleConfirm = useCallback(async () => {
    const trimmed = name.trim();
    if (!trimmed) {
      setError(t("sidebar.nameEmpty"));
      return;
    }
    if (
      tags.some((tag) => tag.name === trimmed) ||
      collections.some((c) => c.kind === "tag" && c.name === trimmed)
    ) {
      setError(t("tagCollection.duplicateName"));
      return;
    }
    setBusy(true);
    try {
      await createTagCollection(trimmed);
      onOpenChange(false);
    } catch (e) {
      // 后端唯一索引兜底；invoke 层已 toast，这里保留弹窗让用户改名
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }, [name, tags, collections, createTagCollection, onOpenChange, t]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <Tags className="size-4" />
            {t("tagCollection.createTitle")}
          </DialogTitle>
          <DialogDescription>{t("tagCollection.createDesc")}</DialogDescription>
        </DialogHeader>

        {tags.length > 0 && (
          <div className="flex flex-wrap gap-1.5 rounded-md border border-border/50 p-2">
            {tags.map((tag) => (
              <span
                key={tag.id}
                className="rounded-full bg-muted px-2 py-0.5 text-xs text-muted-foreground"
              >
                {tag.name}
              </span>
            ))}
          </div>
        )}

        <div className="space-y-1">
          <Input
            value={name}
            onChange={(e) => {
              setName(e.target.value);
              setError("");
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") void handleConfirm();
            }}
            placeholder={t("tagCollection.namePlaceholder")}
            disabled={busy}
          />
          {error && <p className="text-xs text-destructive">{error}</p>}
        </div>

        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)} disabled={busy}>
            {t("sidebar.cancel")}
          </Button>
          <Button onClick={() => void handleConfirm()} disabled={busy}>
            {t("sidebar.confirm")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
};

export default TagCollectionDialog;
