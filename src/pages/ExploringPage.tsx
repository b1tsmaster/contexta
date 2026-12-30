import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router';
import clsx from 'clsx';
import {
  ArrowDownIcon,
  ArrowLeftIcon,
  CheckCircleIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  CubeIcon,
  DocumentTextIcon,
  ExclamationTriangleIcon,
  EyeIcon,
  ListBulletIcon,
  MagnifyingGlassIcon,
  SparklesIcon,
  WrenchScrewdriverIcon,
} from '@heroicons/react/24/outline';
import { TitleBar } from '../components/TitleBar';
import { formatSourceKindLabel, getRelativeDocPath } from '../lib/homeBlocks';
import { t } from '../lib/i18n';
import type { ExploreEvent, ExploreSession } from '../lib/types';
import { useExploreStore } from '../store/explore';
import { useProjectsStore } from '../store/projects';
import { useUiStore } from '../store/ui';

const PIPELINE_STAGES = [
  'profiling',
  'indexing',
  'exploring',
  'synthesizing',
  'writing',
] as const;

function phaseOrderIndex(phase: string): number {
  if (phase === 'visualizing') return 2;
  if (phase === 'done') return PIPELINE_STAGES.length;
  const idx = (PIPELINE_STAGES as readonly string[]).indexOf(phase);
  return idx >= 0 ? idx : 0;
}

