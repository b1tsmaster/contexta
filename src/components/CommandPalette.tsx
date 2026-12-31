import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate } from 'react-router';
import { Dialog, DialogBackdrop, DialogPanel } from '@headlessui/react';
import clsx from 'clsx';
import {
  ClockIcon,
  Cog6ToothIcon,
  CommandLineIcon,
  DocumentTextIcon,
  FolderOpenIcon,
  MagnifyingGlassIcon,
  SparklesIcon,
  Square3Stack3DIcon,
  XMarkIcon,
} from '@heroicons/react/24/outline';
import { api } from '../lib/api';
import { t } from '../lib/i18n';
import type { SearchHit } from '../lib/types';
import { useProjectsStore } from '../store/projects';
import { FOUNDATION_KEY, useUiStore } from '../store/ui';

const RECENT_KEY = 'contexta:recent-searches';
const MAX_RECENT = 5;

function loadRecent(): string[] {
  try {
    const raw = localStorage.getItem(RECENT_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((x): x is string => typeof x === 'string' && x.trim().length > 0).slice(0, MAX_RECENT);
  } catch {
    return [];
  }
}

function saveRecent(list: string[]) {
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(list.slice(0, MAX_RECENT)));
  } catch {
    // ignore storage quota errors
  }
}

type PaletteItem =
  | {
      id: string;
      kind: 'recent';
      label: string;
      query: string;
    }
  | {
      id: string;
      kind: 'command';
      label: string;
      badge: string;
      badgeTone: 'blue' | 'amber' | 'sky' | 'emerald' | 'slate';
      keywords: string;
      icon: 'foundation' | 'skills' | 'knowledge' | 'project' | 'settings' | 'command' | 'folder';
      run: () => void | Promise<void>;
    }
  | {
      id: string;
      kind: 'doc';
      label: string;
      sub?: string;
      uri: string;
      badge: string;
      badgeTone: 'amber' | 'sky' | 'emerald' | 'blue';
      run: () => void;
    };

const BADGE_CLASS: Record<'blue' | 'amber' | 'sky' | 'emerald' | 'slate', string> = {
  blue: 'bg-blue-600 text-white',
  amber: 'bg-amber-500 text-white',
  sky: 'bg-sky-600 text-white',
  emerald: 'bg-emerald-600 text-white',
  slate: 'bg-slate-600 text-white',
};

function getDocBadge(uri: string, tr: ReturnType<typeof t>): {
  badge: string;
  badgeTone: 'amber' | 'sky' | 'emerald' | 'blue';
} {
  if (uri.startsWith('ctxa://foundation/skills/')) {
    return { badge: tr.badgeSkill, badgeTone: 'amber' };
  }
  if (uri.startsWith('ctxa://foundation/')) {
    return { badge: tr.badgeKnowledge, badgeTone: 'sky' };
  }
  if (uri.startsWith('ctxa://repo/')) {
    return { badge: tr.badgeRepo, badgeTone: 'emerald' };
  }
  return { badge: tr.badgeProject, badgeTone: 'blue' };
}

function CommandIcon({ name }: { name: Extract<PaletteItem, { kind: 'command' }>['icon'] }) {
  const cls = 'h-3.5 w-3.5 shrink-0';
  switch (name) {
    case 'foundation':
      return <Square3Stack3DIcon className={cls} strokeWidth={2} />;
    case 'skills':
      return <SparklesIcon className={cls} strokeWidth={2} />;
    case 'knowledge':
      return <DocumentTextIcon className={cls} strokeWidth={2} />;
    case 'settings':
      return <Cog6ToothIcon className={cls} strokeWidth={2} />;
    case 'folder':
      return <FolderOpenIcon className={cls} strokeWidth={2} />;
    case 'project':
    case 'command':
    default:
      return <CommandLineIcon className={cls} strokeWidth={2} />;
  }
}

