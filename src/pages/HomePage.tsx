import { useCallback, useEffect } from 'react';
import { useNavigate } from 'react-router';
import { Cog6ToothIcon } from '@heroicons/react/24/outline';
import { t } from '../lib/i18n';
import { useProjectsStore } from '../store/projects';
import { useTodosStore } from '../store/todos';
import { FOUNDATION_KEY, useUiStore } from '../store/ui';
import { ProjectSwitcher } from '../components/ProjectSwitcher';
import { TodoBell } from '../components/TodoBell';
import { TitleBar } from '../components/TitleBar';

export function HomePage() {
  const navigate = useNavigate();
  const { projects, loaded } = useProjectsStore();
  const { todos, fetch: fetchTodos } = useTodosStore();
  const { activeProject, setActiveProject, config } = useUiStore();
  const tr = t(config?.ui.language);

  // If no projects exist or active project was removed, fall back cleanly to Foundation
  useEffect(() => {
    if (!loaded) return;
    if (projects.length === 0) {
      if (activeProject !== FOUNDATION_KEY) {
        setActiveProject(FOUNDATION_KEY);
      }
      return;
    }
    if (
      activeProject !== FOUNDATION_KEY &&
      !projects.some((p) => p.slug === activeProject)
    ) {
      setActiveProject(FOUNDATION_KEY);
    }
  }, [loaded, projects, activeProject, setActiveProject]);

  const isFoundation =
    activeProject === FOUNDATION_KEY ||
    !projects.some((p) => p.slug === activeProject);

  const loadTodos = useCallback(async () => {
    if (isFoundation) {
      await fetchTodos({ foundation: true });
    } else {
      await fetchTodos({ project: activeProject });
    }
  }, [isFoundation, activeProject, fetchTodos]);

  useEffect(() => {
    void loadTodos();
  }, [loadTodos]);

  useEffect(() => {
    const handler = () => void loadTodos();
    window.addEventListener('contexta:reload-view', handler);
    return () => window.removeEventListener('contexta:reload-view', handler);
  }, [loadTodos]);

  return (
    <div className="ctx-window-surface flex h-screen w-screen flex-col overflow-hidden text-zinc-900 dark:text-slate-100">
      <TitleBar
        left={<ProjectSwitcher />}
        right={
          <>
            <TodoBell todos={todos} onChanged={() => void loadTodos()} />

            <button
              type="button"
              onClick={() => navigate('/settings')}
              title={tr.settings}
              aria-label={tr.settings}
              className="flex h-[34px] w-[34px] items-center justify-center rounded-full border border-transparent text-zinc-600 transition-colors hover:bg-black/[0.06] hover:text-zinc-900 active:scale-95 dark:text-slate-300 dark:hover:bg-white/[0.08] dark:hover:text-white"
            >
              <Cog6ToothIcon className="h-[19px] w-[19px]" strokeWidth={1.6} aria-hidden="true" />
            </button>
          </>
        }
      />

      <main className="flex flex-1 flex-col items-center overflow-y-auto px-12 pb-16 pt-14">
        <div className="flex min-h-[460px] w-full max-w-[840px] flex-1 flex-col items-center justify-center gap-2 rounded-[14px] border border-dashed border-[#CBD5E1] bg-[#F3F5F8]/80 px-8 text-center dark:border-slate-700 dark:bg-slate-900/50">
          <div className="text-[15px] font-bold text-[#94A3B8] dark:text-slate-400">
            {isFoundation ? tr.placeholderFoundationTitle : tr.placeholderTitle}
          </div>
          <div className="text-[13px] text-[#A1A1AA] dark:text-slate-500">
            {isFoundation ? tr.placeholderFoundationSub : tr.placeholderSub}
          </div>
        </div>
      </main>
    </div>
  );
}
