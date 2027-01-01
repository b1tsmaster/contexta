import { useNavigate } from 'react-router';
import clsx from 'clsx';
import { ChevronRightIcon } from '@heroicons/react/24/outline';
import { t } from '../../lib/i18n';
import { getRelativeDocPath, isCoreOverviewDoc, type KnowledgeBlock } from '../../lib/homeBlocks';
import { measureTileCapacity, type TreemapRect } from '../../lib/treemap';

interface TreemapBlockCardProps {
  rect: TreemapRect<KnowledgeBlock>;
  lang?: string;
}

const DOT_CLASS: Record<KnowledgeBlock['dotTone'], string> = {
  emerald: 'bg-emerald-500',
  blue: 'bg-blue-500',
  amber: 'bg-amber-500',
};

export function TreemapBlockCard({ rect, lang }: TreemapBlockCardProps) {
  const navigate = useNavigate();
  const tr = t(lang);
  const block = rect.meta;
  if (!block) return null;

  const isPrefs = block.kind === 'foundation_preferences';
  const padding = 16;
  const headerOffset = 38;
  const innerH = Math.max(0, rect.height - padding * 2 - headerOffset - 2);

  const cap = measureTileCapacity({
    rectWidth: rect.width,
    rectHeight: rect.height,
    itemCount: block.docs.length,
    padding,
    headerOffset,
  });

  const visibleDocs = block.docs.slice(0, cap.visibleCount);
  const isSingleRowSpacious =
    cap.density === 'spacious' &&
    cap.columns === 1 &&
    visibleDocs.length > 0 &&
    innerH / visibleDocs.length < 56;

  const isAllDraft =
    block.docs.length > 0 && block.docs.every((d) => d.status === 'draft');

  const countLabel = `${block.docs.length} ${tr.docCountUnit}`;
  const draftCountLabel = `${block.docs.length} ${tr.docCountShort} · ${tr.draftSuffix}`;

  const containerTone = isPrefs
    ? 'border-amber-200 bg-amber-50/80 dark:border-amber-900/60 dark:bg-amber-950/25'
    : block.isDraftBlock
      ? 'border-dashed border-blue-300 bg-slate-50/90 dark:border-blue-800/70 dark:bg-slate-900/60'
      : 'border-slate-200 bg-slate-50/90 dark:border-slate-800 dark:bg-slate-900/70';

  const openDoc = (uri: string) => {
    navigate(`/doc?uri=${encodeURIComponent(uri)}`);
  };

  return (
    <section
      style={{
        left: rect.x,
        top: rect.y,
        width: rect.width,
        height: rect.height,
        padding,
      }}
      className={clsx(
        'absolute flex flex-col overflow-hidden rounded-xl border shadow-xs transition-shadow hover:shadow-md dark:shadow-none',
        containerTone,
      )}
    >
      {/* Clickable header bar -> /scope */}
      <button
        type="button"
        onClick={() => navigate(block.detailRoute)}
        className="group mb-3 flex w-full shrink-0 items-center justify-between gap-2 text-left"
      >
        <div className="flex min-w-0 items-center gap-2">
          <span
            className={clsx('h-2 w-2 shrink-0 rounded-full', DOT_CLASS[block.dotTone])}
            aria-hidden="true"
          />
          <span className="truncate text-sm font-bold text-zinc-900 transition-colors group-hover:text-blue-600 dark:text-slate-100 dark:group-hover:text-blue-400">
            {block.title}
          </span>
          {block.badgeText && (
            <span
              className={clsx(
                'shrink-0 rounded-md border px-1.5 py-0.5 text-xs leading-none',
                block.repo?.storage === 'in_repo' && block.kind === 'repo'
                  ? 'border-slate-200 bg-white font-mono text-zinc-500 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400'
                  : block.kind === 'project_self'
                    ? 'border-blue-200/80 bg-blue-50 text-blue-700 dark:border-blue-900 dark:bg-blue-950/60 dark:text-blue-300'
                    : 'border-slate-200 bg-white text-zinc-500 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400',
              )}
            >
              {block.badgeText}
            </span>
          )}
          <ChevronRightIcon
            className="h-3.5 w-3.5 shrink-0 -translate-x-0.5 text-zinc-400 opacity-0 transition-all group-hover:translate-x-0 group-hover:text-blue-500 group-hover:opacity-100"
            strokeWidth={2}
            aria-hidden="true"
          />
        </div>

        {block.initProgressText ? (
          <span
            role="link"
            tabIndex={0}
            title={`${block.initProgressText} · ${tr.exploringViewLive}`}
            onClick={(e) => {
              if (!block.repo) return;
              e.stopPropagation();
              navigate(`/exploring?repoId=${encodeURIComponent(block.repo.id)}`);
            }}
            onKeyDown={(e) => {
              if (!block.repo || (e.key !== 'Enter' && e.key !== ' ')) return;
              e.stopPropagation();
              navigate(`/exploring?repoId=${encodeURIComponent(block.repo.id)}`);
            }}
            className="max-w-44 shrink-0 animate-pulse truncate rounded-full border border-blue-200 bg-blue-50 px-2 py-0.5 text-xs font-medium text-blue-700 hover:bg-blue-100 dark:border-blue-800 dark:bg-blue-950/60 dark:text-blue-300"
          >
            {block.initProgressText || tr.initializingRepo}
          </span>
        ) : isAllDraft ? (
          <span className="shrink-0 rounded-full border border-amber-200 bg-amber-50 px-2 py-0.5 text-xs font-medium text-amber-700 dark:border-amber-800/70 dark:bg-amber-950/50 dark:text-amber-300">
            {draftCountLabel}
          </span>
        ) : (
          <span className="shrink-0 rounded-full border border-slate-200 bg-white px-2 py-0.5 text-xs font-medium text-zinc-500 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400">
            {countLabel}
          </span>
        )}
      </button>

      {/* Body content */}
      {block.docs.length === 0 ? (
        <div className="flex flex-1 items-center justify-center px-2 text-center text-xs text-zinc-400 dark:text-slate-500">
          {block.initProgressText ?? tr.emptyBlockHint}
        </div>
      ) : cap.density === 'spacious' ? (
        <div
          className="grid min-h-0 flex-1 content-start gap-2.5 overflow-hidden"
          style={{
            gridTemplateColumns: `repeat(${cap.columns}, minmax(0, 1fr))`,
          }}
        >
          {visibleDocs.map((doc) => {
            const rel = getRelativeDocPath(doc.uri);
            const isDraft = doc.status === 'draft';
            const isCore = isCoreOverviewDoc(doc.uri);

            if (isSingleRowSpacious) {
              return (
                <button
                  key={doc.uri}
                  type="button"
                  onClick={() => openDoc(doc.uri)}
                  title={doc.summary || rel}
                  className={clsx(
                    'flex min-w-0 items-center justify-between gap-2 rounded-lg border bg-white px-3 py-2 text-left transition-colors hover:border-blue-300 hover:bg-blue-50/40 dark:bg-slate-800/90 dark:hover:border-blue-700 dark:hover:bg-slate-800',
                    isDraft
                      ? 'border-dashed border-amber-300 dark:border-amber-700/80'
                      : 'border-slate-200 dark:border-slate-700',
                  )}
                >
                  <span
                    className={clsx(
                      'truncate text-xs text-zinc-800 dark:text-slate-100',
                      isCore ? 'font-bold' : 'font-medium',
                    )}
                  >
                    {doc.title}
                  </span>
                  <span className="shrink-0 font-mono text-xs text-zinc-400 dark:text-slate-500">
                    {rel}
                  </span>
                </button>
              );
            }

            return (
              <button
                key={doc.uri}
                type="button"
                onClick={() => openDoc(doc.uri)}
                title={doc.summary || rel}
                className={clsx(
                  'flex min-h-16 min-w-0 flex-col justify-between rounded-lg border bg-white px-3 py-2.5 text-left transition-colors hover:border-blue-300 hover:bg-blue-50/40 dark:bg-slate-800/90 dark:hover:border-blue-700 dark:hover:bg-slate-800',
                  isDraft
                    ? 'border-dashed border-amber-300 dark:border-amber-700/80'
                    : 'border-slate-200 dark:border-slate-700',
                )}
              >
                <div className="flex w-full items-center gap-1.5">
                  <span
                    className={clsx(
                      'h-1.5 w-1.5 shrink-0 rounded-full',
                      isDraft ? 'bg-amber-400' : isCore ? 'bg-blue-500' : 'bg-slate-300 dark:bg-slate-500',
                    )}
                    aria-hidden="true"
                  />
                  <span className="truncate text-sm font-bold text-zinc-800 dark:text-slate-100">
                    {doc.title}
                  </span>
                </div>
                <div className="w-full truncate font-mono text-xs text-zinc-400 dark:text-slate-500">
                  {rel}
                </div>
              </button>
            );
          })}
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 flex-wrap content-start gap-2 overflow-hidden">
          {visibleDocs.map((doc) => {
            const rel = getRelativeDocPath(doc.uri);
            const isDraft = doc.status === 'draft';
            const isCore = isCoreOverviewDoc(doc.uri);

            return (
              <button
                key={doc.uri}
                type="button"
                onClick={() => openDoc(doc.uri)}
                title={doc.summary || rel}
                className={clsx(
                  'max-w-full truncate rounded-lg border bg-white px-2.5 py-1.5 text-xs leading-none text-zinc-700 transition-colors hover:border-blue-300 hover:bg-blue-50/40 hover:text-blue-700 dark:bg-slate-800/90 dark:text-slate-200 dark:hover:border-blue-700 dark:hover:text-blue-300',
                  isCore ? 'font-bold' : 'font-normal',
                  isDraft
                    ? 'border-dashed border-amber-300 dark:border-amber-700/80'
                    : 'border-slate-200 dark:border-slate-700',
                )}
              >
                {doc.title}
              </button>
            );
          })}

          {cap.overflowCount > 0 && (
            <button
              type="button"
              onClick={() => navigate(block.detailRoute)}
              className="shrink-0 rounded-lg border border-blue-200 bg-blue-50 px-2.5 py-1.5 text-xs font-bold leading-none text-blue-700 transition-colors hover:bg-blue-100 dark:border-blue-800 dark:bg-blue-950/60 dark:text-blue-300 dark:hover:bg-blue-900/60"
            >
              {tr.moreDocs.replace('{n}', String(cap.overflowCount))}
            </button>
          )}
        </div>
      )}
    </section>
  );
}
