import clsx from 'clsx';
import type { Brick as BrickData, WallData } from '../../lib/types';
import { Brick } from './Brick';

export interface WallRendererProps {
  data: WallData;
  onOpenBrick: (b: BrickData) => void;
}

export function BrickWall({ data, onOpenBrick }: WallRendererProps) {
  if (data.rows.length === 0) {
    return (
      <div className="rounded-lg border border-dashed border-slate-300 p-10 text-center text-sm text-slate-400 dark:border-slate-700">
        还没有可展示的知识砖块。接入仓库或让 AI 写入文档后，这里会自动出现。
      </div>
    );
  }

  return (
    <div className="space-y-2.5">
      {data.rows.map((row, idx) => (
        <div key={row.category} className="flex items-start gap-3">
          <div className="flex h-[44px] w-[96px] shrink-0 items-center justify-end pr-1 text-right text-xs font-medium text-slate-500 dark:text-slate-400">
            {row.label}
          </div>
          <div
            className={clsx(
              'flex flex-1 flex-wrap gap-2',
              idx % 2 === 1 && 'pl-[48px]',
            )}
          >
            {row.bricks.map((brick) => (
              <Brick key={brick.id} brick={brick} onClick={onOpenBrick} />
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}
