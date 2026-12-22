import { useState } from 'react';
import { NavLink, useNavigate } from 'react-router';
import clsx from 'clsx';
import { api } from '../lib/api';
import { useProjectsStore } from '../store/projects';
import { useLlmStore } from '../store/llm';

export function Sidebar() {
  const { projects, ungrouped, refresh } = useProjectsStore();
  const llmStatus = useLlmStore((s) => s.status);
  const navigate = useNavigate();
  const [creating, setCreating] = useState(false);
  const [newName, setNewName] = useState('');

  const handleCreate = async () => {
    const trimmed = newName.trim();
    if (!trimmed) return;
    const p = await api.createProject(trimmed);
    setNewName('');
    setCreating(false);
    await refresh();
    navigate(`/project/${p.slug}`);
  };

  const dotColor =
    llmStatus.state === 'ready'
      ? 'bg-emerald-500'
      : llmStatus.state === 'starting' || llmStatus.state === 'stopping'
        ? 'bg-amber-400 animate-pulse'
        : llmStatus.state === 'error'
          ? 'bg-red-500'
          : 'bg-slate-400';

  const statusText =
    llmStatus.state === 'ready'
      ? '本地模型就绪'
      : llmStatus.state === 'starting'
        ? '正在启动...'
        : llmStatus.state === 'stopping'
          ? '正在停止...'
          : llmStatus.state === 'error'
            ? '模型错误'
            : '模型已停止';

  const linkClass = ({ isActive }: { isActive: boolean }) =>
    clsx(
      'flex items-center justify-between rounded-md px-2.5 py-1.5 text-sm transition-colors',
      isActive
        ? 'bg-blue-50 text-blue-700 font-medium dark:bg-blue-950/60 dark:text-blue-300'
        : 'text-slate-700 hover:bg-slate-200/70 dark:text-slate-300 dark:hover:bg-slate-800',
    );

  return (
    <aside className="flex h-screen w-[220px] shrink-0 flex-col border-r border-slate-200 bg-slate-100/80 dark:border-slate-800 dark:bg-slate-900">
      <div className="flex items-center gap-2 px-4 py-4">
        <div className="flex h-7 w-7 items-center justify-center rounded-lg bg-blue-600 text-xs font-bold text-white">
          C
        </div>
        <span className="text-base font-semibold tracking-tight">Contexta</span>
      </div>

      <nav className="flex-1 overflow-y-auto px-2.5 space-y-4">
        <div>
          <NavLink to="/foundation" className={linkClass}>
            <span>🧱 基石层</span>
          </NavLink>
        </div>

        <div className="space-y-1">
          <div className="flex items-center justify-between px-2.5 text-[11px] font-semibold uppercase tracking-wider text-slate-500">
            <span>项目</span>
          </div>
          {projects.map((p) => (
            <NavLink key={p.slug} to={`/project/${p.slug}`} className={linkClass}>
              <span className="truncate">{p.name}</span>
              {p.pendingTodos > 0 && (
                <span className="ml-2 rounded-full bg-amber-500 px-1.5 py-0.5 text-[10px] font-semibold leading-none text-white">
                  {p.pendingTodos}
                </span>
              )}
            </NavLink>
          ))}

          {creating ? (
            <div className="mt-1 space-y-1.5 rounded-md bg-white p-2 shadow-sm dark:bg-slate-800">
              <input
                autoFocus
                value={newName}
                onChange={(e) => setNewName(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') void handleCreate();
                  if (e.key === 'Escape') setCreating(false);
                }}
                placeholder="输入项目名称"
                className="w-full rounded border border-slate-300 bg-transparent px-2 py-1 text-xs outline-none focus:border-blue-500 dark:border-slate-600"
              />
              <div className="flex justify-end gap-1.5">
                <button
                  onClick={() => setCreating(false)}
                  className="rounded px-2 py-0.5 text-xs text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-700"
                >
                  取消
                </button>
                <button
                  onClick={() => void handleCreate()}
                  className="rounded bg-blue-600 px-2 py-0.5 text-xs text-white hover:bg-blue-700"
                >
                  创建
                </button>
              </div>
            </div>
          ) : (
            <button
              onClick={() => setCreating(true)}
              className="flex w-full items-center gap-1.5 rounded-md px-2.5 py-1.5 text-sm text-slate-500 hover:bg-slate-200/70 hover:text-slate-700 dark:text-slate-400 dark:hover:bg-slate-800"
            >
              <span>+ 新建项目</span>
            </button>
          )}
        </div>

        {ungrouped.length > 0 && (
          <div>
            <NavLink to="/ungrouped" className={linkClass}>
              <span>未分组仓库</span>
              <span className="text-xs text-slate-400">{ungrouped.length}</span>
            </NavLink>
          </div>
        )}
      </nav>

      <div className="border-t border-slate-200 p-2.5 dark:border-slate-800">
        <NavLink to="/settings" className={linkClass}>
          <span className="flex items-center gap-2 truncate">
            <span className={clsx('inline-block h-2 w-2 rounded-full shrink-0', dotColor)} />
            <span className="truncate text-xs">{statusText}</span>
          </span>
          <span className="text-xs">⚙️</span>
        </NavLink>
      </div>
    </aside>
  );
}
