export type Layer = 'foundation' | 'project' | 'repo';

export interface AppInfo {
  version: string;
  home: string;
  mcpPath: string;
}

export interface LlmConfig {
  enabled: boolean;
  auto_start: boolean;
  provider?: 'local' | 'cloud' | string;
  llama_server_path: string;
  model_path: string;
  port: number;
  ctx_size: number;
  gpu_layers: number;
  threads: number;
  extra_args: string[];
  hf_endpoint: string;
  remote_base_url?: string;
  remote_api_key?: string;
  remote_model?: string;
  remote_ctx_size?: number;
  vision_mode?: 'auto' | 'dedicated' | 'disabled' | string;
  vision_base_url?: string;
  vision_api_key?: string;
  vision_model?: string;
  mmproj_path?: string;
  blender_path?: string;
  tool_call_mode?: 'auto' | 'native' | 'prompt_json' | string;
}

export interface McpConfig {
  http_port: number;
}

export interface UiConfig {
  language: string;
  wall_style: string;
  theme: string;
  window_color?: string;
  font_family?: string;
  font_size?: number;
}

export interface RepoDefaults {
  new_repo_storage: string;
}

export interface Config {
  version: number;
  llm: LlmConfig;
  mcp?: McpConfig;
  ui: UiConfig;
  repo_defaults: RepoDefaults;
}

export interface RepoView {
  id: string;
  name: string;
  path: string;
  storage: 'in_repo' | 'local';
  knowledgeRoot: string;
  exists: boolean;
  pendingTodos: number;
  sourceKind?: string;
  isGit?: boolean;
  needsInit?: boolean;
}

export interface ProjectView {
  slug: string;
  name: string;
  repos: RepoView[];
  pendingTodos: number;
}

export interface DocMeta {
  uri: string;
  title: string;
  kind: string;
  summary?: string;
  terms: string[];
  tags: string[];
  status: string;
  generality: string;
  author?: string;
  created?: string;
  updated?: string;
  related: string[];
  code_refs?: string[];
  replaced_by?: string;
  path: string;
}

export interface ReadDocResponse {
  meta: DocMeta;
  raw: string;
  body: string;
}

export interface ImportFilesResult {
  imported: DocMeta[];
  skipped: string[];
}

export interface SearchHit {
  uri: string;
  title: string;
  summary?: string;
  snippet: string;
  score: number;
}

export type WallScope =
  | { kind: 'project'; slug: string }
  | { kind: 'foundation' }
  | { kind: 'ungrouped' };

export interface Brick {
  id: string;
  type: 'doc' | 'term';
  label: string;
  summary?: string;
  uri?: string;
  anchor?: string;
  refs?: string[];
  layer: Layer;
  repoId?: string;
  kind?: string;
  weight: 1 | 2 | 3;
  status: 'draft' | 'active';
  updated?: string;
  isNew: boolean;
}

export interface WallRow {
  category: string;
  label: string;
  bricks: Brick[];
}

export interface WallData {
  scope: WallScope;
  generatedAt: string;
  rows: WallRow[];
}

export interface Todo {
  id: string;
  type: string;
  scope: { kind: string; id?: string; slug?: string };
  title: string;
  body: string;
  payload: Record<string, unknown>;
  status: string;
  created: string;
  createdBy: string;
}

export interface TodoFilter {
  project?: string;
  foundation?: boolean;
  ungrouped?: boolean;
}

export interface LlmStatus {
  state: 'stopped' | 'starting' | 'ready' | 'stopping' | 'error';
  provider?: 'local' | 'cloud' | string;
  message?: string;
  baseUrl?: string;
  version?: string;
}

export interface JobProgress {
  id: string;
  kind: string;
  stage: string;
  message: string;
}

export type ExplorePhase =
  | 'profiling'
  | 'indexing'
  | 'exploring'
  | 'visualizing'
  | 'synthesizing'
  | 'writing'
  | 'done'
  | 'error';

export type ExploreEventKind =
  | 'stage'
  | 'thought'
  | 'tool_call'
  | 'tool_result'
  | 'plan'
  | 'done'
  | 'error';

export interface ExploreEvent {
  repoId: string;
  phase: ExplorePhase | string;
  kind: ExploreEventKind | string;
  step?: number;
  maxSteps?: number;
  toolName?: string;
  title: string;
  detail: string;
  timestamp: string;
}

export interface ExploreSession {
  repoId: string;
  repoName: string;
  sourceKind: string;
  status: 'running' | 'done' | 'error';
  phase: string;
  step?: number;
  maxSteps?: number;
  startedAt: string;
  finishedAt?: string;
  events: ExploreEvent[];
  writtenUris: string[];
  error?: string;
}

export interface McpSnippets {
  claudeCode: string;
  codex: string;
  json: string;
  httpUrl: string;
  agentRules: string;
}

export interface McpServerStatus {
  running: boolean;
  url?: string;
  message?: string;
}

export interface LocalAssetsStatus {
  installDir: string;
  llamaInstalled: boolean;
  llamaPath: string;
  modelInstalled: boolean;
  modelPath: string;
  modelFoundElsewhere?: string;
  ready: boolean;
  detectedPlatform?: string;
  detectedGpu?: string;
  recommendedLlamaLabel?: string;
}

export interface DownloadProgress {
  component: string;
  label: string;
  received: number;
  total: number;
  percent: number;
  status: 'downloading' | 'extracting' | 'done' | 'error' | 'cancelled';
  message?: string;
}

export interface UpdateInfo {
  state: 'idle' | 'checking' | 'downloading' | 'ready' | 'up_to_date' | 'error';
  kind: 'none' | 'patch' | 'minor' | 'major';
  currentVersion: string;
  newVersion?: string;
  body?: string;
  message?: string;
}

export interface RepoIndexStatus {
  repoId: string;
  codeStatus: 'none' | 'building' | 'ready' | 'error';
  files: number;
  symbols: number;
  codeIndexed?: string;
  error?: string;
}

export interface IndexStatus {
  dbPath: string;
  dbSizeBytes: number;
  schemaVersion: number;
  available: boolean;
  message?: string;
  repos: RepoIndexStatus[];
  docs: number;
  edges: number;
}

export interface IndexProgress {
  repoId: string;
  phase: 'discover' | 'parse' | 'resolve';
  done: number;
  total: number;
}

export interface RelatedNode {
  key: string;
  kind: string;
  name: string;
  repoId?: string;
  uri?: string;
  path?: string;
  line?: number;
  summary?: string;
  via: string[];
  depth: number;
  score: number;
  confidence: number;
}
