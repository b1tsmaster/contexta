import { useEffect, useState } from 'react';
import { api } from '../lib/api';
import type { RepoView } from '../lib/types';
import { Markdown } from './Markdown';

interface RepoDrawerProps {
  repo: RepoView | null;
  projectSlug?: string;
  onClose: () => void;
  onOpenUri: (uri: string) => void;
  onChanged: () => void;
}

export function RepoDrawer({ repo, projectSlug, onClose, onOpenUri, onChanged }: RepoDrawerProps) {
  const [body, setBody] = useState('');
  const [msg, setMsg] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    if (!repo) return;
    setMsg(null);
    setErr(null);
    void api
      .readDoc(`ctx://repo/${repo.id}/repo.md`)
      .then((d) => setBody(d.body))
      .catch(() => setBody('（暂无 repo.md）'));
  }, [repo]);

  if (!repo) return null;

  const handleMove = async () => {
    const to = repo.storage === 'in_repo' ? 'local' : 'in_repo';
    setErr(null);
    setMsg(null);
    try {
      await api.moveRepoStorage(repo.id, to);
      setMsg(
        to === 'in_repo'
          ? '知识文件已移入仓库 .contexta/，是否提交到 git 由你决定。'
          : '知识文件已移出到本机 ~/.contexta/。',
      );
      onChanged();
    } catch (e) {
      setErr(typeof e === 'object' && e && 'message' in e ? String((e as { message: string }).message) : String(e));
    }
  };

  const handleDetach = async () => {
    if (!projectSlug) return;
    await api.detachRepo(projectSlug, repo.id);
    onChanged();
    onClose();
  };

  return (
    <div className="fixed inset-0 z-40 flex justify-end bg-black/30" onClick={onClose}>
      <div
        className="flex h-full w-[480px] flex-col bg-white shadow-2xl dark:bg-slate-900"
        onClick={(e) => e.stopPropagation()}
      >
        <header className="flex items-center justify-between border-b border-slate-200 px-5 py-4 dark:border-slate-800">
          <div>
            <h2 className="text-base font-semibold">{repo.name}</h2>
            <p className="font-mono text-xs text-slate-400">{repo.id}</p>
          </div>
          <button
            onClick={onClose}
            className="rounded px-2 py-1 text-sm text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-800"
          >
            ✕
          </button>
        </header>

        <div className="flex-1 overflow-y-auto px-5 py-4 space-y-4">
          <div className="space-y-2 rounded-lg bg-slate-50 p-3 text-xs dark:bg-slate-800/60">
            <div>
              <span className="text-slate-500">本机路径：</span>
              <span className="font-mono break-all">{repo.path}</span>
            </div>
            <div>
              <span className="text-slate-500">知识目录：</span>
              <span className="font-mono break-all">{repo.knowledgeRoot}</span>
            </div>
            <div>
              <span className="text-slate-500">存储位置：</span>
              <span className="rounded bg-slate-200 px-1.5 py-0.5 font-medium dark:bg-slate-700">
                {repo.storage === 'in_repo' ? '仓库内 (.contexta/)' : '本地 (~/.contexta/)'}
              </span>
            </div>
          </div>

          {msg && <div className="rounded bg-emerald-50 p-2.5 text-xs text-emerald-700 dark:bg-emerald-950/50 dark:text-emerald-300">{msg}</div>}
          {err && <div className="rounded bg-red-50 p-2.5 text-xs text-red-700 dark:bg-red-950/50 dark:text-red-300">{err}</div>}

          <div className="flex flex-wrap gap-2">
            <button
              onClick={() => void handleMove()}
              className="rounded bg-blue-600 px-3 py-1.5 text-xs text-white hover:bg-blue-700"
            >
              {repo.storage === 'in_repo' ? '移出到本机目录' : '一键移入仓库 .contexta/'}
            </button>
            <button
              onClick={() => void api.revealPath(repo.path)}
              className="rounded border border-slate-300 px-3 py-1.5 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
            >
              在资源管理器中打开
            </button>
            <button
              onClick={() => onOpenUri(`ctx://repo/${repo.id}/repo.md`)}
              className="rounded border border-slate-300 px-3 py-1.5 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
            >
              编辑 repo.md
            </button>
            {projectSlug && (
              <button
                onClick={() => void handleDetach()}
                className="rounded border border-red-300 px-3 py-1.5 text-xs text-red-600 hover:bg-red-50 dark:border-red-800 dark:text-red-400"
              >
                从本项目移除
              </button>
            )}
          </div>

          <div className="border-t border-slate-200 pt-4 dark:border-slate-800">
            <Markdown content={body} onOpenCtx={onOpenUri} />
          </div>
        </div>
      </div>
    </div>
  );
}
