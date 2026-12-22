import clsx from 'clsx';
import type { Brick as BrickData } from '../../lib/types';

interface BrickProps {
  brick: BrickData;
  onClick: (b: BrickData) => void;
}

export function Brick({ brick, onClick }: BrickProps) {
  const widthClass =
    brick.weight === 3 ? 'w-[240px]' : brick.weight === 2 ? 'w-[180px]' : 'w-[120px]';

  const isDoc = brick.type === 'doc';

  const colorClass =
    brick.layer === 'foundation'
      ? isDoc
        ? 'bg-amber-200/90 text-amber-950 border-amber-300 dark:bg-amber-900/70 dark:text-amber-100 dark:border-amber-700'
        : 'bg-amber-50 text-amber-900 border-amber-200 dark:bg-amber-950/40 dark:text-amber-200 dark:border-amber-800'
      : brick.layer === 'project'
        ? isDoc
          ? 'bg-blue-200/90 text-blue-950 border-blue-300 dark:bg-blue-900/70 dark:text-blue-100 dark:border-blue-700'
          : 'bg-blue-50 text-blue-900 border-blue-200 dark:bg-blue-950/40 dark:text-blue-200 dark:border-blue-800'
        : isDoc
          ? 'bg-slate-200 text-slate-900 border-slate-300 dark:bg-slate-700 dark:text-slate-100 dark:border-slate-600'
          : 'bg-white text-slate-700 border-slate-200 dark:bg-slate-800/70 dark:text-slate-300 dark:border-slate-700';

  const tooltip = [
    brick.label,
    brick.summary,
    brick.repoId ? `仓库: ${brick.repoId}` : null,
    brick.updated ? `更新: ${brick.updated.slice(0, 16).replace('T', ' ')}` : null,
  ]
    .filter(Boolean)
    .join('\n');

  return (
    <button
      onClick={() => onClick(brick)}
      title={tooltip}
      className={clsx(
        'relative flex h-[44px] items-center justify-center rounded-[4px] border px-3 text-xs font-medium transition-transform hover:-translate-y-0.5 hover:shadow-sm cursor-pointer',
        widthClass,
        colorClass,
        brick.status === 'draft' && 'border-dashed',
      )}
    >
      <span className="truncate">{brick.label}</span>
      {brick.isNew && (
        <span className="absolute right-1.5 top-1.5 h-1.5 w-1.5 rounded-full bg-blue-500" />
      )}
    </button>
  );
}
