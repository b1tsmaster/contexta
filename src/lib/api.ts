import { invoke } from '@tauri-apps/api/core';
import type {
  AppInfo,
  Config,
  DocMeta,
  ExploreSession,
  ImportFilesResult,
  IndexStatus,
  Layer,
  LlmStatus,
  LocalAssetsStatus,
  McpServerStatus,
  McpSnippets,
  ProjectView,
  ReadDocResponse,
  RelatedNode,
  RepoView,
  SearchHit,
  Todo,
  TodoFilter,
  UpdateInfo,
  WallData,
  WallScope,
} from './types';

export const api = {
  getAppInfo: () => invoke<AppInfo>('get_app_info'),
  getConfig: () => invoke<Config>('get_config'),
  saveConfig: (cfg: Config) => invoke<void>('save_config', { cfg }),

  listProjects: () =>
    invoke<{ projects: ProjectView[]; ungrouped: RepoView[] }>('list_projects'),
  createProject: (name: string) => invoke<ProjectView>('create_project', { name }),
  renameProject: (slug: string, name: string) =>
    invoke<void>('rename_project', { slug, name }),
  deleteProject: (slug: string) => invoke<void>('delete_project', { slug }),
  addRepo: (path: string, project?: string, detectGitRoot?: boolean) =>
    invoke<RepoView>('add_repo', { path, project, detectGitRoot }),
  getExploreSessions: () => invoke<ExploreSession[]>('get_explore_sessions'),
  removeRepo: (id: string, deleteLocal: boolean) =>
    invoke<void>('remove_repo', { id, deleteLocal }),
  attachRepo: (project: string, repoId: string) =>
    invoke<void>('attach_repo', { project, repoId }),
  detachRepo: (project: string, repoId: string) =>
    invoke<void>('detach_repo', { project, repoId }),
  moveRepoStorage: (id: string, to: 'in_repo' | 'local') =>
    invoke<void>('move_repo_storage', { id, to }),
  revealPath: (path: string) => invoke<void>('reveal_path', { path }),

  listDocs: (scope: Layer, target?: string) =>
    invoke<DocMeta[]>('list_docs', { scope, target }),
  readDoc: (uri: string) => invoke<ReadDocResponse>('read_doc', { uri }),
  writeDocRaw: (uri: string, raw: string) =>
    invoke<DocMeta>('write_doc_raw', { uri, raw }),
  importFoundationFiles: (section: 'skills' | 'knowledge', paths: string[]) =>
    invoke<ImportFilesResult>('import_foundation_files', { section, paths }),
  revealDoc: (uri: string) => invoke<void>('reveal_doc', { uri }),
  search: (query: string, scopes: string[], cwd?: string) =>
    invoke<SearchHit[]>('search', { query, scopes, cwd }),

  getWall: (scope: WallScope) => invoke<WallData>('get_wall', { scope }),
  markWallViewed: (slug: string) => invoke<void>('mark_wall_viewed', { slug }),

  listTodos: (filter: TodoFilter) => invoke<Todo[]>('list_todos', { filter }),
  resolveTodo: (id: string, action: string, params?: Record<string, string>) =>
    invoke<void>('resolve_todo', { id, action, params }),

  llmStatus: () => invoke<LlmStatus>('llm_status'),
  llmStart: () => invoke<void>('llm_start'),
  llmStop: () => invoke<void>('llm_stop'),
  llmTest: (prompt: string) => invoke<string>('llm_test', { prompt }),
  checkLocalAssets: () => invoke<LocalAssetsStatus>('check_local_assets'),
  downloadLocalAssets: () => invoke<void>('download_local_assets'),
  cancelDownload: () => invoke<void>('cancel_download'),
  importModelFile: (path: string) => invoke<string>('import_model_file', { path }),

  getMcpSnippets: () => invoke<McpSnippets>('get_mcp_snippets'),
  mcpServerStatus: () => invoke<McpServerStatus>('mcp_server_status'),
  mcpServerStart: () => invoke<void>('mcp_server_start'),
  mcpServerStop: () => invoke<void>('mcp_server_stop'),

  indexStatus: () => invoke<IndexStatus>('index_status'),
  rebuildIndex: (repoId?: string) => invoke<void>('rebuild_index', { repoId }),
  getRelated: (
    target: string,
    opts?: {
      direction?: 'out' | 'in' | 'both';
      relations?: string[];
      depth?: number;
      minConfidence?: number;
      limit?: number;
      cwd?: string;
    },
  ) => invoke<RelatedNode[]>('get_related', { target, opts }),
  openContextaignore: (repoId: string) =>
    invoke<void>('open_contextaignore', { repoId }),

  updaterStatus: () => invoke<UpdateInfo>('updater_status'),
  checkForUpdate: () => invoke<UpdateInfo>('check_for_update'),
  applyUpdateAndRestart: () => invoke<void>('apply_update_and_restart'),
  exitApp: () => invoke<void>('exit_app'),
  showMainWindow: () => invoke<void>('show_main_window'),
  hideTrayWindow: () => invoke<void>('hide_tray_window'),
};