export function CommandPalette() {
  const navigate = useNavigate();
  const { projects } = useProjectsStore();
  const {
    paletteOpen,
    setPaletteOpen,
    togglePalette,
    setActiveProject,
    config,
  } = useUiStore();
  const tr = t(config?.ui.language);

  const [query, setQuery] = useState('');
  const [recent, setRecent] = useState<string[]>(() => loadRecent());
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [searching, setSearching] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const [toast, setToast] = useState<string | null>(null);

  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);

  const close = useCallback(() => {
    setPaletteOpen(false);
  }, [setPaletteOpen]);

  const recordSearch = useCallback((term: string) => {
    const trimmed = term.trim();
    if (!trimmed || trimmed.startsWith('>')) return;
    setRecent((prev) => {
      const next = [trimmed, ...prev.filter((x) => x !== trimmed)].slice(0, MAX_RECENT);
      saveRecent(next);
      return next;
    });
  }, []);

  const removeRecent = useCallback((term: string) => {
    setRecent((prev) => {
      const next = prev.filter((x) => x !== term);
      saveRecent(next);
      return next;
    });
  }, []);

  // Global Ctrl+K / Cmd+K hotkey
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        togglePalette();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [togglePalette]);

  // Reset and autofocus whenever opened
  useEffect(() => {
    if (!paletteOpen) return;
    setQuery('');
    setHits([]);
    setActiveIndex(0);
    setToast(null);
    const id = window.setTimeout(() => {
      inputRef.current?.focus();
    }, 10);
    return () => window.clearTimeout(id);
  }, [paletteOpen]);

  const isCommandMode = query.trimStart().startsWith('>');
  const normalizedQuery = (isCommandMode ? query.trimStart().slice(1) : query).trim();

  // Debounced document search
  useEffect(() => {
    if (!paletteOpen || isCommandMode || !normalizedQuery) {
      setHits([]);
      setSearching(false);
      return;
    }

    let cancelled = false;
    setSearching(true);
    const timer = window.setTimeout(() => {
      void api
        .search(normalizedQuery, ['foundation', 'project', 'repo'])
        .then((res) => {
          if (!cancelled) {
            setHits(res);
            setSearching(false);
          }
        })
        .catch(() => {
          if (!cancelled) {
            setHits([]);
            setSearching(false);
          }
        });
    }, 120);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [paletteOpen, isCommandMode, normalizedQuery]);

  const commands = useMemo<Extract<PaletteItem, { kind: 'command' }>[]>(() => {
    const list: Extract<PaletteItem, { kind: 'command' }>[] = [
      {
        id: 'cmd:foundation',
        kind: 'command',
        label: tr.cmdOpenFoundation,
        badge: tr.badgeCmd,
        badgeTone: 'amber',
        keywords: '知识技能 foundation home 首页',
        icon: 'foundation',
        run: () => {
          setActiveProject(FOUNDATION_KEY);
          navigate('/');
          close();
        },
      },
      {
        id: 'cmd:skills',
        kind: 'command',
        label: tr.cmdOpenSkills,
        badge: tr.badgeSkill,
        badgeTone: 'amber',
        keywords: '技能 skills foundation',
        icon: 'skills',
        run: () => {
          navigate('/scope?kind=foundation&group=skills');
          close();
        },
      },
      {
        id: 'cmd:knowledge',
        kind: 'command',
        label: tr.cmdOpenKnowledge,
        badge: tr.badgeKnowledge,
        badgeTone: 'sky',
        keywords: '知识 knowledge docs foundation',
        icon: 'knowledge',
        run: () => {
          navigate('/scope?kind=foundation&group=knowledge');
          close();
        },
      },
      {
        id: 'cmd:settings',
        kind: 'command',
        label: tr.cmdOpenSettings,
        badge: tr.badgeSettings,
        badgeTone: 'slate',
        keywords: '设置 settings preferences config 主题 端口',
        icon: 'settings',
        run: () => {
          navigate('/settings');
          close();
        },
      },
      {
        id: 'cmd:copy-mcp-url',
        kind: 'command',
        label: tr.cmdCopyMcpUrl,
        badge: tr.badgeCmd,
        badgeTone: 'blue',
        keywords: 'mcp http url endpoint 复制 端点',
        icon: 'command',
        run: async () => {
          const snippets = await api.getMcpSnippets();
          await navigator.clipboard.writeText(snippets.httpUrl);
          setToast(tr.cmdCopied);
          window.setTimeout(() => close(), 450);
        },
      },
      {
        id: 'cmd:copy-agent-rules',
        kind: 'command',
        label: tr.cmdCopyAgentRules,
        badge: tr.badgeCmd,
        badgeTone: 'blue',
        keywords: 'agent rules prompt 复制 规则 claude codex',
        icon: 'command',
        run: async () => {
          const snippets = await api.getMcpSnippets();
          await navigator.clipboard.writeText(snippets.agentRules);
          setToast(tr.cmdCopied);
          window.setTimeout(() => close(), 450);
        },
      },
      {
        id: 'cmd:open-data-dir',
        kind: 'command',
        label: tr.cmdOpenDataDir,
        badge: tr.badgeCmd,
        badgeTone: 'slate',
        keywords: 'data dir folder open 打开 数据目录',
        icon: 'folder',
        run: async () => {
          const info = await api.getAppInfo();
          await api.revealPath(info.home);
          close();
        },
      },
    ];

    for (const p of projects) {
      list.push({
        id: `cmd:project:${p.slug}`,
        kind: 'command',
        label: tr.cmdSwitchProject.replace('{name}', p.name),
        badge: tr.badgeProject,
        badgeTone: 'emerald',
        keywords: `project 项目 ${p.name} ${p.slug}`,
        icon: 'project',
        run: () => {
          setActiveProject(p.slug);
          navigate('/');
          close();
        },
      });
    }

    return list;
  }, [projects, tr, navigate, close, setActiveProject]);

  const sections = useMemo(() => {
    const lower = normalizedQuery.toLowerCase();
    const out: Array<{ title: string; items: PaletteItem[] }> = [];

    if (!normalizedQuery && !isCommandMode) {
      if (recent.length > 0) {
        out.push({
          title: tr.recentSearches,
          items: recent.map((term) => ({
            id: `recent:${term}`,
            kind: 'recent',
            label: term,
            query: term,
          })),
        });
      }
      out.push({
        title: tr.suggestedSection,
        items: commands.slice(0, 6),
      });
      return out;
    }

    const matchedCommands = lower
      ? commands.filter(
          (c) =>
            c.label.toLowerCase().includes(lower) ||
            c.keywords.toLowerCase().includes(lower),
        )
      : commands;

    if (matchedCommands.length > 0) {
      out.push({
        title: tr.commandsSection,
        items: matchedCommands,
      });
    }

    if (!isCommandMode && hits.length > 0) {
      out.push({
        title: tr.filesSection,
        items: hits.map((h) => {
          const { badge, badgeTone } = getDocBadge(h.uri, tr);
          return {
            id: `doc:${h.uri}`,
            kind: 'doc',
            label: h.title,
            sub: h.summary || h.snippet,
            uri: h.uri,
            badge,
            badgeTone,
            run: () => {
              recordSearch(normalizedQuery);
              navigate(`/doc?uri=${encodeURIComponent(h.uri)}`);
              close();
            },
          };
        }),
      });
    }

    return out;
  }, [normalizedQuery, isCommandMode, recent, commands, hits, tr, navigate, close, recordSearch]);

  const flatItems = useMemo(() => sections.flatMap((s) => s.items), [sections]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query, hits.length]);

  useEffect(() => {
    const el = listRef.current?.querySelector(`[data-palette-idx="${activeIndex}"]`);
    if (el instanceof HTMLElement) {
      el.scrollIntoView({ block: 'nearest' });
    }
  }, [activeIndex]);

  const runItem = useCallback(
    (item: PaletteItem | undefined) => {
      if (!item) return;
      if (item.kind === 'recent') {
        setQuery(item.query);
        inputRef.current?.focus();
        return;
      }
      void item.run();
    },
    [],
  );

  const handleInputKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (flatItems.length === 0) return;
      setActiveIndex((prev) => (prev + 1) % flatItems.length);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (flatItems.length === 0) return;
      setActiveIndex((prev) => (prev - 1 + flatItems.length) % flatItems.length);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (flatItems.length > 0) {
        runItem(flatItems[activeIndex]);
      }
    }
  };

  let runningIdx = 0;

  return (
    <Dialog open={paletteOpen} onClose={close} className="relative z-50">
      <DialogBackdrop
        transition
        className="fixed inset-0 bg-slate-900/45 backdrop-blur-[1.5px] transition duration-100 ease-out data-closed:opacity-0"
      />

      <div className="fixed inset-0 flex items-start justify-center px-4 pt-[72px]">
        <DialogPanel
          transition
          className="flex max-h-[min(560px,calc(100vh-110px))] w-full max-w-[660px] flex-col overflow-hidden rounded-[12px] border border-slate-200 bg-white shadow-[0_24px_60px_rgba(15,23,42,0.28)] transition duration-100 ease-out data-closed:scale-95 data-closed:opacity-0 dark:border-slate-700 dark:bg-slate-900"
        >
        {/* Top search input */}
        <div className="shrink-0 px-4 pb-2 pt-3.5">
          <div className="flex items-center gap-2.5 rounded-[8px] border border-blue-500 bg-white px-3 py-2 ring-2 ring-blue-500/15 dark:border-blue-400 dark:bg-slate-950">
            <MagnifyingGlassIcon
              className="h-4.5 w-4.5 shrink-0 text-slate-400"
              strokeWidth={2}
              aria-hidden="true"
            />
            <input
              ref={inputRef}
              autoFocus
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={handleInputKeyDown}
              placeholder={tr.searchPlaceholder}
              className="min-w-0 flex-1 bg-transparent text-[14px] text-zinc-900 outline-none placeholder:text-slate-400 dark:text-slate-100"
            />
            {isCommandMode ? (
              <span className="shrink-0 rounded-md bg-blue-50 px-2 py-0.5 text-[11px] font-semibold text-blue-600 dark:bg-blue-950/60 dark:text-blue-300">
                {tr.badgeCmd}
              </span>
            ) : query ? (
              <button
                type="button"
                onClick={() => {
                  setQuery('');
                  inputRef.current?.focus();
                }}
                aria-label="Clear"
                className="flex h-5 w-5 shrink-0 items-center justify-center rounded text-slate-400 hover:bg-slate-100 hover:text-slate-600 dark:hover:bg-slate-800"
              >
                <XMarkIcon className="h-3.5 w-3.5" strokeWidth={2} />
              </button>
            ) : (
              <button
                type="button"
                onClick={() => {
                  setQuery('>');
                  inputRef.current?.focus();
                }}
                className="flex shrink-0 items-center gap-1 rounded-md border border-slate-200 bg-slate-50 px-2 py-0.5 text-[11px] font-medium text-slate-500 transition-colors hover:bg-slate-100 hover:text-slate-700 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400"
              >
                <span>&gt;</span>
                <span>{tr.badgeCmd}</span>
              </button>
            )}
          </div>
        </div>

        {/* Results body */}
        <div ref={listRef} className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
          {toast ? (
            <div className="flex items-center justify-center py-10 text-[13px] font-medium text-emerald-600 dark:text-emerald-400">
              {toast}
            </div>
          ) : sections.length === 0 ? (
            <div className="flex items-center justify-center py-12 text-[13px] text-slate-400">
              {searching ? tr.searchingHint : tr.noSearchResults}
            </div>
          ) : (
            sections.map((section) => (
              <div key={section.title} className="mt-1.5">
                <div className="px-3 py-1.5 text-[11.5px] font-medium text-slate-400 dark:text-slate-500">
                  {section.title}
                </div>
                <div className="space-y-0.5">
                  {section.items.map((item) => {
                    const idx = runningIdx++;
                    const active = idx === activeIndex;

                    if (item.kind === 'recent') {
                      return (
                        <div
                          key={item.id}
                          data-palette-idx={idx}
                          onMouseEnter={() => setActiveIndex(idx)}
                          onClick={() => runItem(item)}
                          className={clsx(
                            'flex cursor-pointer items-center justify-between gap-2 rounded-[7px] px-3 py-2 text-[13.5px] transition-colors',
                            active
                              ? 'bg-[#EEF5FF] text-blue-700 dark:bg-blue-950/60 dark:text-blue-300'
                              : 'text-zinc-800 hover:bg-slate-50 dark:text-slate-200 dark:hover:bg-slate-800/60',
                          )}
                        >
                          <div className="flex min-w-0 items-center gap-2.5">
                            <ClockIcon
                              className="h-4.5 w-4.5 shrink-0 opacity-75"
                              strokeWidth={1.8}
                              aria-hidden="true"
                            />
                            <span className="truncate font-medium">{item.label}</span>
                          </div>
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              removeRecent(item.query);
                            }}
                            aria-label="Remove recent search"
                            className="flex h-6 w-6 shrink-0 items-center justify-center rounded text-slate-400 opacity-70 hover:bg-blue-100 hover:text-blue-700 hover:opacity-100 dark:hover:bg-slate-700"
                          >
                            <XMarkIcon className="h-3.5 w-3.5" strokeWidth={2} />
                          </button>
                        </div>
                      );
                    }

                    if (item.kind === 'command') {
                      return (
                        <button
                          key={item.id}
                          type="button"
                          data-palette-idx={idx}
                          onMouseEnter={() => setActiveIndex(idx)}
                          onClick={() => runItem(item)}
                          className={clsx(
                            'flex w-full items-center gap-2.5 rounded-[7px] px-3 py-2 text-left text-[13.5px] transition-colors',
                            active
                              ? 'bg-[#EEF5FF] text-blue-700 dark:bg-blue-950/60 dark:text-blue-300'
                              : 'text-zinc-800 hover:bg-slate-50 dark:text-slate-200 dark:hover:bg-slate-800/60',
                          )}
                        >
                          <span
                            className={clsx(
                              'inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-[10.5px] font-bold leading-none',
                              BADGE_CLASS[item.badgeTone],
                            )}
                          >
                            <CommandIcon name={item.icon} />
                            <span>{item.badge}</span>
                          </span>
                          <span className="truncate font-medium">{item.label}</span>
                        </button>
                      );
                    }

                    return (
                      <button
                        key={item.id}
                        type="button"
                        data-palette-idx={idx}
                        onMouseEnter={() => setActiveIndex(idx)}
                        onClick={() => runItem(item)}
                        className={clsx(
                          'flex w-full items-center gap-2.5 rounded-[7px] px-3 py-2 text-left transition-colors',
                          active
                            ? 'bg-[#EEF5FF] text-blue-700 dark:bg-blue-950/60 dark:text-blue-300'
                            : 'text-zinc-800 hover:bg-slate-50 dark:text-slate-200 dark:hover:bg-slate-800/60',
                        )}
                      >
                        <span
                          className={clsx(
                            'inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-[10.5px] font-bold leading-none',
                            BADGE_CLASS[item.badgeTone],
                          )}
                        >
                          <span>{item.badge}</span>
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-[13.5px] font-semibold">
                            {item.label}
                          </div>
                          {item.sub && (
                            <div className="truncate text-[11.5px] text-slate-400 dark:text-slate-500">
                              {item.sub}
                            </div>
                          )}
                        </div>
                        <span className="hidden shrink-0 truncate font-mono text-[10.5px] text-slate-400 sm:inline">
                          {item.uri.replace(/^ctx:\/\//, '')}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>
            ))
          )}
        </div>

        {/* Footer keyboard hints */}
        <div className="flex shrink-0 items-center justify-between border-t border-slate-100 bg-slate-50/70 px-4 py-2 text-[11.5px] text-slate-500 dark:border-slate-800 dark:bg-slate-900/90 dark:text-slate-400">
          <div className="flex flex-wrap items-center gap-3">
            <span className="inline-flex items-center gap-1.5">
              <kbd className="inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-blue-600 px-1.5 text-[10px] font-bold text-white">
                ↵
              </kbd>
              <span>{tr.paletteOpenHint}</span>
            </span>
            <span className="inline-flex items-center gap-1.5">
              <kbd className="inline-flex h-5 items-center justify-center rounded-full bg-blue-600 px-1.5 text-[10px] font-bold text-white">
                ↑↓
              </kbd>
              <span>{tr.paletteNavigateHint}</span>
            </span>
            <span className="inline-flex items-center gap-1.5">
              <kbd className="inline-flex h-5 items-center justify-center rounded-full bg-blue-600 px-1.5 text-[10px] font-bold text-white">
                ESC
              </kbd>
              <span>{tr.paletteCloseHint}</span>
            </span>
            <span className="inline-flex items-center gap-1.5">
              <kbd className="inline-flex h-5 items-center justify-center rounded-full bg-blue-600 px-1.5 text-[10px] font-bold text-white">
                &gt;
              </kbd>
              <span>{tr.paletteCmdModeHint}</span>
            </span>
          </div>

          {searching && (
            <span className="shrink-0 text-[11px] text-blue-600 dark:text-blue-400">
              {tr.searchingHint}
            </span>
          )}
        </div>
        </DialogPanel>
      </div>
    </Dialog>
  );
}
