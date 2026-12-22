import { useCallback, useEffect, useState } from 'react';
import { useNavigate, useParams } from 'react-router';
import { open } from '@tauri-apps/plugin-dialog';
import { api } from '../lib/api';
import type { Brick, RepoView, WallData } from '../lib/types';
import { useProjectsStore } from '../store/projects';
import { useTodosStore } from '../store/todos';
import { TodoList } from '../components/TodoList';
import { WallView } from '../components/wall/WallView';
import { DocDrawer } from '../components/DocDrawer';
import { RepoDrawer } from '../components/RepoDrawer';

export function ProjectHome() {
  const { slug = '' } = useParams();
  const navigate = useNavigate();
  const { projects, initializingRepos, refresh: refreshProjects } = useProjectsStore();
  const { todos, fetch: fetchTodos } = useTodosStore();
  const project = projects.find((p) => p.slug === slug);

  const [wall, setWall] = useState<WallData | null>(null);
  const [showWallAnyway, setShowWallAnyway] = useState(false);
  const [openUri, setOpenUri] = useState<string | null>(null);
  const [openAnchor, setOpenAnchor] = useState<string | undefined>(undefined);
  const [activeRepo, setActiveRepo] = useState<RepoView | null>(null);
  const [termMenu, setTermMenu] = useState<{ label: string; refs: string[] } | null>(null);

  const loadData = useCallback(async () => {
    if (!slug) return;
    await fetchTodos({ project: slug });
    try {
      const w = await api.getWall({ kind: 'project', slug });
      setWall(w);
    } catch {
      setWall(null);
    }
  }, [slug, fetchTodos]);

  useEffect(() => {
    setShowWallAnyway(false);
    void loadData();
    const timer = setTimeout(() => {
      if (slug) void api.markWallViewed(slug);
    }, 3000);
    return () => {
      clearTimeout(timer);
      if (slug) void api.markWallViewed(slug);
    };
  }, [slug, loadData]);

  // Reload on window custom events dispatched by App.tsx
  useEffect(() => {
    const handler = () => void loadData();
    window.addEventListener('contexta:reload-view', handler);
    return () => window.removeEventListener('contexta:reload-view', handler);
  }, [loadData]);

  if (!project) {
    return (
      <div className="p-8 text-sm text-slate-500">
        项目不存在或正在加载…
      </div>
    );
  }

  const handleAddRepo = async () => {
    const selected = await open({ directory: true, multiple: false, title: '选择 Git 仓库目录' });
    if (typeof selected !== 'string') return;
    await api.addRepo(selected, project.slug);
    await refreshProjects();
    await loadData();
  };

  const handleOpenBrick = (b: Brick) => {
    if (b.type === 'doc' && b.uri) {
      setOpenAnchor(undefined);
      setOpenUri(b.uri);
      return;
    }
    if (b.uri && b.anchor) {
      setOpenAnchor(b.anchor);
      setOpenUri(b.uri);
      return;
    }
    const refs = b.refs ?? [];
    if (refs.length === 1) {
      setOpenAnchor(undefined);
      setOpenUri(refs[0]);
    } else if (refs.length > 1) {
      setTermMenu({ label: b.label, refs });
    } else if (b.uri) {
      setOpenAnchor(undefined);
      setOpenUri(b.uri);
    }
  };

  const showingTodos = todos.length > 0 && !showWallAnyway;

  return (
    <div className="flex h-screen flex-col">
      <header className="flex items-center justify-between gap-4 border-b border-slate-200 bg-white px-6 py-3.5 dark:border-slate-800 dark:bg-slate-900">
        <div className="flex items-center gap-3 min-w-0">
          <h1 className="truncate text-lg font-semibold">{project.name}</h1>
          <div className="flex flex-wrap items-center gap-1.5">
            {project.repos.map((r) => (
              <button
                key={r.id}
                onClick={() => setActiveRepo(r)}
                className="flex items-center gap-1 rounded-full border border-slate-200 bg-slate-50 px-2.5 py-0.5 text-xs hover:bg-slate-100 dark:border-slate-700 dark:bg-slate-800 dark:hover:bg-slate-700"
              >
                <span>{r.name}</span>
                {initializingRepos[r.id] && (
                  <span className="text-[10px] text-amber-600 dark:text-amber-400">初始化中…</span>
                )}
              </button>
            ))}
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <button
            onClick={() => void handleAddRepo()}
            className="rounded-md bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700"
          >
            + 添加仓库
          </button>
          <button
            onClick={() => navigate(`/project/${project.slug}/settings`)}
            className="rounded-md border border-slate-300 px-2.5 py-1.5 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
            title="项目设置"
          >
            ⚙️
          </button>
        </div>
      </header>

      <main className="flex-1 overflow-y-auto p-6">
        {showingTodos ? (
          <div className="mx-auto max-w-3xl">
            <TodoList
              todos={todos}
              onOpenUri={(u) => {
                setOpenAnchor(undefined);
                setOpenUri(u);
              }}
              onResolved={() => {
                void refreshProjects();
                void loadData();
              }}
              onSkipToWall={() => setShowWallAnyway(true)}
            />
          </div>
        ) : (
          <div className="space-y-4">
            {todos.length > 0 && (
              <div className="flex items-center justify-between rounded-md border border-amber-200 bg-amber-50 px-4 py-2 text-xs text-amber-800 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200">
                <span>还有 {todos.length} 条待办未处理</span>
                <button
                  onClick={() => setShowWallAnyway(false)}
                  className="font-medium underline"
                >
                  去处理 →
                </button>
              </div>
            )}

            {wall && <WallView data={wall} onOpenBrick={handleOpenBrick} />}
          </div>
        )}
      </main>

      {termMenu && (
        <div
          className="fixed inset-0 z-40 flex items-center justify-center bg-black/30"
          onClick={() => setTermMenu(null)}
        >
          <div
            className="w-[420px] rounded-lg bg-white p-4 shadow-xl dark:bg-slate-900"
            onClick={(e) => e.stopPropagation()}
          >
            <h3 className="text-sm font-semibold">提到「{termMenu.label}」的文档</h3>
            <div className="mt-3 space-y-1.5">
              {termMenu.refs.map((u) => (
                <button
                  key={u}
                  onClick={() => {
                    setTermMenu(null);
                    setOpenAnchor(undefined);
                    setOpenUri(u);
                  }}
                  className="block w-full truncate rounded px-2.5 py-1.5 text-left font-mono text-xs hover:bg-slate-100 dark:hover:bg-slate-800"
                >
                  {u}
                </button>
              ))}
            </div>
          </div>
        </div>
      )}

      <RepoDrawer
        repo={activeRepo}
        projectSlug={project.slug}
        onClose={() => setActiveRepo(null)}
        onOpenUri={(u) => {
          setOpenAnchor(undefined);
          setOpenUri(u);
        }}
        onChanged={() => {
          void refreshProjects();
          void loadData();
        }}
      />

      <DocDrawer
        uri={openUri}
        anchor={openAnchor}
        onClose={() => setOpenUri(null)}
        onOpenUri={(u) => {
          setOpenAnchor(undefined);
          setOpenUri(u);
        }}
      />
    </div>
  );
}
