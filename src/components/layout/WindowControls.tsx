import { getCurrentWindow } from "@tauri-apps/api/window";
import { exit } from "@tauri-apps/plugin-process";
import { Minus, Square, X } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { useSettingStore, SETTING_KEYS } from "@/stores/settingStore";

const appWindow = getCurrentWindow();

const WindowControls: React.FC = () => {
  const [isMaximized, setIsMaximized] = useState(false);
  const closeToTray = useSettingStore((s) => s.settings[SETTING_KEYS.CLOSE_TO_TRAY]);

  useEffect(() => {
    const checkMaximized = async () => {
      setIsMaximized(await appWindow.isMaximized());
    };
    checkMaximized();

    const unlisten = appWindow.onResized(async () => {
      setIsMaximized(await appWindow.isMaximized());
    });

    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  const handleMinimize = useCallback(() => {
    appWindow.minimize();
  }, []);

  const handleMaximize = useCallback(async () => {
    if (await appWindow.isMaximized()) {
      appWindow.unmaximize();
    } else {
      appWindow.maximize();
    }
  }, []);

  const handleClose = useCallback(() => {
    if (closeToTray === "true") {
      appWindow.hide();
    } else {
      exit(0);
    }
  }, [closeToTray]);

  return (
    <div className="flex items-center">
      <button
        onClick={handleMinimize}
        className="flex h-8 w-11 items-center justify-center transition-colors"
      >
        <Minus className="size-4" />
      </button>
      <button
        onClick={handleMaximize}
        className="flex h-8 w-11 items-center justify-center transition-colors"
      >
        {isMaximized ? (
          <svg
            className="size-3.5"
            viewBox="0 0 12 12"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.2"
          >
            <rect x="2.5" y="0.5" width="9" height="9" rx="1" />
            <rect x="0.5" y="2.5" width="9" height="9" rx="1" fill="var(--primary)" />
          </svg>
        ) : (
          <Square className="size-3.5" />
        )}
      </button>
      {/* 被 index.css 的工具栏着色规则刻意排除（否则 hover 红底会被
          transparent !important 盖掉），默认色必须在这里显式给，
          否则 dark + 默认强调色时白色 X 落在白色工具栏上完全看不见 */}
      <button
        onClick={handleClose}
        data-window-close
        className="flex h-8 w-11 items-center justify-center text-primary-foreground opacity-70 transition-colors hover:bg-[#c42b1c] hover:text-white hover:opacity-100"
      >
        <X className="size-4" />
      </button>
    </div>
  );
};

export default WindowControls;
