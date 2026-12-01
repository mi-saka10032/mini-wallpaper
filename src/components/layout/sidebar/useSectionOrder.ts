import { useCallback, useState } from "react";

/** 三个组级收藏夹的分类标识 */
export type SectionKind = "normal" | "watched" | "tag";

const STORAGE_KEY = "sidebar.sectionOrder";
const DEFAULT_ORDER: SectionKind[] = ["normal", "watched", "tag"];
const VALID = new Set<string>(DEFAULT_ORDER);

/** dnd-kit id：`group:<kind>`，与组内 `collection:<id>` 区分，避免嵌套拖拽串台 */
export const groupDragId = (kind: SectionKind): string => `group:${kind}`;
export const isGroupDragId = (id: string | number): id is string =>
  typeof id === "string" && id.startsWith("group:");

function load(): SectionKind[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_ORDER;
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed) || parsed.length !== DEFAULT_ORDER.length) return DEFAULT_ORDER;
    const valid = parsed.every((v) => typeof v === "string" && VALID.has(v));
    if (!valid || new Set(parsed).size !== DEFAULT_ORDER.length) return DEFAULT_ORDER;
    return parsed as SectionKind[];
  } catch {
    return DEFAULT_ORDER;
  }
}

/** 组级顺序：只存 localStorage，不进 DB、不随备份走 */
export function useSectionOrder() {
  const [order, setOrder] = useState<SectionKind[]>(load);

  const reorder = useCallback((next: SectionKind[]) => {
    setOrder(next);
    localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  }, []);

  return { order, reorder };
}
