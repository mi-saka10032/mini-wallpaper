import type { ComponentType, SVGProps } from "react";
import { useSortable } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { ChevronDown, ChevronRight, GripVertical, Plus } from "lucide-react";
import { useTranslation } from "react-i18next";

import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import type { Collection } from "@/stores/collectionStore";

import SortableCollectionList from "./SortableCollectionList";

interface CollectionSectionProps {
  /** 组标识（用于组级拖拽 id，见 useSectionOrder） */
  sectionKind: "normal" | "watched" | "tag";
  /** 折叠态（localStorage 持久化，由父组件管理） */
  expanded: boolean;
  onToggle: () => void;
  /** 组标题（i18n 已翻译） */
  label: string;
  /** 组 icon（差异化） */
  icon: ComponentType<SVGProps<SVGSVGElement>>;
  collections: Collection[];
  activeId: number;
  onActiveIdChange: (id: number) => void;
  onEditSmart: (collection: Collection) => void;
  onRename: (collection: Collection) => void;
  onDelete: (collection: Collection) => void;
  /** 组级 `+` 点击：normal 组打开下拉，watched/tag 组直接开各自 dialog */
  onAdd?: () => void;
  /** normal 组的 `+` 用 DropdownMenu（新建手动 / 智能），由父组件传入 */
  addButton?: React.ReactNode;
}

/**
 * 三个收藏夹组共用的手风琴区块。
 *
 * 列表常驻渲染、靠 grid-rows 0fr↔1fr 做双向过渡动画，
 * 折叠时内容仍挂载（3 个 DndContext 常驻，成本可忽略）。
 */
const CollectionSection: React.FC<CollectionSectionProps> = ({
  sectionKind,
  expanded,
  onToggle,
  label,
  icon: Icon,
  collections,
  activeId,
  onActiveIdChange,
  onEditSmart,
  onRename,
  onDelete,
  onAdd,
  addButton,
}) => {
  const { t } = useTranslation();
  // 组级拖拽：`group:<kind>` 前缀与组内 collection id 隔离，避免嵌套 DnD 串台
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({
    id: `group:${sectionKind}`,
  });

  return (
    <div
      ref={setNodeRef}
      style={{ transform: CSS.Transform.toString(transform), transition }}
      className={cn("mb-1", isDragging && "relative z-50 opacity-70")}
    >
      <div className="flex items-center justify-between px-3">
        <div className="flex min-w-0 items-center gap-0.5">
          <button
            type="button"
            {...attributes}
            {...listeners}
            className="cursor-grab touch-none text-muted-foreground/40 hover:text-foreground active:cursor-grabbing"
            title={t("sidebar.dragGroup")}
          >
            <GripVertical className="size-3" />
          </button>
          <button
            type="button"
            onClick={onToggle}
            className="flex min-w-0 items-center gap-1 text-xs font-medium uppercase tracking-wide text-foreground/40 hover:text-foreground"
          >
            {expanded ? <ChevronDown className="size-3" /> : <ChevronRight className="size-3" />}
            <Icon className="size-3" />
            <span className="truncate">{label}</span>
          </button>
        </div>
        {addButton ??
          (onAdd && (
            <Button
              variant="ghost"
              size="icon"
              onClick={onAdd}
              title={t("sidebar.add", { section: label })}
              className="size-6 text-muted-foreground hover:bg-primary-hover hover:text-foreground"
            >
              <Plus className="size-3" />
            </Button>
          ))}
      </div>

      <div
        className={cn(
          "grid transition-[grid-template-rows] duration-200 ease-out",
          expanded ? "grid-rows-[1fr]" : "grid-rows-[0fr]",
        )}
      >
        <div className="overflow-hidden">
          <SortableCollectionList
            collections={collections}
            disabled={!expanded}
            activeId={activeId}
            onActiveIdChange={onActiveIdChange}
            onEditSmart={onEditSmart}
            onRename={onRename}
            onDelete={onDelete}
          />
        </div>
      </div>
    </div>
  );
};

export default CollectionSection;
