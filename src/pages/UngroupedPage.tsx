import { useState } from 'react';
import { api } from '../lib/api';
import type { RepoView } from '../lib/types';
import { useProjectsStore } from '../store/projects';
import { RepoDrawer } from '../components/RepoDrawer';
import { DocDrawer } from '../components/DocDrawer';

export function UngroupedPage() {
  const { ungrouped, projects, refresh } = useProjectsStore();
  const [activeRepo, setActiveRepo] = useState<RepoView | null>(null);
  const [openUri, setOpenUri] = useState<string | null>(null);

  return (
    <div className="flex h-screen flex-col">
      <header className="border-b border-slate-200 bg-white px-6 py-3.5 dark:border-slate-800 dark:bg-slate-900">
        <h1 className="text-lg font-semibold">未分组仓库</h1>
      </header>
      <main className="flex-1 overflow-y-auto p-6 space-y-3">
        {ungrouped.length === 0 ? (
          <p className="text-sm text-slate-400">没有未分组仓库。</p>
        ) : (
          ungrouped.map((r) => (
            <div
              key={r.id}
              className="flex items-center justify-between rounded-lg border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900"
            >
              <div>
                <button
                  onClick={() => setActiveRepo(r)}
                  className="text-sm font-semibold hover:underline"
                >
                  {r.name}
                </button>
                <p className="font-mono text-xs text-slate-400">{r.path}</p>
              </div>
              <div className="flex items-center gap-2">
                {projects.map((p) => (
                  <button
                    key={p.slug}
                    onClick={() => void api.attachRepo(p.slug, r.id).then(refresh)}
                    className="rounded border border-slate-300 px-2.5 py-1 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
                  >
                    加入 {p.name}
                  </button>
                ))}
              </div>
            </div>
          ))
        )}
      </main>
      <RepoDrawer
        repo={activeRepo}
        onClose={() => setActiveRepo(null)}
        onOpenUri={(u) => setOpenUri(u)}
        onChanged={() => void refresh()}
      />
      <DocDrawer uri={openUri} onClose={() => setOpenUri(null)} onOpenUri={(u) => setOpenUri(u)} />
    </div>
  );
}
