import { useEffect, useState, type ReactNode } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import clsx from 'clsx';
import {
  MinusIcon,
  Square2StackIcon,
  StopIcon,
  XMarkIcon,
} from '@heroicons/react/24/outline';

interface TitleBarProps {
  left?: ReactNode;
  right?: ReactNode;
  borderBottom?: boolean;
  className?: string;
}

export function TitleBar({
  left,
  right,
  borderBottom = true,
  className,
}: TitleBarProps) {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    const win = getCurrentWindow();
    void win.isMaximized().then(setMaximized).catch(() => {});

    let unlisten: (() => void) | undefined;
    void win
      .onResized(() => {
        void win.isMaximized().then(setMaximized).catch(() => {});
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => unlisten?.();
  }, []);

  const handleMinimize = () => {
    void getCurrentWindow().minimize();
  };

  const handleToggleMaximize = () => {
    void getCurrentWindow().toggleMaximize();
  };

  const handleClose = () => {
    void getCurrentWindow().close();
  };

  return (
    <header
      data-tauri-drag-region
      className={clsx(
        'flex h-[52px] shrink-0 select-none items-center justify-between pl-4',
        borderBottom && 'border-b border-[#EAEDF2] dark:border-slate-800',
        className,
      )}
    >
      {/* Left area (interactive children handle their own clicks; drag region fills gaps) */}
      <div data-tauri-drag-region className="flex min-w-0 flex-1 items-center gap-2">
        {left}
      </div>

      {/* Right page controls + native-style window caption buttons */}
      <div className="flex h-full shrink-0 items-center">
        {right && <div className="flex items-center gap-2 pr-2">{right}</div>}

        <div className="flex h-full items-stretch">
          <button
            type="button"
            onClick={handleMinimize}
            aria-label="最小化"
            title="最小化"
            className="flex h-full w-[46px] items-center justify-center text-zinc-600 transition-colors hover:bg-black/[0.06] hover:text-zinc-900 dark:text-slate-300 dark:hover:bg-white/[0.08] dark:hover:text-white"
          >
            <MinusIcon className="h-3.5 w-3.5" strokeWidth={1.6} aria-hidden="true" />
          </button>

          <button
            type="button"
            onClick={handleToggleMaximize}
            aria-label={maximized ? '向下还原' : '最大化'}
            title={maximized ? '向下还原' : '最大化'}
            className="flex h-full w-[46px] items-center justify-center text-zinc-600 transition-colors hover:bg-black/[0.06] hover:text-zinc-900 dark:text-slate-300 dark:hover:bg-white/[0.08] dark:hover:text-white"
          >
            {maximized ? (
              <Square2StackIcon className="h-3 w-3" strokeWidth={1.6} aria-hidden="true" />
            ) : (
              <StopIcon className="h-3 w-3" strokeWidth={1.6} aria-hidden="true" />
            )}
          </button>

          <button
            type="button"
            onClick={handleClose}
            aria-label="关闭"
            title="关闭"
            className="flex h-full w-[46px] items-center justify-center text-zinc-600 transition-colors hover:bg-[#E81123] hover:text-white dark:text-slate-300 dark:hover:bg-[#E81123] dark:hover:text-white"
          >
            <XMarkIcon className="h-4 w-4" strokeWidth={1.6} aria-hidden="true" />
          </button>
        </div>
      </div>
    </header>
  );
}
