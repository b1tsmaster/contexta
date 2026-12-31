import { HomeIcon } from '@heroicons/react/24/outline';
import clsx from 'clsx';

interface BackButtonProps {
  label: string;
  onClick: () => void;
  title?: string;
  className?: string;
}

export function BackButton({ label, onClick, title, className }: BackButtonProps) {
  return (
    <button
      type="button"
      onClick={onClick}
      title={title ?? label}
      aria-label={title ?? label}
      className={clsx(
        'flex shrink-0 items-center gap-2 rounded-lg border border-transparent px-2.5 py-1.5 text-sm font-bold text-zinc-900 transition-colors hover:bg-black/[0.05] active:bg-black/[0.08] focus:outline-none dark:text-slate-100 dark:hover:bg-white/[0.08] dark:active:bg-white/[0.12]',
        className,
      )}
    >
      <HomeIcon
        className="h-4 w-4 shrink-0 text-blue-600 dark:text-blue-400"
        strokeWidth={1.8}
        aria-hidden="true"
      />
      <span>{label}</span>
    </button>
  );
}
