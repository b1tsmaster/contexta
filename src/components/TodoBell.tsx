import { useRef, useState } from 'react';
import { useNavigate } from 'react-router';
import { Popover, PopoverButton, PopoverPanel } from '@headlessui/react';
import clsx from 'clsx';
import { BellIcon } from '@heroicons/react/24/outline';
import { api } from '../lib/api';
import { t } from '../lib/i18n';
import type { Todo } from '../lib/types';
import { useProjectsStore } from '../store/projects';
import { useTodosStore } from '../store/todos';
import { useUiStore } from '../store/ui';
import { OutsidePointerDismiss } from './ui/OutsidePointerDismiss';

function formatRelative(iso: string): string {
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return iso.slice(0, 16).replace('T', ' ');
  const diffMin = Math.max(0, Math.floor((Date.now() - ts) / 60000));
  if (diffMin < 1) return '刚刚';
  if (diffMin < 60) return `${diffMin} 分钟前`;
  const diffH = Math.floor(diffMin / 60);
  if (diffH < 24) return `${diffH} 小时前`;
  return iso.slice(0, 10);
}

interface TodoBellProps {
  todos: Todo[];
  onChanged: () => void;
}

export function TodoBell({ todos, onChanged }: TodoBellProps) {
  const navigate = useNavigate();
  const refreshProjects = useProjectsStore((s) => s.refresh);
  const refreshTodos = useTodosStore((s) => s.refresh);
  const config = useUiStore((s) => s.config);
  const tr = t(config?.ui.language);

  const [busyId, setBusyId] = useState<string | null>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);

  const act = async (todo: Todo, action: string, params?: Record<string, string>) => {
    setBusyId(todo.id);
    try {
      await api.resolveTodo(todo.id, action, params);
      await refreshTodos();
      await refreshProjects();
      onChanged();
    } finally {
      setBusyId(null);
    }
  };

  const dismissAll = async () => {
    setBusyId('__all__');
    try {
      for (const todo of todos) {
        await api.resolveTodo(todo.id, 'dismiss');
      }
      await refreshTodos();
      await refreshProjects();
      onChanged();
    } finally {
      setBusyId(null);
    }
  };

  const openDoc = (uri: string, close: () => void) => {
    close();
    navigate(`/doc?uri=${encodeURIComponent(uri)}`);
  };

  return (
    <Popover className="relative">
      {({ open, close }) => (
        <>
          <OutsidePointerDismiss
            open={open}
            refs={[buttonRef, panelRef]}
            onDismiss={(shouldClose) => {
              if (shouldClose) close();
            }}
          />

          <PopoverButton
            ref={buttonRef}
            aria-label={tr.todosTitle}
            title={tr.todosTitle}
            className={clsx(
              'relative flex h-[34px] w-[34px] items-center justify-center rounded-full border transition-all focus:outline-none active:scale-95',
              open
                ? 'border-blue-600/40 bg-[#EFF6FF] text-blue-700 dark:bg-blue-950/60 dark:text-blue-300'
                : 'border-transparent text-zinc-600 hover:bg-black/[0.06] hover:text-zinc-900 dark:text-slate-300 dark:hover:bg-white/[0.08] dark:hover:text-white',
            )}
          >
            <BellIcon className="h-[18px] w-[18px]" strokeWidth={1.6} aria-hidden="true" />

            {todos.length > 0 && (
              <span className="absolute -right-1 -top-1 flex h-[17px] min-w-[17px] items-center justify-center rounded-full border-2 border-[var(--ctx-window-bg)] bg-[#D97706] px-1 text-[10px] font-bold leading-none text-white">
                {todos.length > 99 ? '99+' : todos.length}
              </span>
            )}
          </PopoverButton>

          <PopoverPanel
            ref={panelRef}
            modal={false}
            transition
            className="absolute right-0 top-[calc(100%+10px)] z-40 w-[436px] max-w-[calc(100vw-32px)] origin-top-right overflow-hidden rounded-[14px] border border-[#E4E7EC] bg-white shadow-[0_16px_36px_rgba(15,23,42,0.11),0_2px_8px_rgba(15,23,42,0.04)] transition duration-100 ease-out focus:outline-none data-closed:scale-95 data-closed:opacity-0 dark:border-slate-700 dark:bg-slate-900"
          >
            {/* Header */}
            <div className="flex items-center justify-between border-b border-[#EEF0F4] px-4.5 py-3.5 dark:border-slate-800">
              <div className="flex items-center gap-2">
                <span className="text-sm font-bold text-zinc-900 dark:text-slate-100">
                  {tr.todosTitle}
                </span>
                {todos.length > 0 && (
                  <span className="rounded-full bg-[#FEF3C7] px-2 py-0.5 text-[11px] font-bold leading-none text-[#B45309] dark:bg-amber-900/50 dark:text-amber-200">
                    {todos.length}
                  </span>
                )}
              </div>
              {todos.length > 0 && (
                <button
                  type="button"
                  disabled={busyId === '__all__'}
                  onClick={() => void dismissAll()}
                  className="text-xs text-slate-500 hover:text-zinc-900 disabled:opacity-50 dark:text-slate-400 dark:hover:text-slate-200"
                >
                  {tr.dismissAll}
                </button>
              )}
            </div>

            {/* List */}
            <div className="max-h-[460px] divide-y divide-[#EEF0F4] overflow-y-auto dark:divide-slate-800">
              {todos.length === 0 ? (
                <div className="px-6 py-10 text-center text-xs text-slate-400">
                  {tr.noTodos}
                </div>
              ) : (
                todos.map((todo) => {
                  const isProposal = todo.type === 'foundation_proposal';
                  const isRepoInit = todo.type === 'repo_init_review';
                  const isJobFailed = todo.type === 'job_failed';
                  const targetUri =
                    typeof todo.payload.uri === 'string' ? todo.payload.uri : null;
                  const draftDocs = Array.isArray(todo.payload.docs)
                    ? (todo.payload.docs as string[])
                    : [];
                  const suggestedPath =
                    typeof todo.payload.suggested_path === 'string'
                      ? todo.payload.suggested_path
                      : '';
                  const busy = busyId === todo.id || busyId === '__all__';

                  return (
                    <div key={todo.id} className="space-y-2 px-4.5 py-3.5">
                      <div className="flex items-center justify-between gap-2">
                        <span
                          className={clsx(
                            'inline-flex items-center gap-1.5 rounded-[6px] border px-2 py-0.5 text-[11px] font-bold',
                            isProposal
                              ? 'border-[#FDE68A] bg-[#FFFBEB] text-[#92400E] dark:border-amber-800 dark:bg-amber-950/40 dark:text-amber-300'
                              : isRepoInit
                                ? 'border-[#BFDBFE] bg-[#EFF6FF] text-[#1D4ED8] dark:border-blue-800 dark:bg-blue-950/40 dark:text-blue-300'
                                : isJobFailed
                                  ? 'border-red-200 bg-red-50 text-red-700 dark:border-red-900 dark:bg-red-950/40 dark:text-red-300'
                                  : 'border-slate-200 bg-slate-50 text-slate-600 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300',
                          )}
                        >
                          <span
                            className={clsx(
                              'inline-block h-1.5 w-1.5 rounded-full',
                              isProposal
                                ? 'bg-[#D97706]'
                                : isRepoInit
                                  ? 'bg-blue-600'
                                  : isJobFailed
                                    ? 'bg-red-500'
                                    : 'bg-slate-400',
                            )}
                          />
                          {isProposal
                            ? tr.tagProposal
                            : isRepoInit
                              ? tr.tagRepoInit
                              : isJobFailed
                                ? tr.tagJobFailed
                                : tr.tagDefault}
                        </span>
                        <span className="text-[11px] text-slate-400">
                          {todo.createdBy} · {formatRelative(todo.created)}
                        </span>
                      </div>

                      <div className="text-[13px] font-bold leading-snug text-zinc-900 dark:text-slate-100">
                        {todo.title}
                      </div>

                      {isProposal && suggestedPath && (
                        <div className="font-mono text-[11px] text-slate-500 dark:text-slate-400">
                          {suggestedPath}
                        </div>
                      )}

                      {isJobFailed && typeof todo.payload.error === 'string' && (
                        <div className="text-xs text-red-600 dark:text-red-400">
                          {todo.payload.error}
                        </div>
                      )}

                      <div className="flex items-center justify-between gap-2 pt-1">
                        <div>
                          {targetUri && (
                            <button
                              type="button"
                              onClick={() => openDoc(targetUri, close)}
                              className="text-xs font-bold text-blue-600 hover:underline dark:text-blue-400"
                            >
                              {tr.viewDoc}
                            </button>
                          )}
                          {!targetUri && draftDocs.length > 0 && (
                            <button
                              type="button"
                              onClick={() => openDoc(draftDocs[0], close)}
                              className="text-xs font-bold text-blue-600 hover:underline dark:text-blue-400"
                            >
                              {tr.viewDrafts} ({draftDocs.length})
                            </button>
                          )}
                        </div>

                        <div className="flex items-center gap-1.5">
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() => void act(todo, 'dismiss')}
                            className="rounded-[6px] bg-[#F4F6F9] px-2.5 py-1 text-[11px] text-slate-600 hover:bg-slate-200 disabled:opacity-50 dark:bg-slate-800 dark:text-slate-300 dark:hover:bg-slate-700"
                          >
                            {tr.ignore}
                          </button>

                          {isProposal && (
                            <>
                              <button
                                type="button"
                                disabled={busy}
                                onClick={() => void act(todo, 'reject')}
                                className="rounded-[6px] border border-[#D4D8DF] bg-white px-2.5 py-1 text-[11px] text-zinc-700 hover:bg-slate-50 disabled:opacity-50 dark:border-slate-600 dark:bg-slate-800 dark:text-slate-200"
                              >
                                {tr.keepInProject}
                              </button>
                              <button
                                type="button"
                                disabled={busy}
                                onClick={() =>
                                  void act(
                                    todo,
                                    'accept',
                                    suggestedPath ? { target_path: suggestedPath } : undefined,
                                  )
                                }
                                className="rounded-[6px] bg-blue-600 px-3 py-1 text-[11px] font-bold text-white hover:bg-blue-700 disabled:opacity-50"
                              >
                                {tr.acceptMove}
                              </button>
                            </>
                          )}

                          {isRepoInit && (
                            <>
                              <button
                                type="button"
                                disabled={busy}
                                onClick={() => void act(todo, 'regenerate')}
                                className="rounded-[6px] border border-[#D4D8DF] bg-white px-2.5 py-1 text-[11px] text-zinc-700 hover:bg-slate-50 disabled:opacity-50 dark:border-slate-600 dark:bg-slate-800 dark:text-slate-200"
                              >
                                {tr.regenerate}
                              </button>
                              <button
                                type="button"
                                disabled={busy}
                                onClick={() => void act(todo, 'accept')}
                                className="rounded-[6px] bg-blue-600 px-3 py-1 text-[11px] font-bold text-white hover:bg-blue-700 disabled:opacity-50"
                              >
                                {tr.confirm}
                              </button>
                            </>
                          )}

                          {isJobFailed && (
                            <button
                              type="button"
                              disabled={busy}
                              onClick={() => void act(todo, 'retry')}
                              className="rounded-[6px] bg-blue-600 px-3 py-1 text-[11px] font-bold text-white hover:bg-blue-700 disabled:opacity-50"
                            >
                              {tr.retry}
                            </button>
                          )}
                        </div>
                      </div>
                    </div>
                  );
                })
              )}
            </div>
          </PopoverPanel>
        </>
      )}
    </Popover>
  );
}
