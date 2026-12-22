import { useCallback, useEffect, useState } from 'react';
import { api } from '../lib/api';
import type { WallData } from '../lib/types';
import { useTodosStore } from '../store/todos';
import { TodoList } from '../components/TodoList';
import { WallView } from '../components/wall/WallView';
import { DocDrawer } from '../components/DocDrawer';

export function FoundationPage() {
  const { todos, fetch: fetchTodos } = useTodosStore();
  const [wall, setWall] = useState<WallData | null>(null);
  const [openUri, setOpenUri] = useState<string | null>(null);
  const [showWallAnyway, setShowWallAnyway] = useState(false);

  const loadData = useCallback(async () => {
    await fetchTodos({ foundation: true });
    const w = await api.getWall({ kind: 'foundation' });
    setWall(w);
  }, [fetchTodos]);

  useEffect(() => {
    void loadData();
    const handler = () => void loadData();
    window.addEventListener('contexta:reload-view', handler);
    return () => window.removeEventListener('contexta:reload-view', handler);
  }, [loadData]);

  const showingTodos = todos.length > 0 && !showWallAnyway;

  return (
    <div className="flex h-screen flex-col">
      <header className="flex items-center justify-between border-b border-slate-200 bg-white px-6 py-3.5 dark:border-slate-800 dark:bg-slate-900">
        <div>
          <h1 className="text-lg font-semibold">🧱 基石层</h1>
          <p className="text-xs text-slate-400">所有项目共享的个人偏好与通用知识</p>
        </div>
        <button
          onClick={() => setOpenUri('ctx://foundation/preferences/coding-style.md')}
          className="rounded border border-slate-300 px-3 py-1.5 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
        >
          编辑编码风格
        </button>
      </header>

      <main className="flex-1 overflow-y-auto p-6">
        {showingTodos ? (
          <div className="mx-auto max-w-3xl">
            <TodoList
              todos={todos}
              onOpenUri={(u) => setOpenUri(u)}
              onResolved={() => void loadData()}
              onSkipToWall={() => setShowWallAnyway(true)}
            />
          </div>
        ) : wall ? (
          <WallView data={wall} onOpenBrick={(b) => b.uri && setOpenUri(b.uri)} />
        ) : null}
      </main>

      <DocDrawer
        uri={openUri}
        onClose={() => setOpenUri(null)}
        onOpenUri={(u) => setOpenUri(u)}
      />
    </div>
  );
}
