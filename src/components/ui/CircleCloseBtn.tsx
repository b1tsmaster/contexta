import clsx from 'clsx';
import { XMarkIcon } from '@heroicons/react/24/outline';

interface CircleCloseBtnProps {
  onClick: () => void;
  title?: string;
  className?: string;
  disabled?: boolean;
}

export function CircleCloseBtn({
  onClick,
  title = '关闭并返回首页',
  className,
  disabled,
}: CircleCloseBtnProps) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      title={title}
      aria-label={title}
      className={clsx(
        'flex h-10 w-10 shrink-0 items-center justify-center rounded-full border border-slate-200 bg-white text-zinc-700 shadow-[0_2px_8px_rgba(0,0,0,0.07)] transition-all hover:border-slate-300 hover:bg-slate-50 active:scale-95 disabled:opacity-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700',
        className,
      )}
    >
      <XMarkIcon className="h-4 w-4" strokeWidth={1.8} aria-hidden="true" />
    </button>
  );
}
