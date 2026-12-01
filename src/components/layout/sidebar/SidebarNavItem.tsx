import type { ComponentType, SVGProps } from "react";

import { cn } from "@/lib/utils";

interface SidebarNavItemProps {
  icon: ComponentType<SVGProps<SVGSVGElement>>;
  label: string;
  active: boolean;
  onClick: () => void;
  /** 图标附加类名（内置夹的红心需要填充色） */
  iconClassName?: string;
}

/** 侧栏固定区（壁纸库 / 我喜欢 / 回收站）共用的单行导航按钮 */
const SidebarNavItem: React.FC<SidebarNavItemProps> = ({
  icon: Icon,
  label,
  active,
  onClick,
  iconClassName,
}) => (
  <div className="h-8">
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "fluent-indicator flex w-full items-center gap-2 rounded-md px-3 py-1.5 text-sm transition-colors duration-150",
        active
          ? "fluent-indicator-active bg-primary-hover-deep text-foreground font-medium"
          : "text-muted-foreground hover:bg-primary-hover hover:text-foreground",
      )}
    >
      <Icon className={cn("size-4", iconClassName)} />
      <span>{label}</span>
    </button>
  </div>
);

export default SidebarNavItem;