function formatElapsed(startedAt: string, finishedAt?: string, nowMs?: number): string {
  const start = Date.parse(startedAt);
  if (Number.isNaN(start)) return '00:00';
  const end = finishedAt ? Date.parse(finishedAt) : (nowMs ?? Date.now());
  const secs = Math.max(0, Math.floor((end - start) / 1000));
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  return `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
}

function formatTimeShort(ts: string): string {
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return '';
  return d.toLocaleTimeString([], { hour12: false, hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

function formatToolArgs(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return '';
  try {
    const parsed = JSON.parse(trimmed) as unknown;
    return JSON.stringify(parsed, null, 2);
  } catch {
    return trimmed;
  }
}

function ToolIcon({ toolName }: { toolName?: string }) {
  const cls = 'h-3.5 w-3.5 shrink-0';
  if (!toolName) return <WrenchScrewdriverIcon className={cls} strokeWidth={1.8} />;
  if (toolName.includes('visual') || toolName.includes('preview')) {
    return <EyeIcon className={cls} strokeWidth={1.8} />;
  }
  if (toolName.includes('3d')) {
    return <CubeIcon className={cls} strokeWidth={1.8} />;
  }
  if (toolName.includes('doc_')) {
    return <DocumentTextIcon className={cls} strokeWidth={1.8} />;
  }
  if (toolName.includes('grep') || toolName.includes('glob') || toolName.includes('find')) {
    return <MagnifyingGlassIcon className={cls} strokeWidth={1.8} />;
  }
  return <WrenchScrewdriverIcon className={cls} strokeWidth={1.8} />;
}

interface EventCardProps {
  event: ExploreEvent;
  lang?: string;
}

function ExploreEventCard({ event, lang }: EventCardProps) {
  const tr = t(lang);
  const lines = event.detail ? event.detail.split('\n') : [];
  const isLongResult = event.kind === 'tool_result' && (lines.length > 4 || event.detail.length > 260);
  const [expanded, setExpanded] = useState(!isLongResult);

  if (event.kind === 'stage') {
    return (
      <div className="relative flex items-start gap-3 py-1">
        <div className="relative z-10 mt-1 flex h-5 w-5 shrink-0 items-center justify-center rounded-full border border-[#CBD5E1] bg-white dark:border-slate-600 dark:bg-slate-800">
          <span className="h-2 w-2 rounded-full bg-blue-500" />
        </div>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="text-[13px] font-bold text-zinc-800 dark:text-slate-100">
              {event.title}
            </span>
            <span className="font-mono text-[11px] text-zinc-400 dark:text-slate-500">
              {formatTimeShort(event.timestamp)}
            </span>
          </div>
          {event.detail && (
            <p className="mt-0.5 text-[12px] leading-relaxed text-zinc-500 dark:text-slate-400">
              {event.detail}
            </p>
          )}
        </div>
      </div>
    );
  }

  if (event.kind === 'thought') {
    return (
      <div className="relative flex items-start gap-3">
        <div className="relative z-10 mt-2 flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-indigo-100 text-indigo-600 dark:bg-indigo-950 dark:text-indigo-300">
          <SparklesIcon className="h-3.5 w-3.5" strokeWidth={2} />
        </div>
        <div className="min-w-0 flex-1 rounded-[10px] border border-indigo-200/80 bg-indigo-50/60 px-3.5 py-2.5 dark:border-indigo-900/70 dark:bg-indigo-950/30">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <span className="rounded bg-indigo-100 px-1.5 py-0.5 text-[10.5px] font-bold text-indigo-700 dark:bg-indigo-900/70 dark:text-indigo-200">
                {tr.exploringThoughtTag}
              </span>
              <span className="text-[12.5px] font-bold text-zinc-800 dark:text-slate-100">
                {event.title}
              </span>
            </div>
            <span className="font-mono text-[11px] text-zinc-400 dark:text-slate-500">
              {formatTimeShort(event.timestamp)}
            </span>
          </div>
          {event.detail && (
            <pre className="mt-2 whitespace-pre-wrap break-words font-sans text-[12.5px] leading-relaxed text-zinc-700 dark:text-slate-200">
              {event.detail}
            </pre>
          )}
        </div>
      </div>
    );
  }

  if (event.kind === 'tool_call') {
    const formatted = formatToolArgs(event.detail);
    return (
      <div className="relative flex items-start gap-3">
        <div className="relative z-10 mt-2 flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-blue-100 text-blue-600 dark:bg-blue-950 dark:text-blue-300">
          <ToolIcon toolName={event.toolName} />
        </div>
        <div className="min-w-0 flex-1 rounded-[10px] border border-[#E2E6EC] bg-white px-3.5 py-2.5 shadow-[0_1px_2px_rgba(15,23,42,0.03)] dark:border-slate-700 dark:bg-slate-900">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2">
              <span className="shrink-0 rounded bg-blue-50 px-1.5 py-0.5 text-[10.5px] font-bold text-blue-700 dark:bg-blue-950/70 dark:text-blue-300">
                {tr.exploringToolCallTag}
              </span>
              {event.toolName && (
                <code className="shrink-0 rounded bg-zinc-100 px-1.5 py-0.5 font-mono text-[11px] text-zinc-700 dark:bg-slate-800 dark:text-slate-200">
                  {event.toolName}
                </code>
              )}
              <span className="truncate text-[12.5px] font-medium text-zinc-700 dark:text-slate-200">
                {event.title}
              </span>
            </div>
            <span className="font-mono text-[11px] text-zinc-400 dark:text-slate-500">
              {formatTimeShort(event.timestamp)}
            </span>
          </div>
          {formatted && (
            <pre className="mt-1.5 overflow-x-auto rounded-md bg-[#F8F9FB] px-2.5 py-1.5 font-mono text-[11px] leading-snug text-zinc-600 dark:bg-slate-800/80 dark:text-slate-300">
              {formatted}
            </pre>
          )}
        </div>
      </div>
    );
  }

  if (event.kind === 'tool_result') {
    const previewText = expanded
      ? event.detail
      : lines.slice(0, 4).join('\n').slice(0, 260) + '…';

    return (
      <div className="relative flex items-start gap-3">
        <div className="relative z-10 mt-2 flex h-5 w-5 shrink-0 items-center justify-center">
          <span className="h-1.5 w-1.5 rounded-full bg-slate-300 dark:bg-slate-600" />
        </div>
        <div className="min-w-0 flex-1 rounded-[9px] border border-[#E8ECF1] bg-[#F8F9FB] px-3 py-2 dark:border-slate-800 dark:bg-slate-900/60">
          <button
            type="button"
            onClick={() => isLongResult && setExpanded((v) => !v)}
            className={clsx(
              'flex w-full items-center justify-between gap-2 text-left',
              isLongResult ? 'cursor-pointer' : 'cursor-default',
            )}
          >
            <div className="flex min-w-0 items-center gap-2">
              {isLongResult && (
                expanded
                  ? <ChevronDownIcon className="h-3 w-3 shrink-0 text-zinc-400" />
                  : <ChevronRightIcon className="h-3 w-3 shrink-0 text-zinc-400" />
              )}
              <span className="shrink-0 text-[10.5px] font-medium text-zinc-500 dark:text-slate-400">
                {tr.exploringToolResultTag}
              </span>
              <span className="truncate text-[12px] font-medium text-zinc-700 dark:text-slate-300">
                {event.title}
              </span>
            </div>
            {isLongResult && (
              <span className="shrink-0 text-[11px] text-blue-600 dark:text-blue-400">
                {expanded ? tr.exploringCollapse : tr.exploringExpand}
              </span>
            )}
          </button>
          {event.detail && (
            <pre className="mt-1.5 whitespace-pre-wrap break-words font-mono text-[11px] leading-relaxed text-zinc-600 dark:text-slate-400">
              {previewText}
            </pre>
          )}
        </div>
      </div>
    );
  }

  if (event.kind === 'plan') {
    return (
      <div className="relative flex items-start gap-3">
        <div className="relative z-10 mt-2 flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-sky-100 text-sky-600 dark:bg-sky-950 dark:text-sky-300">
          <ListBulletIcon className="h-3.5 w-3.5" strokeWidth={2} />
        </div>
        <div className="min-w-0 flex-1 rounded-[10px] border border-sky-200 bg-sky-50/70 px-3.5 py-2.5 dark:border-sky-900/70 dark:bg-sky-950/30">
          <div className="flex items-center gap-2">
            <span className="rounded bg-sky-100 px-1.5 py-0.5 text-[10.5px] font-bold text-sky-700 dark:bg-sky-900/70 dark:text-sky-200">
              {tr.exploringPlanTag}
            </span>
            <span className="text-[12.5px] font-bold text-zinc-800 dark:text-slate-100">
              {event.title}
            </span>
          </div>
          {event.detail && (
            <pre className="mt-1.5 whitespace-pre-wrap font-sans text-[12px] leading-relaxed text-zinc-700 dark:text-slate-200">
              {event.detail}
            </pre>
          )}
        </div>
      </div>
    );
  }

  if (event.kind === 'error') {
    return (
      <div className="relative flex items-start gap-3">
        <div className="relative z-10 mt-2 flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-red-100 text-red-600 dark:bg-red-950 dark:text-red-300">
          <ExclamationTriangleIcon className="h-3.5 w-3.5" strokeWidth={2} />
        </div>
        <div className="min-w-0 flex-1 rounded-[10px] border border-red-200 bg-red-50/70 px-3.5 py-2.5 dark:border-red-900/70 dark:bg-red-950/30">
          <div className="text-[12.5px] font-bold text-red-700 dark:text-red-300">
            {event.title}
          </div>
          {event.detail && (
            <pre className="mt-1 whitespace-pre-wrap break-words font-mono text-[11px] text-red-600/90 dark:text-red-300/90">
              {event.detail}
            </pre>
          )}
        </div>
      </div>
    );
  }

  return null;
}

export function ExploringPage() {
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const requestedRepoId = params.get('repoId') ?? '';

  const { sessions, order, loaded, loadSessions } = useExploreStore();
  const { projects, ungrouped } = useProjectsStore();
  const { config } = useUiStore();
  const lang = config?.ui.language;
  const tr = t(lang);

  const [nowMs, setNowMs] = useState(() => Date.now());
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [autoScroll, setAutoScroll] = useState(true);

  useEffect(() => {
    if (!loaded) {
      void loadSessions();
    }
  }, [loaded, loadSessions]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') navigate('/');
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [navigate]);

  const activeRepoId = useMemo(() => {
    if (requestedRepoId && sessions[requestedRepoId]) return requestedRepoId;
    if (order.length > 0) return order[0];
    return requestedRepoId;
  }, [requestedRepoId, sessions, order]);

  const activeSession: ExploreSession | undefined = activeRepoId
    ? sessions[activeRepoId]
    : undefined;

  const repoMeta = useMemo(() => {
    if (!activeRepoId) return undefined;
    for (const p of projects) {
      const f = p.repos.find((r) => r.id === activeRepoId);
      if (f) return f;
    }
    return ungrouped.find((r) => r.id === activeRepoId);
  }, [activeRepoId, projects, ungrouped]);

  // Tick timer only while session is actively running
  useEffect(() => {
    if (activeSession?.status !== 'running') return;
    const id = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [activeSession?.status]);

  // Auto-scroll to latest event while pinned to bottom
  useEffect(() => {
    if (!autoScroll) return;
    const el = scrollRef.current;
    if (!el) return;
    el.scrollTo({ top: el.scrollHeight, behavior: 'smooth' });
  }, [activeSession?.events.length, activeSession?.status, autoScroll]);

  const handleScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    const distFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    setAutoScroll(distFromBottom < 80);
  }, []);

  const jumpToBottom = () => {
    setAutoScroll(true);
    const el = scrollRef.current;
    if (el) el.scrollTo({ top: el.scrollHeight, behavior: 'smooth' });
  };

  const stageLabels: Record<(typeof PIPELINE_STAGES)[number], string> = {
    profiling: tr.exploringStageProfiling,
    indexing: tr.exploringStageIndexing,
    exploring: tr.exploringStageExploring,
    synthesizing: tr.exploringStageSynthesizing,
    writing: tr.exploringStageWriting,
  };

  const currentStageIdx = activeSession ? phaseOrderIndex(activeSession.phase) : 0;
  const sourceKindLabel = formatSourceKindLabel(
    activeSession?.sourceKind || repoMeta?.sourceKind,
    lang,
  );
  const displayName = activeSession?.repoName || repoMeta?.name || activeRepoId;

  return (
    <div className="ctx-window-surface flex h-screen w-screen flex-col overflow-hidden text-zinc-900 dark:text-slate-100">
      <TitleBar
        left={
          <div className="flex min-w-0 items-center gap-2.5">
            <button
              type="button"
              onClick={() => navigate('/')}
              className="flex shrink-0 items-center gap-1.5 rounded-full border border-[#E4E7EC] bg-white px-3 py-1.5 text-xs font-medium text-zinc-700 shadow-[0_1px_2px_rgba(15,23,42,0.04)] transition-colors hover:border-slate-300 hover:bg-slate-50 active:scale-95 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
            >
              <ArrowLeftIcon className="h-3.5 w-3.5" strokeWidth={2} aria-hidden="true" />
              <span>{tr.backHome}</span>
            </button>

            <span className="h-[18px] w-px shrink-0 bg-[#E4E7EC] dark:bg-slate-700" />

            <span className="shrink-0 text-[14.5px] font-bold text-zinc-900 dark:text-slate-100">
              {displayName || tr.exploringTitle}
            </span>

            {sourceKindLabel && (
              <span className="shrink-0 rounded-full border border-blue-200 bg-blue-50 px-2 py-0.5 text-[11px] font-medium text-blue-700 dark:border-blue-900 dark:bg-blue-950/60 dark:text-blue-300">
                {sourceKindLabel}
              </span>
            )}

            {activeSession && (
              <span
                className={clsx(
                  'flex shrink-0 items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-medium',
                  activeSession.status === 'running'
                    ? 'border-blue-200 bg-blue-50 text-blue-700 dark:border-blue-800 dark:bg-blue-950/60 dark:text-blue-300'
                    : activeSession.status === 'done'
                      ? 'border-emerald-200 bg-emerald-50 text-emerald-700 dark:border-emerald-800 dark:bg-emerald-950/60 dark:text-emerald-300'
                      : 'border-red-200 bg-red-50 text-red-700 dark:border-red-800 dark:bg-red-950/60 dark:text-red-300',
                )}
              >
                <span
                  className={clsx(
                    'h-1.5 w-1.5 rounded-full',
                    activeSession.status === 'running'
                      ? 'animate-pulse bg-blue-500'
                      : activeSession.status === 'done'
                        ? 'bg-emerald-500'
                        : 'bg-red-500',
                  )}
                />
                {activeSession.status === 'running'
                  ? tr.exploringRunning
                  : activeSession.status === 'done'
                    ? tr.exploringDone
                    : tr.exploringError}
              </span>
            )}
          </div>
        }
        right={
          activeSession && (
            <div className="flex items-center gap-2 font-mono text-[12px] text-zinc-500 dark:text-slate-400">
              {activeSession.step && activeSession.maxSteps && (
                <span className="rounded-md border border-[#E4E7EC] bg-white px-2 py-0.5 text-[11px] dark:border-slate-700 dark:bg-slate-800">
                  {tr.exploringStepCounter
                    .replace('{step}', String(activeSession.step))
                    .replace('{max}', String(activeSession.maxSteps))}
                </span>
              )}
              <span>
                {formatElapsed(activeSession.startedAt, activeSession.finishedAt, nowMs)}
              </span>
            </div>
          )
        }
      />

      {order.length > 1 && (
        <div className="flex shrink-0 items-center gap-2 overflow-x-auto border-b border-[#E4E7EC] bg-white/60 px-7 py-2 dark:border-slate-800 dark:bg-slate-900/40">
          {order.map((rid) => {
            const s = sessions[rid];
            if (!s) return null;
            const selected = rid === activeRepoId;
            return (
              <button
                key={rid}
                type="button"
                onClick={() => setParams({ repoId: rid })}
                className={clsx(
                  'flex shrink-0 items-center gap-1.5 rounded-full border px-3 py-1 text-[12px] font-medium transition-colors',
                  selected
                    ? 'border-blue-300 bg-blue-50 text-blue-700 dark:border-blue-800 dark:bg-blue-950/60 dark:text-blue-300'
                    : 'border-[#E4E7EC] bg-white text-zinc-600 hover:bg-zinc-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300',
                )}
              >
                <span
                  className={clsx(
                    'h-1.5 w-1.5 rounded-full',
                    s.status === 'running'
                      ? 'animate-pulse bg-blue-500'
                      : s.status === 'done'
                        ? 'bg-emerald-500'
                        : 'bg-red-500',
                  )}
                />
                <span>{s.repoName || rid}</span>
              </button>
            );
          })}
        </div>
      )}

      {!activeSession ? (
        <main className="flex flex-1 items-center justify-center px-7">
          <div className="flex max-w-md flex-col items-center gap-2 rounded-[14px] border border-dashed border-[#CBD5E1] bg-[#F3F5F8]/70 px-8 py-12 text-center dark:border-slate-700 dark:bg-slate-900/40">
            <SparklesIcon className="h-7 w-7 text-zinc-400 dark:text-slate-500" strokeWidth={1.6} />
            <div className="text-[14.5px] font-bold text-zinc-700 dark:text-slate-200">
              {tr.exploringEmptyTitle}
            </div>
            <div className="text-[12.5px] leading-relaxed text-zinc-500 dark:text-slate-400">
              {tr.exploringEmptySub}
            </div>
          </div>
        </main>
      ) : (
        <>
          {/* Pipeline Stage Stepper */}
          <div className="shrink-0 border-b border-[#E8ECF1] bg-white/80 px-7 py-3 dark:border-slate-800 dark:bg-slate-900/50">
            <div className="mx-auto flex max-w-[880px] items-center justify-between gap-2">
              {PIPELINE_STAGES.map((stage, idx) => {
                const completed =
                  activeSession.status === 'done' || idx < currentStageIdx;
                const active =
                  activeSession.status === 'running' && idx === currentStageIdx;
                return (
                  <div key={stage} className="flex min-w-0 flex-1 items-center gap-2">
                    <div className="flex min-w-0 items-center gap-1.5">
                      <span
                        className={clsx(
                          'flex h-5 w-5 shrink-0 items-center justify-center rounded-full text-[11px] font-bold transition-colors',
                          completed
                            ? 'bg-emerald-500 text-white'
                            : active
                              ? 'animate-pulse bg-blue-600 text-white'
                              : 'bg-zinc-200 text-zinc-500 dark:bg-slate-700 dark:text-slate-400',
                        )}
                      >
                        {completed ? '✓' : idx + 1}
                      </span>
                      <span
                        className={clsx(
                          'truncate text-[12px] font-medium',
                          active
                            ? 'font-bold text-blue-700 dark:text-blue-300'
                            : completed
                              ? 'text-zinc-700 dark:text-slate-200'
                              : 'text-zinc-400 dark:text-slate-500',
                        )}
                      >
                        {stageLabels[stage]}
                      </span>
                    </div>
                    {idx < PIPELINE_STAGES.length - 1 && (
                      <div
                        className={clsx(
                          'h-px flex-1',
                          idx < currentStageIdx
                            ? 'bg-emerald-400 dark:bg-emerald-700'
                            : 'bg-[#E2E6EC] dark:bg-slate-700',
                        )}
                      />
                    )}
                  </div>
                );
              })}
            </div>
          </div>

          {/* Live Timeline */}
          <div className="relative flex-1 overflow-hidden">
            <div
              ref={scrollRef}
              onScroll={handleScroll}
              className="h-full overflow-y-auto px-7 py-6"
            >
              <div className="relative mx-auto max-w-[880px] space-y-3.5 pb-10">
                {/* Vertical connector line */}
                <div
                  aria-hidden="true"
                  className="pointer-events-none absolute bottom-12 left-[9px] top-3 w-px bg-[#E2E6EC] dark:bg-slate-800"
                />

                {activeSession.events.map((ev, i) => (
                  <ExploreEventCard
                    key={`${ev.timestamp}-${ev.kind}-${i}`}
                    event={ev}
                    lang={lang}
                  />
                ))}

                {activeSession.status === 'running' && (
                  <div className="relative flex items-center gap-3 pt-1">
                    <div className="relative z-10 flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-blue-100 dark:bg-blue-950">
                      <span className="h-2 w-2 animate-ping rounded-full bg-blue-500" />
                    </div>
                    <span className="text-[12.5px] text-zinc-500 dark:text-slate-400">
                      {tr.exploringRunning}…
                    </span>
                  </div>
                )}

                {activeSession.status === 'done' && (
                  <div className="relative mt-4 rounded-[12px] border border-emerald-200 bg-emerald-50/70 px-4 py-3.5 dark:border-emerald-900/70 dark:bg-emerald-950/30">
                    <div className="flex items-center gap-2 text-[13.5px] font-bold text-emerald-800 dark:text-emerald-200">
                      <CheckCircleIcon className="h-4.5 w-4.5 shrink-0" strokeWidth={2} />
                      <span>{tr.exploringGeneratedDocs}</span>
                    </div>
                    <div className="mt-1 text-[12px] text-emerald-700/80 dark:text-emerald-300/80">
                      {tr.exploringViewDraftsHint}
                    </div>
                    {activeSession.writtenUris.length > 0 && (
                      <div className="mt-3 flex flex-wrap gap-2">
                        {activeSession.writtenUris.map((uri) => (
                          <button
                            key={uri}
                            type="button"
                            onClick={() => navigate(`/doc?uri=${encodeURIComponent(uri)}`)}
                            className="flex items-center gap-1.5 rounded-[8px] border border-emerald-300/80 bg-white px-2.5 py-1.5 font-mono text-[11.5px] font-medium text-emerald-800 shadow-xs transition-colors hover:border-emerald-400 hover:bg-emerald-50 dark:border-emerald-800 dark:bg-slate-900 dark:text-emerald-200 dark:hover:bg-emerald-950/60"
                          >
                            <DocumentTextIcon className="h-3.5 w-3.5 shrink-0" strokeWidth={1.8} />
                            <span>{getRelativeDocPath(uri)}</span>
                          </button>
                        ))}
                      </div>
                    )}
                  </div>
                )}
              </div>
            </div>

            {!autoScroll && activeSession.status === 'running' && (
              <button
                type="button"
                onClick={jumpToBottom}
                className="absolute bottom-5 left-1/2 flex -translate-x-1/2 items-center gap-1.5 rounded-full border border-[#CBD5E1] bg-white px-3.5 py-1.5 text-[12px] font-medium text-zinc-700 shadow-md transition-colors hover:bg-slate-50 dark:border-slate-600 dark:bg-slate-800 dark:text-slate-100"
              >
                <ArrowDownIcon className="h-3.5 w-3.5" strokeWidth={2} />
                <span>
                  {tr.exploringPausedAutoScroll} · {tr.exploringScrollToBottom}
                </span>
              </button>
            )}
          </div>
        </>
      )}
    </div>
  );
}
