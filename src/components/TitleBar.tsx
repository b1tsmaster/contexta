import { useEffect, useState, type ReactNode } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import clsx from 'clsx';
import {
  MagnifyingGlassIcon,
  MinusIcon,
  Square2StackIcon,
  StopIcon,
  XMarkIcon,
} from '@heroicons/react/24/outline';
import { t } from '../lib/i18n';
import { useUiStore } from '../store/ui';

interface TitleBarProps {
  left?: ReactNode;
  right?: ReactNode;
  borderBottom?: boolean;
  className?: string;
}

const isMac =
  typeof navigator !== 'undefined' &&
  /Macintosh|MacIntel|MacPPC|Mac68K/i.test(navigator.platform || navigator.userAgent);

export function TitleBar({
  left,
  right,
  borderBottom = true,
  className,
}: TitleBarProps) {
  const [maximized, setMaximized] = useState(false);
  const { setPaletteOpen, config } = useUiStore();
  const tr = t(config?.ui.language);

  useEffect(() => {
    if (isMac) return;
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
        'relative flex h-[52px] shrink-0 select-none items-center justify-between',
        isMac ? 'pl-[88px]' : 'pl-4',
        borderBottom && 'border-b border-[#EAEDF2] dark:border-slate-800',
        className,
      )}
    >
      {/* Left area (interactive children handle their own clicks; drag region fills gaps) */}
      <div data-tauri-drag-region className="flex min-w-0 flex-1 items-center gap-2">
        {left}
      </div>

      {/* Exact center search trigger (opens CommandPalette) */}
      <div className="pointer-events-none absolute inset-0 flex items-center justify-center">
        <button
          type="button"
          onClick={() => setPaletteOpen(true)}
          className="pointer-events-auto flex h-[32px] w-[220px] items-center justify-between gap-2 rounded-[8px] border border-[#E2E6EC] bg-white/80 px-2.5 text-[12.5px] text-zinc-500 transition-colors hover:border-slate-300 hover:bg-white hover:text-zinc-700 dark:border-slate-700 dark:bg-slate-800/80 dark:text-slate-400 dark:hover:border-slate-600 dark:hover:bg-slate-800 dark:hover:text-slate-200 md:w-[260px]"
        >
          <span className="flex min-w-0 items-center gap-1.5">
            <MagnifyingGlassIcon className="h-3.5 w-3.5 shrink-0" strokeWidth={2} aria-hidden="true" />
            <span className="truncate">{tr.searchButtonLabel}</span>
          </span>
          <kbd className="shrink-0 rounded border border-slate-200 bg-slate-100 px-1.5 py-0.5 font-sans text-[10px] font-semibold leading-none text-slate-500 dark:border-slate-600 dark:bg-slate-700 dark:text-slate-300">
            {isMac ? '⌘K' : 'Ctrl+K'}
          </kbd>
        </button>
      </div>

      {/* Right page controls + native-style window caption buttons (Windows/Linux) */}
      <div className="flex h-full shrink-0 items-center">
        {right && (
          <div className={clsx('flex items-center gap-2', isMac ? 'pr-4' : 'pr-2')}>
            {right}
          </div>
        )}

        {!isMac && (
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
        )}
      </div>
    </header>
  );
}
