import { api } from './api';
import { t } from './i18n';
import type { DocMeta, ProjectView, RepoView } from './types';

export type KnowledgeBlockKind =
  | 'project_self'
  | 'repo'
  | 'foundation_skills'
  | 'foundation_preferences'
  | 'foundation_knowledge';

export interface KnowledgeBlock {
  /**
   * Globally stable unique ID passed directly as TreemapItem.id:
   * - Project self docs:   'project:<slug>'
   * - Linked repository:   'repo:<repo.id>'
   * - Foundation skills:   'foundation:skills'
   * - Foundation prefs:    'foundation:preferences'
   * - Foundation knowledge:'foundation:knowledge'
   */
  id: string;
  kind: KnowledgeBlockKind;
  title: string;
  /** Header status dot semantics. */
  dotTone: 'emerald' | 'blue' | 'amber';
  /** Secondary tag next to title, e.g. '.contexta/' | '本地存储' | '项目层'. */
  badgeText?: string;
  /** True when the entire block is in draft or background initialization state. */
  isDraftBlock: boolean;
  /** Live progress message when RepoInit is running. */
  initProgressText?: string;
  /** Filtered and deterministically sorted active documents. */
  docs: DocMeta[];
  /** Present only when kind === 'repo'. */
  repo?: RepoView;
  /** Route for clicking the header or "+N more →". */
  detailRoute: string;
}

export interface ProjectBlocksResult {
  blocks: KnowledgeBlock[];
  isEmptyProject: boolean;
}

/** Extract the relative path inside a ctxa:// URI for display and sorting. */
export function getRelativeDocPath(uri: string): string {
  const m = uri.match(/^ctxa:\/\/([^/]+)\/(.*)$/);
  if (!m) return uri;
  const scope = m[1];
  const rest = m[2];
  if (scope === 'foundation') {
    return rest;
  }
  const slashIdx = rest.indexOf('/');
  return slashIdx >= 0 ? rest.slice(slashIdx + 1) : rest;
}

/** Check whether a document is a core overview document (repo.md / overview.md / project.md). */
export function isCoreOverviewDoc(uri: string): boolean {
  const rel = getRelativeDocPath(uri);
  return rel === 'repo.md' || rel === 'overview.md' || rel === 'project.md';
}

export function formatSourceKindLabel(sourceKind?: string, lang?: string): string | undefined {
  const tr = t(lang);
  switch (sourceKind) {
    case 'code':
      return tr.sourceKindCode;
    case 'docs':
      return tr.sourceKindDocs;
    case 'creative_3d':
      return tr.sourceKind3D;
    case 'media':
      return tr.sourceKindMedia;
    case 'mixed':
      return tr.sourceKindMixed;
    default:
      return undefined;
  }
}

function getDocPriority(uri: string): number {
  const rel = getRelativeDocPath(uri);
  if (rel === 'repo.md' || rel === 'overview.md' || rel === 'project.md') return 0;
  if (rel === 'tech-stack.md' || rel === 'architecture.md') return 1;
  if (rel === 'features.md' || rel === 'roadmap.md') return 2;
  if (rel === 'structure.md') return 3;
  if (rel === 'glossary.md') return 4;
  return 5;
}

/** Filter out deprecated documents. */
export function filterActiveDocs(docs: readonly DocMeta[]): DocMeta[] {
  return docs.filter((d) => d.status !== 'deprecated');
}

/**
 * Deterministic total-order document sort:
 * 1. Core filename priority ascending
 * 2. updated timestamp descending
 * 3. uri UTF-16 code unit ascending
 */
export function sortDocsDeterministically(docs: readonly DocMeta[]): DocMeta[] {
  return docs.slice().sort((a, b) => {
    const pa = getDocPriority(a.uri);
    const pb = getDocPriority(b.uri);
    if (pa !== pb) return pa - pb;

    const ua = a.updated ?? '';
    const ub = b.updated ?? '';
    if (ua !== ub) return ub < ua ? -1 : ub > ua ? 1 : 0;

    return a.uri < b.uri ? -1 : a.uri > b.uri ? 1 : 0;
  });
}

/** Load and assemble the two Knowledge & Skills blocks (skills + knowledge). */
export async function loadFoundationBlocks(lang?: string): Promise<KnowledgeBlock[]> {
  const tr = t(lang);
  const rawDocs = await api.listDocs('foundation');
  const active = filterActiveDocs(rawDocs).filter(
    (d) => d.uri !== 'ctxa://foundation/README.md',
  );

  const skillsDocs: DocMeta[] = [];
  const knowledgeDocs: DocMeta[] = [];

  for (const doc of active) {
    if (doc.uri.startsWith('ctxa://foundation/skills/')) {
      skillsDocs.push(doc);
    } else {
      knowledgeDocs.push(doc);
    }
  }

  return [
    {
      id: 'foundation:skills',
      kind: 'foundation_skills',
      title: tr.foundationSkillsTitle,
      dotTone: 'amber',
      isDraftBlock: false,
      docs: sortDocsDeterministically(skillsDocs),
      detailRoute: '/scope?kind=foundation&group=skills',
    },
    {
      id: 'foundation:knowledge',
      kind: 'foundation_knowledge',
      title: tr.foundationKnowledgeTitle,
      dotTone: 'blue',
      isDraftBlock: false,
      docs: sortDocsDeterministically(knowledgeDocs),
      detailRoute: '/scope?kind=foundation&group=knowledge',
    },
  ];
}

/** Load and assemble blocks for a project (its own docs + every linked repository). */
export async function loadProjectBlocks(
  project: ProjectView,
  initializingRepos: Record<string, string>,
  lang?: string,
): Promise<ProjectBlocksResult> {
  const tr = t(lang);
  const [rawProjectDocs, repoDocsList] = await Promise.all([
    api.listDocs('project', project.slug),
    Promise.all(project.repos.map((r) => api.listDocs('repo', r.id))),
  ]);

  const projectDocs = sortDocsDeterministically(filterActiveDocs(rawProjectDocs));

  if (project.repos.length === 0 && projectDocs.length === 0) {
    return { blocks: [], isEmptyProject: true };
  }

  const blocks: KnowledgeBlock[] = [];

  for (let i = 0; i < project.repos.length; i++) {
    const repo = project.repos[i];
    const docs = sortDocsDeterministically(filterActiveDocs(repoDocsList[i] ?? []));
    const initProgressText = initializingRepos[repo.id];
    const allDraft = docs.length > 0 && docs.every((d) => d.status === 'draft');
    const isDraftBlock = Boolean(initProgressText) || allDraft;

    blocks.push({
      id: `repo:${repo.id}`,
      kind: 'repo',
      title: repo.name,
      dotTone: isDraftBlock ? 'amber' : 'emerald',
      badgeText:
        formatSourceKindLabel(repo.sourceKind, lang) ??
        (repo.storage === 'in_repo' ? tr.storageInRepoShort : tr.storageLocalShort),
      isDraftBlock,
      initProgressText,
      docs,
      repo,
      detailRoute: `/scope?kind=repo&id=${encodeURIComponent(repo.id)}&project=${encodeURIComponent(project.slug)}`,
    });
  }

  if (projectDocs.length > 0) {
    blocks.push({
      id: `project:${project.slug}`,
      kind: 'project_self',
      title: project.name,
      dotTone: 'blue',
      badgeText: tr.projectLayerBadge,
      isDraftBlock: projectDocs.every((d) => d.status === 'draft'),
      docs: projectDocs,
      detailRoute: `/scope?kind=project&slug=${encodeURIComponent(project.slug)}`,
    });
  }

  return { blocks, isEmptyProject: false };
}
