import { useCallback, useEffect, useMemo, useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router';
import clsx from 'clsx';
import {
  ArrowLeftIcon,
  FolderOpenIcon,
  LinkSlashIcon,
} from '@heroicons/react/24/outline';
import { api } from '../lib/api';
import { t } from '../lib/i18n';
import {
  filterActiveDocs,
  formatSourceKindLabel,
  getRelativeDocPath,
  isCoreOverviewDoc,
  sortDocsDeterministically,
} from '../lib/homeBlocks';
import type { DocMeta, RepoView } from '../lib/types';
import { useProjectsStore } from '../store/projects';
import { useUiStore } from '../store/ui';
import { TitleBar } from '../components/TitleBar';

type ScopeKind = 'repo' | 'project' | 'foundation';

export function ScopeDetailPage() {
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const { projects, ungrouped, initializingRepos, refresh: refreshProjects } = useProjectsStore();
  const { config } = useUiStore();
  const tr = t(config?.ui.language);

  const kind = (params.get('kind') as ScopeKind) || 'repo';
  const repoId = params.get('id') ?? '';
  const projectSlug = params.get('project') ?? params.get('slug') ?? '';
  const foundationGroup = params.get('group') ?? 'knowledge';

  const [docs, setDocs] = useState<DocMeta[]>([]);
  const [loading, setLoading] = useState(true);
  const [storageBusy, setStorageBusy] = useState(false);
  const [detachBusy, setDetachBusy] = useState(false);

  const repo: RepoView | undefined = useMemo(() => {
    if (kind !== 'repo' || !repoId) return undefined;
    for (const p of projects) {
      const found = p.repos.find((r) => r.id === repoId);
      if (found) return found;
    }
    return ungrouped.find((r) => r.id === repoId);
  }, [kind, repoId, projects, ungrouped]);

  const project = useMemo(() => {
    if (!projectSlug) return undefined;
    return projects.find((p) => p.slug === projectSlug);
  }, [projects, projectSlug]);

  const title = useMemo(() => {
    if (kind === 'repo') return repo?.name ?? repoId;
    if (kind === 'project') return project?.name ?? projectSlug;
    if (foundationGroup === 'skills') return tr.foundationSkillsTitle;
    if (foundationGroup === 'preferences') return tr.foundationPrefsTitle;
    return tr.foundationKnowledgeTitle;
  }, [kind, repo, repoId, project, projectSlug, foundationGroup, tr]);

  const dotClass = useMemo(() => {
    if (kind === 'project') return 'bg-blue-500';
    if (kind === 'foundation' && (foundationGroup === 'skills' || foundationGroup === 'preferences')) {
      return 'bg-amber-500';
    }
    if (kind === 'foundation') return 'bg-blue-500';
    return 'bg-emerald-500';
  }, [kind, foundationGroup]);

  const loadDocs = useCallback(async () => {
    setLoading(true);
    try {
      if (kind === 'repo' && repoId) {
        const raw = await api.listDocs('repo', repoId);
        setDocs(sortDocsDeterministically(filterActiveDocs(raw)));
      } else if (kind === 'project' && projectSlug) {
        const raw = await api.listDocs('project', projectSlug);
        setDocs(sortDocsDeterministically(filterActiveDocs(raw)));
      } else if (kind === 'foundation') {
        const raw = await api.listDocs('foundation');
        const active = filterActiveDocs(raw).filter(
          (d) => d.uri !== 'ctxa://foundation/README.md',
        );
        const filtered =
          foundationGroup === 'skills'
            ? active.filter((d) => d.uri.startsWith('ctxa://foundation/skills/'))
            : foundationGroup === 'preferences'
              ? active.filter((d) => d.uri.startsWith('ctxa://foundation/preferences/'))
              : active.filter((d) => !d.uri.startsWith('ctxa://foundation/skills/'));
        setDocs(sortDocsDeterministically(filtered));
      } else {
        setDocs([]);
      }
    } catch (err) {
      console.error('Failed to load scope docs:', err);
      setDocs([]);
    } finally {
      setLoading(false);
    }
  }, [kind, repoId, projectSlug, foundationGroup]);

  useEffect(() => {
    void loadDocs();
  }, [loadDocs]);

  useEffect(() => {
    const handler = () => void loadDocs();
    window.addEventListener('contexta:reload-view', handler);
    return () => window.removeEventListener('contexta:reload-view', handler);
  }, [loadDocs]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') navigate('/');
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [navigate]);

  const handleToggleStorage = async () => {
    if (!repo || storageBusy) return;
    setStorageBusy(true);
    try {
      const next = repo.storage === 'in_repo' ? 'local' : 'in_repo';
      await api.moveRepoStorage(repo.id, next);
      await refreshProjects();
      await loadDocs();
    } catch (err) {
      console.error('Failed to move repo storage:', err);
    } finally {
      setStorageBusy(false);
    }
  };

  const handleReveal = async () => {
    if (!repo) return;
    try {
      await api.revealPath(repo.path);
    } catch (err) {
      console.error('Failed to reveal repo path:', err);
    }
  };

  const handleDetach = async () => {
    if (!repo || !projectSlug || detachBusy) return;
    setDetachBusy(true);
    try {
      await api.detachRepo(projectSlug, repo.id);
      await refreshProjects();
      navigate('/');
    } catch (err) {
      console.error('Failed to detach repo:', err);
      setDetachBusy(false);
    }
  };

  return (
    <div className="ctx-window-surface flex h-screen w-screen flex-col overflow-hidden text-zinc-900 dark:text-slate-100">
      <TitleBar
        left={
          <div className="flex min-w-0 items-center gap-2.5">
            <button
              type="button"
              onClick={() => navigate('/')}
              className="flex shrink-0 items-center gap-1.5 rounded-full border border-[#E4E7EC] bg-white px-3 py-1.5 text-xs font-medium text-zinc-700 shadow-[0_1px_2px_rgba(15,23,42,0.04)] transition-colors hover:border-slate-300 hover:bg-slate-50 active:scale-95 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
            >
              <ArrowLeftIcon className="h-3.5 w-3.5" strokeWidth={2} aria-hidden="true" />
              <span>{tr.backHome}</span>
            </button>

            <span className="h-[18px] w-px shrink-0 bg-[#E4E7EC] dark:bg-slate-700" />

            <span className={clsx('h-2 w-2 shrink-0 rounded-full', dotClass)} aria-hidden="true" />
            <span className="shrink-0 text-[15px] font-bold text-zinc-900 dark:text-slate-100">
              {title}
            </span>
            {kind === 'repo' && formatSourceKindLabel(repo?.sourceKind, config?.ui.language) && (
              <span className="shrink-0 rounded-full border border-blue-200 bg-blue-50 px-2 py-0.5 text-[11px] font-medium text-blue-700 dark:border-blue-900 dark:bg-blue-950/60 dark:text-blue-300">
                {formatSourceKindLabel(repo?.sourceKind, config?.ui.language)}
              </span>
            )}
            {kind === 'repo' && repo && initializingRepos[repo.id] && (
              <button
                type="button"
                onClick={() => navigate(`/exploring?repoId=${encodeURIComponent(repo.id)}`)}
                className="shrink-0 animate-pulse rounded-full border border-blue-200 bg-blue-50 px-2.5 py-0.5 text-[11px] font-medium text-blue-700 hover:bg-blue-100 dark:border-blue-800 dark:bg-blue-950/60 dark:text-blue-300"
              >
                {tr.exploringViewLive}
              </button>
            )}
            <span className="shrink-0 rounded-full border border-[#E4E7EC] bg-white px-2.5 py-0.5 text-[11px] font-medium text-zinc-500 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400">
              {tr.allDocsCount.replace('{n}', String(docs.length))}
            </span>

            {kind === 'repo' && repo && (
              <span
                title={repo.path}
                className={clsx(
                  'min-w-0 truncate font-mono text-[11.5px]',
                  repo.exists ? 'text-slate-400 dark:text-slate-500' : 'text-red-500',
                )}
              >
                {repo.exists ? repo.path : `${tr.repoPathMissing} · ${repo.path}`}
              </span>
            )}
          </div>
        }
        right={
          kind === 'repo' &&
          repo && (
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={() => void handleToggleStorage()}
                disabled={storageBusy}
                className="rounded-[8px] border border-[#E4E7EC] bg-white px-2.5 py-1 text-[12px] font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:opacity-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
              >
                {tr.storageLocationLabel}
                {repo.storage === 'in_repo'
                  ? tr.storageInRepoShort
                  : tr.storageLocalShort}
              </button>

              <button
                type="button"
                onClick={() => void handleReveal()}
                className="flex items-center gap-1 rounded-[8px] border border-[#E4E7EC] bg-white px-2.5 py-1 text-[12px] font-medium text-zinc-700 transition-colors hover:bg-zinc-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
              >
                <FolderOpenIcon className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden="true" />
                <span>{tr.openDir}</span>
              </button>

              {projectSlug && (
                <button
                  type="button"
                  onClick={() => void handleDetach()}
                  disabled={detachBusy}
                  className="flex items-center gap-1 rounded-[8px] border border-[#E4E7EC] bg-white px-2.5 py-1 text-[12px] font-medium text-red-600 transition-colors hover:border-red-200 hover:bg-red-50 disabled:opacity-50 dark:border-slate-700 dark:bg-slate-800 dark:text-red-400 dark:hover:border-red-900 dark:hover:bg-red-950/40"
                >
                  <LinkSlashIcon className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden="true" />
                  <span>{tr.detachRepo}</span>
                </button>
              )}
            </div>
          )
        }
      />

      <main className="flex-1 overflow-y-auto px-7 py-6">
        {!loading && docs.length === 0 ? (
          <div className="flex h-full min-h-[260px] items-center justify-center rounded-[12px] border border-dashed border-[#CBD5E1] bg-[#F3F5F8]/60 text-[13px] text-zinc-400 dark:border-slate-700 dark:bg-slate-900/40 dark:text-slate-500">
            {tr.emptyBlockHint}
          </div>
        ) : (
          <div className="grid grid-cols-[repeat(auto-fill,minmax(225px,1fr))] gap-3.5">
            {docs.map((doc) => {
              const rel = getRelativeDocPath(doc.uri);
              const isDraft = doc.status === 'draft';
              const isCore = isCoreOverviewDoc(doc.uri);

              return (
                <button
                  key={doc.uri}
                  type="button"
                  onClick={() => navigate(`/doc?uri=${encodeURIComponent(doc.uri)}`)}
                  title={doc.summary || rel}
                  className={clsx(
                    'flex min-h-[78px] flex-col justify-between rounded-[10px] border bg-white px-3.5 py-3 text-left shadow-[0_1px_2px_rgba(15,23,42,0.03)] transition-all hover:border-blue-300 hover:shadow-[0_3px_10px_rgba(37,99,235,0.08)] dark:bg-slate-900 dark:shadow-none dark:hover:border-blue-700',
                    isDraft
                      ? 'border-dashed border-amber-300 dark:border-amber-700/80'
                      : 'border-[#E2E6EC] dark:border-slate-800',
                  )}
                >
                  <div className="flex w-full items-center justify-between gap-2">
                    <div className="flex min-w-0 items-center gap-1.5">
                      <span
                        className={clsx(
                          'h-1.5 w-1.5 shrink-0 rounded-full',
                          isDraft ? 'bg-amber-400' : isCore ? 'bg-blue-500' : 'bg-slate-300 dark:bg-slate-600',
                        )}
                        aria-hidden="true"
                      />
                      <span className="truncate text-[13px] font-bold text-zinc-800 dark:text-slate-100">
                        {doc.title}
                      </span>
                    </div>
                    {isDraft && (
                      <span className="shrink-0 rounded bg-amber-50 px-1.5 py-0.5 text-[10px] font-medium text-amber-700 dark:bg-amber-950/60 dark:text-amber-300">
                        {tr.draftSuffix}
                      </span>
                    )}
                  </div>
                  <div className="w-full truncate font-mono text-[11px] text-zinc-400 dark:text-slate-500">
                    {rel}
                  </div>
                </button>
              );
            })}
          </div>
        )}
      </main>
    </div>
  );
}
