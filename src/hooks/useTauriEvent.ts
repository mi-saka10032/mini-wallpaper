import { useEffect, useRef } from "react";

import { listen, type EventMap } from "@/api/event";

/**
 * 订阅后端事件的统一入口：payload 类型由 EventMap 推导，卸载时自动解绑。
 *
 * handler 放进 ref，避免组件每次渲染都解绑重绑监听器；
 * listen 是异步的，订阅返回前若组件已卸载，也要在 Promise resolve 后解绑。
 */
export function useTauriEvent<K extends keyof EventMap>(
  event: K,
  handler: (payload: EventMap[K]) => void,
): void {
  const handlerRef = useRef(handler);
  handlerRef.current = handler;

  useEffect(() => {
    const unlisten = listen(event, (payload) => handlerRef.current(payload));
    return () => {
      void unlisten.then((fn) => fn());
    };
  }, [event]);
}
