import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate } from 'react-router';
import { open } from '@tauri-apps/plugin-dialog';
import { Cog6ToothIcon, PlusIcon } from '@heroicons/react/24/outline';
import { api } from '../lib/api';
import { t } from '../lib/i18n';
import {
  loadFoundationBlocks,
  loadProjectBlocks,
  type KnowledgeBlock,
} from '../lib/homeBlocks';
import { computeTreemap } from '../lib/treemap';
import { useProjectsStore } from '../store/projects';
import { useExploreStore } from '../store/explore';
import { useTodosStore } from '../store/todos';
import { FOUNDATION_KEY, useUiStore } from '../store/ui';
import { ProjectSwitcher } from '../components/ProjectSwitcher';
import { TodoBell } from '../components/TodoBell';
import { UpdateButton } from '../components/UpdateButton';
import { TitleBar } from '../components/TitleBar';
import { TreemapBlockCard } from '../components/home/TreemapBlockCard';
import { FoundationSplitView } from '../components/home/FoundationSplitView';

export function HomePage() {
  const navigate = useNavigate();
  const { projects, loaded, initializingRepos, refresh: refreshProjects } = useProjectsStore();
  const ensureExplorePlaceholder = useExploreStore((s) => s.ensurePlaceholder);
  const { todos, fetch: fetchTodos } = useTodosStore();
  const { activeProject, setActiveProject, config } = useUiStore();
  const tr = t(config?.ui.language);

  const [blocks, setBlocks] = useState<KnowledgeBlock[]>([]);
  const [isEmptyProject, setIsEmptyProject] = useState(false);
  const [addingRepo, setAddingRepo] = useState(false);
  const [canvasSize, setCanvasSize] = useState({ width: 0, height: 0 });
  const canvasRef = useRef<HTMLDivElement | null>(null);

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

  const currentProject = useMemo(
    () =>
      activeProject === FOUNDATION_KEY
        ? undefined
        : projects.find((p) => p.slug === activeProject),
    [activeProject, projects],
  );

  const isFoundation = !currentProject;

  const loadTodos = useCallback(async () => {
    if (isFoundation) {
      await fetchTodos({ foundation: true });
    } else {
      await fetchTodos({ project: currentProject.slug });
    }
  }, [isFoundation, currentProject, fetchTodos]);

  const loadBlocks = useCallback(async () => {
    if (!loaded) return;
    try {
      if (isFoundation) {
        const next = await loadFoundationBlocks(config?.ui.language);
        setBlocks(next);
        setIsEmptyProject(false);
      } else {
        const res = await loadProjectBlocks(
          currentProject,
          initializingRepos,
          config?.ui.language,
        );
        setBlocks(res.blocks);
        setIsEmptyProject(res.isEmptyProject);
      }
    } catch (err) {
      console.error('Failed to load home blocks:', err);
    }
  }, [loaded, isFoundation, currentProject, initializingRepos, config?.ui.language]);

  useEffect(() => {
    void loadTodos();
  }, [loadTodos]);

  useEffect(() => {
    void loadBlocks();
  }, [loadBlocks]);

  useEffect(() => {
    const handler = () => {
      void loadTodos();
      void loadBlocks();
    };
    window.addEventListener('contexta:reload-view', handler);
    return () => window.removeEventListener('contexta:reload-view', handler);
  }, [loadTodos, loadBlocks]);

  // Observe canvas dimensions for real-time treemap recalculation
  useEffect(() => {
    const el = canvasRef.current;
    if (!el) return;

    const update = () => {
      const rect = el.getBoundingClientRect();
      setCanvasSize((prev) =>
        prev.width === Math.round(rect.width) && prev.height === Math.round(rect.height)
          ? prev
          : { width: Math.round(rect.width), height: Math.round(rect.height) },
      );
    };

    update();
    const ro = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      const w = Math.round(entry.contentRect.width);
      const h = Math.round(entry.contentRect.height);
      setCanvasSize((prev) =>
        prev.width === w && prev.height === h ? prev : { width: w, height: h },
      );
    });
    ro.observe(el);
    return () => ro.disconnect(); 
  }, [isFoundation, isEmptyProject]);

  const rects = useMemo(() => {
    if (canvasSize.width <= 0 || canvasSize.height <= 0 || blocks.length === 0) {
      return [];
    }
    return computeTreemap(
      blocks.map((b) => ({ id: b.id, value: b.docs.length, meta: b })),
      {
        width: canvasSize.width,
        height: canvasSize.height,
        gap: 12,
        targetRatio: 1.35,
      },
    );
  }, [blocks, canvasSize.width, canvasSize.height]);

  const handleAddRepo = async () => {
    if (!currentProject || addingRepo) return;
    setAddingRepo(true);
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title: tr.selectRepoDialogTitle,
      });
      if (typeof selected === 'string' && selected.trim()) {
        const added = await api.addRepo(selected, currentProject.slug);
        await refreshProjects();
        await loadBlocks();
        if (added.needsInit) {
          ensureExplorePlaceholder(added.id, added.name);
          navigate(`/exploring?repoId=${encodeURIComponent(added.id)}`);
        }
      }
    } catch (err) {
      console.error('Failed to add repository:', err);
    } finally {
      setAddingRepo(false);
    }
  };

  return (
    <div className="ctx-window-surface flex h-screen w-screen flex-col overflow-hidden text-zinc-900 dark:text-slate-100">
      <TitleBar
        left={
          <div className="flex items-center gap-2">
            <ProjectSwitcher />
            {!isFoundation && currentProject && (
              <button
                type="button"
                onClick={() => void handleAddRepo()}
                disabled={addingRepo}
                className="flex shrink-0 items-center gap-1 rounded-xl border border-slate-200 bg-white px-3 py-1.5 text-sm font-bold text-zinc-700 transition-colors hover:bg-zinc-50 disabled:opacity-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
              >
                <PlusIcon className="h-3.5 w-3.5" strokeWidth={2.2} aria-hidden="true" />
                <span>{tr.addRepo}</span>
              </button>
            )}
          </div>
        }
        right={
          <>
            <UpdateButton />

            <TodoBell
              todos={todos}
              onChanged={() => {
                void loadTodos();
                void loadBlocks();
              }}
            />

            <button
              type="button"
              onClick={() => navigate('/settings')}
              title={tr.settings}
              aria-label={tr.settings}
              className="flex h-9 w-9 items-center justify-center rounded-full border border-transparent text-zinc-600 transition-colors hover:bg-black/6 hover:text-zinc-900 active:scale-95 dark:text-slate-300 dark:hover:bg-white/8 dark:hover:text-white"
            >
              <Cog6ToothIcon className="h-5 w-5" strokeWidth={1.6} aria-hidden="true" />
            </button>
          </>
        }
      />

      <main className="flex flex-1 flex-col overflow-hidden px-7 pb-6 pt-5">
        {isFoundation ? (
          <FoundationSplitView
            blocks={blocks}
            lang={config?.ui.language}
            onImported={() => void loadBlocks()}
          />
        ) : isEmptyProject ? (
          <div className="flex flex-1 items-center justify-center">
            <div className="flex w-full max-w-lg flex-col items-center justify-center gap-3 rounded-2xl border border-dashed border-slate-300 bg-slate-100/80 px-8 py-14 text-center dark:border-slate-700 dark:bg-slate-900/50">
              <div className="text-base font-bold text-zinc-700 dark:text-slate-200">
                {tr.emptyProjectTitle}
              </div>
              <div className="text-sm text-zinc-500 dark:text-slate-400">
                {tr.emptyProjectSub}
              </div>
              <button
                type="button"
                onClick={() => void handleAddRepo()}
                disabled={addingRepo}
                className="mt-2 flex items-center gap-1.5 rounded-xl bg-blue-600 px-4 py-2 text-sm font-bold text-white shadow-sm transition-colors hover:bg-blue-700 active:scale-95 disabled:opacity-50"
              >
                <PlusIcon className="h-4 w-4" strokeWidth={2.2} aria-hidden="true" />
                <span>{tr.addFirstRepo}</span>
              </button>
            </div>
          </div>
        ) : (
          <div ref={canvasRef} className="relative h-full w-full">
            {rects.map((rect) => (
              <TreemapBlockCard
                key={rect.id}
                rect={rect}
                lang={config?.ui.language}
              />
            ))}
          </div>
        )}
      </main>
    </div>
  );
}
