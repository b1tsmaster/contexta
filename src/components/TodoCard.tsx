import { useState } from 'react';
import { api } from '../lib/api';
import type { Todo } from '../lib/types';
import { Markdown } from './Markdown';

interface TodoCardProps {
  todo: Todo;
  onOpenUri: (uri: string) => void;
  onResolved: () => void;
}

export function TodoCard({ todo, onOpenUri, onResolved }: TodoCardProps) {
  const suggested =
    typeof todo.payload.suggested_path === 'string' ? todo.payload.suggested_path : '';
  const [targetPath, setTargetPath] = useState(suggested);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const primaryUri =
    typeof todo.payload.uri === 'string'
      ? todo.payload.uri
      : Array.isArray(todo.payload.docs) && typeof todo.payload.docs[0] === 'string'
        ? todo.payload.docs[0]
        : null;

  const act = async (action: string, params?: Record<string, string>) => {
    setBusy(true);
    setError(null);
    try {
      await api.resolveTodo(todo.id, action, params);
      onResolved();
    } catch (e) {
      setError(typeof e === 'object' && e && 'message' in e ? String((e as { message: string }).message) : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <article className="rounded-lg border border-slate-200 bg-white p-4 shadow-sm dark:border-slate-800 dark:bg-slate-900">
      <div className="flex items-start justify-between gap-3">
        <div>
          <h3 className="text-sm font-semibold">{todo.title}</h3>
          <p className="mt-0.5 text-xs text-slate-400">
            来源：{todo.createdBy} · {todo.created.slice(0, 19).replace('T', ' ')}
          </p>
        </div>
        <span className="shrink-0 rounded bg-amber-100 px-2 py-0.5 text-[11px] font-medium text-amber-800 dark:bg-amber-950/60 dark:text-amber-300">
          {todo.type === 'foundation_proposal'
            ? '通用知识提议'
            : todo.type === 'repo_init_review'
              ? '初始化待确认'
              : todo.type === 'job_failed'
                ? '任务失败'
                : todo.type}
        </span>
      </div>

      <div className="mt-3 text-slate-700 dark:text-slate-300">
        <Markdown content={todo.body} onOpenCtx={onOpenUri} />
      </div>

      {todo.type === 'foundation_proposal' && (
        <div className="mt-3 flex items-center gap-2 text-xs">
          <span className="shrink-0 text-slate-500">知识技能目标路径：</span>
          <input
            value={targetPath}
            onChange={(e) => setTargetPath(e.target.value)}
            className="flex-1 rounded border border-slate-300 bg-transparent px-2 py-1 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700"
          />
        </div>
      )}

      {error && (
        <div className="mt-2 rounded bg-red-50 px-2.5 py-1.5 text-xs text-red-700 dark:bg-red-950/40 dark:text-red-300">
          {error}
        </div>
      )}

      <div className="mt-4 flex flex-wrap items-center gap-2">
        {todo.type === 'foundation_proposal' && (
          <>
            <button
              disabled={busy}
              onClick={() => void act('accept', { target_path: targetPath })}
              className="rounded bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700 disabled:opacity-50"
            >
              确认移入知识技能
            </button>
            <button
              disabled={busy}
              onClick={() => void act('reject')}
              className="rounded border border-slate-300 px-3 py-1.5 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
            >
              保留在项目
            </button>
          </>
        )}

        {todo.type === 'repo_init_review' && (
          <>
            <button
              disabled={busy}
              onClick={() => void act('accept')}
              className="rounded bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700 disabled:opacity-50"
            >
              确认草稿
            </button>
            <button
              disabled={busy}
              onClick={() => void act('regenerate')}
              className="rounded border border-slate-300 px-3 py-1.5 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
            >
              重新生成
            </button>
          </>
        )}

        {todo.type === 'job_failed' && (
          <button
            disabled={busy}
            onClick={() => void act('retry')}
            className="rounded bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700 disabled:opacity-50"
          >
            重试
          </button>
        )}

        {primaryUri && (
          <button
            onClick={() => onOpenUri(primaryUri)}
            className="rounded border border-slate-300 px-3 py-1.5 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
          >
            查看文档
          </button>
        )}

        <button
          disabled={busy}
          onClick={() => void act('dismiss')}
          className="ml-auto rounded px-3 py-1.5 text-xs text-slate-500 hover:bg-slate-100 hover:text-slate-700 dark:hover:bg-slate-800 dark:hover:text-slate-300"
        >
          忽略
        </button>
      </div>
    </article>
  );
}
