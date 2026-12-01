import { useCallback, useState } from "react";

/**
 * 侧栏分组折叠态：默认展开，只落 localStorage，不进 DB、不与备份耦合。
 *
 * updater 内写入而不是用 effect 同步，是为了保持「用户没点过就不写存储」的语义；
 * 即便开发模式下 updater 被调用两次，写入的也是同一个值。
 */
export function usePersistedToggle(key: string): [boolean, () => void] {
  const [expanded, setExpanded] = useState(() => localStorage.getItem(key) !== "0");

  const toggle = useCallback(() => {
    setExpanded((v) => {
      localStorage.setItem(key, v ? "0" : "1");
      return !v;
    });
  }, [key]);

  return [expanded, toggle];
}
