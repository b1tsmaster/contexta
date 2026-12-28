import { useCallback, useEffect, useRef, useState } from 'react';
import { useNavigate } from 'react-router';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import clsx from 'clsx';
import {
  ArrowDownTrayIcon,
  ChevronRightIcon,
} from '@heroicons/react/24/outline';
import { api } from '../../lib/api';
import { t } from '../../lib/i18n';
import { getRelativeDocPath, type KnowledgeBlock } from '../../lib/homeBlocks';

type FoundationSection = 'skills' | 'knowledge';

interface FoundationSplitViewProps {
  blocks: KnowledgeBlock[];
  lang?: string;
  onImported: () => void;
}

interface ToastState {
  tone: 'success' | 'error';
  text: string;
}

function hitTestSection(
  x: number,
  y: number,
  skillsEl: HTMLElement | null,
  knowledgeEl: HTMLElement | null,
): FoundationSection | null {
  if (skillsEl) {
    const r = skillsEl.getBoundingClientRect();
    if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) {
      return 'skills';
    }
  }
  if (knowledgeEl) {
    const r = knowledgeEl.getBoundingClientRect();
    if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) {
      return 'knowledge';
    }
  }
  return null;
}

export function FoundationSplitView({
  blocks,
  lang,
  onImported,
}: FoundationSplitViewProps) {
  const navigate = useNavigate();
  const tr = t(lang);

  const skillsRef = useRef<HTMLElement | null>(null);
  const knowledgeRef = useRef<HTMLElement | null>(null);
  const toastTimerRef = useRef<number | null>(null);

  const [hoverSection, setHoverSection] = useState<FoundationSection | null>(null);
  const [importingSection, setImportingSection] = useState<FoundationSection | null>(null);
  const [toast, setToast] = useState<ToastState | null>(null);

  const showToast = useCallback((next: ToastState) => {
    setToast(next);
    if (toastTimerRef.current !== null) {
      window.clearTimeout(toastTimerRef.current);
    }
    toastTimerRef.current = window.setTimeout(() => {
      setToast(null);
      toastTimerRef.current = null;
    }, 3600);
  }, []);

  useEffect(() => {
    return () => {
      if (toastTimerRef.current !== null) {
        window.clearTimeout(toastTimerRef.current);
      }
    };
  }, []);

  const handleImportPaths = useCallback(
    async (section: FoundationSection, paths: string[]) => {
      if (paths.length === 0) return;
      const sectionLabel =
        section === 'skills' ? tr.foundationSkillsTitle : tr.foundationKnowledgeTitle;
      setImportingSection(section);
      try {
        const res = await api.importFoundationFiles(section, paths);
        if (res.imported.length > 0) {
          let msg = tr.dropImportedToast
            .replace('{n}', String(res.imported.length))
            .replace('{name}', sectionLabel);
          if (res.skipped.length > 0) {
            msg += tr.dropSkippedToast.replace('{n}', String(res.skipped.length));
          }
          showToast({ tone: 'success', text: msg });
          onImported();
        } else if (res.skipped.length > 0) {
          showToast({ tone: 'error', text: res.skipped[0] });
        }
      } catch (err) {
        const msg =
          typeof err === 'object' && err && 'message' in err
            ? String((err as { message: string }).message)
            : String(err);
        showToast({ tone: 'error', text: msg });
      } finally {
        setImportingSection(null);
      }
    },
    [onImported, showToast, tr],
  );

  // Tauri native OS file drag-and-drop
  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;

    try {
      const webview = getCurrentWebview();
      void webview
        .onDragDropEvent((event) => {
          if (cancelled) return;
          const payload = event.payload;
          if (payload.type === 'leave') {
            setHoverSection(null);
            return;
          }
          const dpr = window.devicePixelRatio || 1;
          const x = payload.position.x / dpr;
          const y = payload.position.y / dpr;
          const target = hitTestSection(x, y, skillsRef.current, knowledgeRef.current);

          if (payload.type === 'enter' || payload.type === 'over') {
            setHoverSection(target);
          } else if (payload.type === 'drop') {
            setHoverSection(null);
            if (target && payload.paths.length > 0) {
              void handleImportPaths(target, payload.paths);
            }
          }
        })
        .then((fn) => {
          if (cancelled) {
            fn();
          } else {
            unlisten = fn;
          }
        })
        .catch(() => {
          // Ignore when running outside Tauri webview (e.g. plain browser preview)
        });
    } catch {
      // Ignore outside Tauri
    }

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [handleImportPaths]);

  const skillsBlock = blocks.find((b) => b.kind === 'foundation_skills');
  const knowledgeBlock = blocks.find((b) => b.kind === 'foundation_knowledge');

  const panels: Array<{
    section: FoundationSection;
    ref: React.RefObject<HTMLElement | null>;
    title: string;
    hint: string;
    emptyHint: string;
    block?: KnowledgeBlock;
    detailRoute: string;
    dotClass: string;
    baseTone: string;
    activeTone: string;
    overlayTone: string;
  }> = [
    {
      section: 'skills',
      ref: skillsRef,
      title: tr.foundationSkillsTitle,
      hint: tr.foundationSkillsSub,
      emptyHint: tr.emptySkillsHint,
      block: skillsBlock,
      detailRoute: '/scope?kind=foundation&group=skills',
      dotClass: 'bg-amber-500',
      baseTone:
        'border-[#FDE68A] bg-[#FFFBEB]/65 dark:border-amber-900/60 dark:bg-amber-950/20',
      activeTone:
        'border-amber-400 bg-amber-50/90 ring-2 ring-amber-400/40 dark:border-amber-500 dark:bg-amber-950/45',
      overlayTone:
        'border-amber-400 bg-amber-50/90 text-amber-800 dark:border-amber-500 dark:bg-amber-950/85 dark:text-amber-200',
    },
    {
      section: 'knowledge',
      ref: knowledgeRef,
      title: tr.foundationKnowledgeTitle,
      hint: tr.foundationKnowledgeSub,
      emptyHint: tr.emptyKnowledgeHint,
      block: knowledgeBlock,
      detailRoute: '/scope?kind=foundation&group=knowledge',
      dotClass: 'bg-blue-500',
      baseTone:
        'border-[#E2E6EC] bg-[#F8F9FB]/85 dark:border-slate-800 dark:bg-slate-900/70',
      activeTone:
        'border-blue-400 bg-blue-50/90 ring-2 ring-blue-400/40 dark:border-blue-500 dark:bg-blue-950/45',
      overlayTone:
        'border-blue-400 bg-blue-50/90 text-blue-800 dark:border-blue-500 dark:bg-blue-950/85 dark:text-blue-200',
    },
  ];

  return (
    <div className="relative h-full w-full">
      <div className="grid h-full w-full grid-cols-2 gap-3.5">
        {panels.map((panel) => {
          const docs = panel.block?.docs ?? [];
          const isOver = hoverSection === panel.section;
          const isImporting = importingSection === panel.section;

          return (
            <section
              key={panel.section}
              ref={panel.ref}
              onDragOver={(e) => {
                e.preventDefault();
                setHoverSection(panel.section);
              }}
              onDragLeave={() => {
                setHoverSection((prev) => (prev === panel.section ? null : prev));
              }}
              onDrop={(e) => {
                e.preventDefault();
                setHoverSection(null);
              }}
              className={clsx(
                'relative flex h-full min-w-0 flex-col overflow-hidden rounded-[12px] border p-4 shadow-[0_1px_3px_rgba(15,23,42,0.03)] transition-all dark:shadow-none',
                isOver ? panel.activeTone : panel.baseTone,
              )}
            >
              {/* Header */}
              <button
                type="button"
                onClick={() => navigate(panel.block?.detailRoute ?? panel.detailRoute)}
                className="group mb-3 flex w-full shrink-0 items-center justify-between gap-2 text-left"
              >
                <div className="flex min-w-0 items-center gap-2">
                  <span
                    className={clsx('h-2 w-2 shrink-0 rounded-full', panel.dotClass)}
                    aria-hidden="true"
                  />
                  <span className="truncate text-[15px] font-bold text-zinc-900 transition-colors group-hover:text-blue-600 dark:text-slate-100 dark:group-hover:text-blue-400">
                    {panel.title}
                  </span>
                  <ChevronRightIcon
                    className="h-3.5 w-3.5 shrink-0 -translate-x-0.5 text-zinc-400 opacity-0 transition-all group-hover:translate-x-0 group-hover:text-blue-500 group-hover:opacity-100"
                    strokeWidth={2}
                    aria-hidden="true"
                  />
                </div>

                <span className="shrink-0 rounded-full border border-[#E4E7EC] bg-white px-2.5 py-0.5 text-[11px] font-medium text-zinc-500 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400">
                  {docs.length} {tr.docCountUnit}
                </span>
              </button>

              {/* Body */}
              {docs.length === 0 ? (
                <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-2.5 rounded-[10px] border border-dashed border-slate-300/80 bg-white/45 px-6 text-center dark:border-slate-700 dark:bg-slate-900/35">
                  <ArrowDownTrayIcon
                    className="h-6 w-6 text-slate-400 dark:text-slate-500"
                    strokeWidth={1.6}
                    aria-hidden="true"
                  />
                  <p className="text-[13px] font-medium text-zinc-600 dark:text-slate-300">
                    {panel.emptyHint}
                  </p>
                  <p className="text-[11.5px] text-zinc-400 dark:text-slate-500">
                    {panel.hint}
                  </p>
                </div>
              ) : (
                <>
                  <div className="min-h-0 flex-1 overflow-y-auto pr-0.5">
                    <div className="grid grid-cols-[repeat(auto-fill,minmax(190px,1fr))] gap-2.5">
                      {docs.map((doc) => {
                        const rel = getRelativeDocPath(doc.uri);
                        const isDraft = doc.status === 'draft';

                        return (
                          <button
                            key={doc.uri}
                            type="button"
                            onClick={() =>
                              navigate(`/doc?uri=${encodeURIComponent(doc.uri)}`)
                            }
                            title={doc.summary || rel}
                            className={clsx(
                              'flex min-h-[68px] min-w-0 flex-col justify-between rounded-[9px] border bg-white px-3 py-2.5 text-left transition-colors hover:border-blue-300 hover:bg-blue-50/40 dark:bg-slate-800/90 dark:hover:border-blue-700 dark:hover:bg-slate-800',
                              isDraft
                                ? 'border-dashed border-amber-300 dark:border-amber-700/80'
                                : 'border-[#E4E7EC] dark:border-slate-700',
                            )}
                          >
                            <div className="flex w-full items-center gap-1.5">
                              <span
                                className={clsx(
                                  'h-1.5 w-1.5 shrink-0 rounded-full',
                                  isDraft ? 'bg-amber-400' : panel.dotClass,
                                )}
                                aria-hidden="true"
                              />
                              <span className="truncate text-[13px] font-bold text-zinc-800 dark:text-slate-100">
                                {doc.title}
                              </span>
                            </div>
                            <div className="w-full truncate font-mono text-[11px] text-zinc-400 dark:text-slate-500">
                              {rel}
                            </div>
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  {/* Subtle bottom drop hint */}
                  <div className="mt-3 flex shrink-0 items-center justify-center gap-1.5 rounded-[8px] border border-dashed border-slate-300/70 bg-white/50 px-3 py-1.5 text-[11.5px] text-zinc-400 dark:border-slate-700/80 dark:bg-slate-900/35 dark:text-slate-500">
                    <ArrowDownTrayIcon className="h-3.5 w-3.5 shrink-0" strokeWidth={1.8} aria-hidden="true" />
                    <span className="truncate">
                      {isImporting ? '正在导入…' : panel.hint}
                    </span>
                  </div>
                </>
              )}

              {/* Drag-over overlay */}
              {isOver && (
                <div
                  className={clsx(
                    'pointer-events-none absolute inset-2 z-20 flex flex-col items-center justify-center gap-2 rounded-[10px] border-2 border-dashed backdrop-blur-[2px]',
                    panel.overlayTone,
                  )}
                >
                  <ArrowDownTrayIcon className="h-8 w-8" strokeWidth={1.8} aria-hidden="true" />
                  <span className="text-[14px] font-bold">
                    {tr.dropReleaseHint.replace('{name}', panel.title)}
                  </span>
                </div>
              )}
            </section>
          );
        })}
      </div>

      {/* Transient import toast */}
      {toast && (
        <div
          className={clsx(
            'pointer-events-none fixed bottom-6 left-1/2 z-50 -translate-x-1/2 rounded-full border px-4 py-2 text-[12.5px] font-medium shadow-lg backdrop-blur-sm',
            toast.tone === 'success'
              ? 'border-emerald-200 bg-white/95 text-emerald-700 dark:border-emerald-800 dark:bg-slate-900/95 dark:text-emerald-300'
              : 'border-red-200 bg-white/95 text-red-700 dark:border-red-800 dark:bg-slate-900/95 dark:text-red-300',
          )}
        >
          {toast.text}
        </div>
      )}
    </div>
  );
}
