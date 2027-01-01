# Contexta — AGENTS.md

本文档为编码 Agent 提供 Contexta 项目的全景索引，包含项目概况、文件结构、模块划分、核心类型与组合/依赖关系，以及开发约定。

---

## 1. 项目概况

**Contexta** 是一个**面向 AI Agent 的跨项目桌面知识库**（当前面向 Windows + NVIDIA CUDA，本地优先，单机多进程协作）。

- **核心理念**：文件即真相（Markdown + YAML Frontmatter）、AI 主读写、人类做决策与看全局。
  - 外部大模型（Claude Code / Codex / Cursor / Antigravity 等）通过 **MCP 协议**读写知识库；禁止直接写入基石层 `foundation/knowledge/`，须经 `propose_foundation` 提交待办由用户确认。
  - 后台模型：支持本地小模型（`llama-server` + `MiniCPM5-2B-Q4_K_M.gguf`）或云端 OpenAI 兼容大模型（`provider = "cloud"`），负责新仓库初始化草稿生成，并为后续后台审查/整理预留 `JobKind`。
  - **关系索引**（`~/.contexta/index.db`，嵌入式 SQLite WAL 模式，无端口）是**可重建的派生索引**，提供中文/英文 FTS5 检索及“文档 ↔ 文档”“文档 ↔ 代码”“代码 ↔ 代码（tree-sitter 符号级）”关系图查询。
- **三层知识结构**（统一 `ctxa://` URI 定位）：
  - **基石层（`foundation`）**：全局共享个人偏好（`preferences/`，AI 必读可写）、技能（`skills/`）与通用知识（`knowledge/`，只能通过提议确认移入）。
  - **项目层（`project`）**：多仓库集合，存放规划、路线图、跨仓库架构（`~/.contexta/projects/<slug>/`）。
  - **仓库层（`repo`）**：单个 Git 仓库知识（`repo.md`、`tech-stack.md`、`features.md`、`structure.md`、`glossary.md` 等），支持 `local`（`~/.contexta/repos/<id>/contexta/`）与 `in_repo`（`<repo>/.contexta/`）互移。
- **技术栈**：
  - **桌面壳 & 后端**：Tauri 2 + Rust（Edition 2024，Cargo Workspace：`contexta-core`、`contexta-mcp`、`src-tauri`）
  - **索引与检索**：`rusqlite`（bundled SQLite, WAL + FTS5）+ `jieba-rs` 中文分词 + `tree-sitter`（Rust / TS / TSX / JS / Python / Go / Java / C / C++）+ `xxhash-rust`
  - **前端**：React 19 + TypeScript 6 + Vite 8 + Tailwind CSS 4 + Zustand 5 + React Router 7 + `@headlessui/react` + `@heroicons/react`
  - **后台 LLM**：`llama-server.exe`（本地 OpenAI 兼容 HTTP，默认端口 `0` 自动分配）或云端 OpenAI 兼容接口（Base URL + API Key）
- **运行时数据目录（`CONTEXTA_HOME` 或 `~/.contexta/`）**：
  - `config.json` / `registry.json` / `runtime.json` / `.lock`
  - `foundation/` / `projects/` / `repos/` / `inbox/` / `stats/usage.json` / `logs/` / `trash/`
  - `index.db`（及 `index.db-wal` / `index.db-shm`，固定在本机，不进仓库，**无监听端口**）
  - `dict.txt`（可选用户自定义 jieba 词典）
- **网络端口**：
  - 内置 HTTP MCP 服务：`127.0.0.1:47315/mcp`（含 `/health`，可在设置页修改端口）
  - 本地小模型 `llama-server`：`0`（自动分配空闲端口，可固定）
  - SQLite 关系索引：**不监听端口**（嵌入式文件数据库）

### 常用命令

```bash
npm install
cargo test -p contexta-core                  # 运行核心库全部单元与集成测试
cargo check --workspace                      # 检查全部 Rust crate
cargo check -p contexta-core --no-default-features  # 验证关闭 code-index 开关
npx tsc --noEmit                             # 前端类型检查
npm run build                                # 编译前端到 dist/
npm run tauri dev                            # 启动桌面端开发模式
npm run tauri build                          # 构建 sidecar + Windows 安装包
```

---

## 2. 文件结构

```text
contexta/
├── Cargo.toml                     # Cargo Workspace 根配置与共享依赖版本
├── package.json                   # 前端依赖与脚本
├── config.json                    # 示例/默认配置文件
├── README.md                      # 项目说明
├── AGENTS.md                      # 本文档
├── docs/
│   ├── DESIGN.md                  # 主设计文档
│   ├── HOMEPAGE_TREEMAP_DESIGN.md # 首页 Treemap 布局设计
│   └── RELATION_INDEX.md          # 关系索引技术方案
├── scripts/
│   ├── build-mcp.ps1              # 构建并拷贝 contexta-mcp sidecar
│   └── check-deps-updates.ps1     # 依赖更新检查脚本
├── .github/workflows/release.yml  # v* tag 自动构建发布 Windows 安装包
├── tests/
│   └── treemap.test.ts            # 前端 Treemap 单元测试
├── crates/
│   ├── contexta-core/             # 共享核心库（被 contexta-mcp 与 src-tauri 共用）
│   │   ├── Cargo.toml             # 含 default=["code-index"] feature 开关
│   │   ├── src/
│   │   │   ├── lib.rs             # 模块导出与常用 re-export
│   │   │   ├── error.rs           # CoreError 统一错误枚举
│   │   │   ├── paths.rs           # Home 数据目录与安装目录路径解析
│   │   │   ├── config.rs          # Config 读写与默认值
│   │   │   ├── fsutil.rs          # 原子写入、跨进程文件锁、路径规范化、目录移动
│   │   │   ├── slug.rs            # slug / id 校验与唯一化、标题锚点
│   │   │   ├── uri.rs             # ctxa:// URI 解析、校验与磁盘路径双向映射
│   │   │   ├── doc.rs             # Doc / DocMeta 与容错 YAML Frontmatter 编解码
│   │   │   ├── templates.rs       # 内置 Markdown 模板常量（templates/*.md）
│   │   │   ├── templates/         # project / repo / tech-stack / features / structure / glossary 等模板
│   │   │   ├── registry.rs        # Registry、ProjectEntry、RepoEntry、CwdContext 与多对多同步
│   │   │   ├── store.rs           # Store（文档 CRUD、乐观并发、软废弃、全库引用改写）
│   │   │   ├── stats.rs           # UsageStats（stats/usage.json 静默读取计数）
│   │   │   ├── inbox.rs           # Todo 待办、foundation_proposal 提议与确认流
│   │   │   ├── search.rs          # 线性扫描检索（降级兜底）与片段生成
│   │   │   ├── context.rs         # get_context 分层上下文包组装（含 4.5 节任务关联）
│   │   │   ├── scan.rs            # 仓库确定性扫描（Git 信息、目录树、语言与依赖清单）
│   │   │   ├── wall.rs            # 知识墙数据结构与生成（WallData / WallRow / Brick）
│   │   │   ├── llm.rs             # OpenAI 兼容本地小模型 HTTP 客户端
│   │   │   ├── mcp_tools.rs       # 共享 MCP 工具定义、JSON-RPC 分发与 ToolCtx
│   │   │   └── index/             # 关系索引子系统
│   │   │       ├── mod.rs         # IndexHandle、IndexStatus、IndexProgress、API 门面
│   │   │       ├── schema.sql     # SQLite DDL（node / doc / file / symbol / code_ref / doc_mention / edge / FTS5）
│   │   │       ├── db.rs          # IndexDb 打开/PRAGMA/schema 检查/损坏归档/reset_schema
│   │   │       ├── lease.rs       # 全量构建跨进程租约（LeaseGuard / LeaseToken / PID 存活检测）
│   │   │       ├── tokenize.rs    # Tokenizer（全角归一化、jieba cut_for_search、标识符拆分、词典）
│   │   │       ├── docs.rs        # 文档抽取（链接/code_refs/行内代码/术语）与增量/全量索引
│   │   │       ├── resolve.rs     # 关系解析（文档提及 + 代码引用 7 级置信度 + 噪声过滤）
│   │   │       ├── query.rs       # SearchScope、FTS5 文档检索、trigram/LIKE 符号检索
│   │   │       ├── graph.rs       # 按层迭代 k 层邻居遍历、评分加成、docs_for_code/code_for_doc/callers
│   │   │       ├── sync.rs        # 对账、MCP 8s 预算建索引、500ms 查询新鲜度检查
│   │   │       └── code/          # [feature = "code-index"] tree-sitter 符号级代码索引
│   │   │           ├── mod.rs     # index_repo、on_code_changed、refresh_if_stale、并行解析管线
│   │   │           ├── discover.rs# 文件发现（.gitignore/.contextaignore/排除目录/二进制/50k 上限）
│   │           ├── lang.rs    # Lang 枚举、扩展名映射、缓存 Query
│   │           ├── parse.rs   # ParsedFile/ParsedSymbol/ParsedRef 抽取（2s 超时保护）
│   │           ├── qualify.rs # 模块前缀与限定名生成
│   │           ├── imports.rs # 6 类语言导入/include 路径解析
│   │           └── queries/   # 9 个 .scm 查询文件（rust/typescript/tsx/javascript/python/go/java/c/cpp）
│   │   └── tests/
│   │       └── relation_index.rs  # 关系索引 11 项集成测试与本仓库自索引冒烟测试
│   └── contexta-mcp/              # 独立 stdio MCP sidecar（contexta-mcp.exe）
│       ├── Cargo.toml
│       └── src/
│           └── main.rs            # stdio JSON-RPC 2.0 主循环（日志只写 mcp.log）
├── src-tauri/                     # Tauri 2 桌面后端
│   ├── Cargo.toml
│   ├── tauri.conf.json
│   ├── capabilities/default.json
│   └── src/
│       ├── main.rs                # 桌面入口，调用 contexta_lib::run()
│       ├── lib.rs                 # 插件注册、窗口事件、setup 初始化、IPC 命令注册
│       ├── state.rs               # AppState 共享状态容器
│       ├── index_worker.rs        # IndexService 独立后台索引线程与事件派发
│       ├── watcher.rs             # 文件监听（知识目录 + 仓库工作区 code 过滤与防抖）
│       ├── mcp_http.rs            # EmbeddedMcpServer 内置 HTTP MCP 服务（默认 47315）
│       ├── tray.rs                # 系统托盘与独立托盘快捷小窗控制
│       ├── updater.rs             # UpdaterState 分级后台自动更新（patch/minor/major）
│       ├── llm/
│       │   ├── mod.rs
│       │   ├── runtime.rs         # LlmRuntime 门面（按配置路由本地/云端后端）
│       │   ├── local.rs           # LocalBackend（llama-server 子进程、Job Object、自动重启）
│       │   ├── cloud.rs           # CloudBackend（OpenAI 兼容云端模型状态与客户端）
│       │   └── download.rs        # DownloadManager（ModelScope/llama.cpp 下载解压）
│       ├── jobs/
│       │   ├── mod.rs             # JobQueue 单 worker 异步队列（RepoInit + 预留类型）
│       │   ├── repo_init.rs       # 仓库初始化扫描 + 小模型草稿生成 + 待办创建
│       │   └── prompts/           # system / repo / structure / tech_stack / features prompt
│       └── commands/              # Tauri IPC 命令层
│           ├── mod.rs             # CmdError 转换
│           ├── app.rs             # 应用信息、配置、更新与窗口控制
│           ├── registry.rs        # 项目/仓库 CRUD、关联、存储位置互移
│           ├── docs.rs            # 文档列表/读写/导入/检索（FTS5 + 降级）
│           ├── inbox.rs           # 待办列表与处理（触发索引更新与缓存失效）
│           ├── index.rs           # index_status / rebuild_index / get_related / open_contextaignore
│           ├── wall.rs            # 知识墙读取与已读标记
│           ├── llm.rs             # 本地小模型启停/测试/下载/导入
│           └── mcp.rs             # HTTP MCP 启停状态与客户端配置/Agent 规则片段
└── src/                           # React 19 前端
    ├── main.tsx                   # React 挂载入口
    ├── App.tsx                    # HashRouter 路由（/、/doc、/scope、/settings）+ 全局事件订阅
    ├── App.css                    # 主题 CSS 变量与全局样式
    ├── pages/
    │   ├── HomePage.tsx           # 首页（知识技能分栏视图 / 项目 Treemap 视图）
    │   ├── DocPage.tsx            # 所见即所得文档页（自动保存、ctxa:// 跳转）
    │   ├── ScopeDetailPage.tsx    # 板块/仓库详情页（/scope）
    │   ├── SettingsPage.tsx       # 设置页（外观、服务端口、本地组件、MCP 接入、关系索引）
    │   └── (FoundationPage/Onboarding/ProjectHome/ProjectSettings/UngroupedPage.tsx) # 早期未挂载页面
    ├── components/
    │   ├── TitleBar.tsx           # 自定义无边框标题栏
    │   ├── ProjectSwitcher.tsx    # 左上角项目/知识技能切换器与内联新建项目
    │   ├── TodoBell.tsx           # 右上角小铃铛待办浮层
    │   ├── CommandPalette.tsx     # 全局搜索/指令面板
    │   ├── UpdateModal.tsx        # 更新弹窗（Minor / Major）
    │   ├── TrayMenu.tsx           # 独立托盘菜单小窗
    │   ├── home/                  # FoundationSplitView / TreemapBlockCard
    │   ├── ui/                    # AppSelect / CircleCloseBtn / OutsidePointerDismiss / ToggleSwitch
    │   ├── wall/                  # BrickWall / Brick / WallView（知识墙预留）
    │   └── (DocDrawer/RepoDrawer/Sidebar/TodoCard/TodoList/LocalModelBanner/Markdown.tsx) # 复用或历史组件
    ├── store/                     # Zustand 全局状态
    │   ├── ui.ts                  # activeProject、config（语言/主题/字体）
    │   ├── projects.ts            # projects、ungrouped、initializingRepos
    │   ├── todos.ts               # 待办列表与拉取
    │   └── llm.ts                 # LLM 状态、本地资源检测与下载进度
    └── lib/
        ├── types.ts               # 前后端共享 TypeScript 接口
        ├── api.ts                 # Tauri invoke 封装
        ├── events.ts              # Tauri 事件订阅封装
        ├── i18n.ts                # 中英文文案表（zh-CN / en）
        ├── theme.ts               # 主题、窗口颜色、字体族与字号应用
        ├── markdownCodec.ts       # 保留 YAML Frontmatter 的 Markdown 正文编解码
        ├── homeBlocks.ts          # 首页知识块数据聚合
        └── treemap.ts             # Squarified Treemap 布局算法
```

---

## 3. 模块划分

| 层级 | 模块 | 核心职责 |
|---|---|---|
| **共享核心库** | `contexta-core` | 文件锁与原子写、`ctxa://` 路由、Frontmatter 文档读写、注册表、待办流、仓库扫描、知识墙、LLM HTTP 客户端、关系索引与 FTS5、MCP 全部 11 个工具实现。 |
| **关系索引** | `contexta-core::index` | 唯一持有 SQLite `index.db` 的模块；分为基础设施（`db`/`lease`）、分词检索（`tokenize`/`query`）、文档抽取（`docs`）、代码解析（`code/*`）、关系解析与图遍历（`resolve`/`graph`）、同步与降级（`sync`）。 |
| **独立 MCP** | `contexta-mcp` | 编译为 `contexta-mcp.exe` sidecar，脱离桌面应用通过 stdio 提供 JSON-RPC 2.0 MCP 服务；日志写入 `mcp.log`。 |
| **桌面后端** | `src-tauri` | 组合 `AppState`（索引后台线程 `IndexService`、内嵌 HTTP MCP、本地小模型进程与下载管理、串行 `JobQueue`、文件监听 `WatcherHandle`、分级更新 `UpdaterState`），并通过 `commands/*` 暴露 IPC 接口。 |
| **前端界面** | `src/` | 4 个主路由页面（`/`、`/doc`、`/scope`、`/settings`）+ 全局 `CommandPalette` / `UpdateModal`；通过 `lib/api.ts` 调用 IPC、通过 `lib/events.ts` 监听后端推送并同步 Zustand store。 |

### 3.1 Rust 代码逻辑分层（3 层 8 模块）

物理上保留 3 个 Crate（保持 `contexta-core` 无 Tauri 宿主依赖，确保独立 `contexta-mcp.exe` 轻量秒启）；逻辑上所有 Rust 代码按以下 3 层 8 模块组织，**不单独设立“调度层”**：

```mermaid
flowchart TB
  subgraph Top["1. 上层：接入与业务编排"]
    WEB["Web 接口模块\n(commands/*)"]
    MCP["Agent MCP 模块\n(mcp_tools / contexta-mcp / mcp_http)"]
    HOST["桌面宿主与用例编排\n(lib / state / tray / updater / watcher / jobs)"]
  end

  subgraph Mid["2. 中间层：知识领域与分析核心 (contexta-core)"]
    KB["知识与文档领域\n(uri / doc / registry / store / inbox / context / wall / scan)"]
    ANALYZE["代码与文本分析引擎\n(tree-sitter / jieba / resolve / graph)"]
  end

  subgraph Bot["3. 下层：基础设施模块"]
    LLM["LLM 接入模块\n(core::llm + runtime / local / cloud / download)"]
    SQLITE["SQLite 索引管理模块\n(index::{mod,db,lease,docs,query,sync} + index_worker)"]
    FILE["文件与配置管理模块\n(fsutil / paths / config / error)"]
  end

  WEB & MCP & HOST --> KB
  WEB & MCP --> ANALYZE
  HOST --> LLM & SQLITE & FILE
  KB --> FILE & SQLITE
  ANALYZE --> SQLITE & FILE
```

| 逻辑分层 | 模块 | 核心职责 | 对应源码 |
|---|---|---|---|
| **上层：接入与编排** | **Web 接口模块** | 对接 React 前端，暴露 Tauri IPC 与事件通知（参数校验、调用下层、错误转换） | `src-tauri/src/commands/*` |
| **上层：接入与编排** | **Agent MCP 模块** | 对接外部大模型 Agent（JSON-RPC 2.0 与 11 个工具，双传输共用同一协议核心） | `crates/contexta-core/src/mcp_tools.rs`、`crates/contexta-mcp/src/main.rs`、`src-tauri/src/mcp_http.rs` |
| **上层：接入与编排** | **桌面宿主与用例编排** | 窗口/托盘/更新、文件变更监听（Watcher），以及串联“扫描 + LLM + 待办”的业务任务流 | `src-tauri/src/{main,lib,state,tray,updater,watcher}.rs`、`src-tauri/src/jobs/*` |
| **中间层：核心领域** | **知识与文档领域** | 三层知识 URI 路由、Frontmatter 文档模型、注册表、上下文拼装、待办审批流、知识墙、仓库扫描 | `crates/contexta-core/src/{uri,doc,templates,slug,registry,store,inbox,context,wall,stats,search,scan}.rs` |
| **中间层：核心领域** | **代码与文本分析引擎** | `tree-sitter` 9 语言符号解析、`jieba` 分词、文档/代码关系推导与 k 层图遍历 | `crates/contexta-core/src/index/{tokenize,resolve,graph}.rs`、`crates/contexta-core/src/index/code/*` |
| **下层：基础设施** | **LLM 接入模块** | 统一 `LlmClient` 与 `LlmRuntime` 门面，隔离本地端侧（进程/下载）与云端 OpenAI 兼容实现 | `crates/contexta-core/src/llm.rs`、`src-tauri/src/llm/{mod,runtime,local,cloud,download}.rs` |
| **下层：基础设施** | **SQLite 索引管理模块** | `index.db` 连接池、WAL/FTS5、Schema、多进程租约，以及自身内部的异步索引队列 | `crates/contexta-core/src/index/{mod,db,lease,docs,query,sync}.rs`、`src-tauri/src/index_worker.rs` |
| **下层：基础设施** | **文件与配置管理模块** | 路径解析、原子写入、跨进程 `.lock` 文件锁、`config.json` 读写与统一错误码 | `crates/contexta-core/src/{fsutil,paths,config,error}.rs` |

**分层与归并约定**：
- **单向依赖**：只允许 `上层 → 中间层 → 下层`（及上层编排调用下层基础模块），禁止底层反向依赖业务领域（如 `LlmRuntime` 不得感知文档、待办、仓库逻辑）。
- **调度按职责消化**：`IndexService`（`index_worker.rs`）属于 SQLite 索引的异步写队列，必须与 LLM 隔离；`JobQueue`（`jobs/*`）属于跨模块用例编排，归在上层且支持随本地（单并发）/云端（可并发）演进。

### MCP 工具清单（共 11 个，定义于 `crates/contexta-core/src/mcp_tools.rs`）

- 读与检索：`get_context`、`list_docs`、`read_doc`、`search`（支持 `kinds: ["doc"|"symbol"]`）、`get_related`、`find_symbol`、`list_projects`
- 写与管理：`write_doc`（支持 `code_refs`）、`deprecate_doc`（写入 `replaced_by`）、`propose_foundation`、`register_repo`

---

## 4. 类型与关系（Rust 组合 / Enum / Trait 与前端依赖）

> Rust 不使用传统的面向对象类继承；项目通过 **struct 组合**、`enum` 变体、`From` / `Error` 等 trait 实现分层与复用。

### 4.1 后端核心类型关系

```mermaid
classDiagram
  direction TB

  class Home {
    +root: PathBuf
    +index_db_path() PathBuf
    +registry_path() PathBuf
    +ensure_layout() Result
  }

  class Registry {
    +version: u32
    +projects: Vec~ProjectEntry~
    +repos: Vec~RepoEntry~
    +resolve_cwd(cwd) CwdContext
  }

  class ProjectEntry {
    +slug: String
    +name: String
    +repos: Vec~String~
  }

  class RepoEntry {
    +id: String
    +name: String
    +path: String
    +storage: String
    +knowledge_root(home) PathBuf
  }

  class Store {
    +home: &Home
    +reg: &Registry
    +read(uri) Doc
    +write(uri, WriteInput) WriteResult
    +deprecate(uri, ...)
    +rewrite_uri_references_with_uris(...)
  }

  class Doc {
    +meta: DocMeta
    +extra: Mapping
    +body: String
    +parse(raw) Doc
  }

  class DocMeta {
    +uri: String
    +title: String
    +kind: String
    +terms: Vec~String~
    +related: Vec~String~
    +code_refs: Vec~String~
    +replaced_by: Option~String~
  }

  class Uri {
    <<enum>>
    Foundation
    Project
    Repo
    +parse(s) Uri
    +to_path(home, reg) PathBuf
    +from_path(path, home, reg) Option~Uri~
  }

  class CoreError {
    <<enum>>
    InvalidArgument
    InvalidUri
    NotFound
    Conflict
    Forbidden
    LockTimeout
    Internal
  }

  class CmdError {
    +code: String
    +message: String
  }

  class ToolCtx {
    +home: Home
    +index: Option~Arc~IndexHandle~~
  }

  class IndexHandle {
    -writer: Mutex~IndexDb~
    -readers: Mutex~Vec~Connection~~
    +readonly: bool
    +search_docs(...)
    +find_symbols(...)
    +neighbors(...)
    +docs_for_code(...)
    +code_for_doc(...)
    +callers(...)
    +status() IndexStatus
    +reset_schema()
  }

  class IndexDb {
    +conn: Connection
    +path: PathBuf
    +readonly: bool
    +execute_immediate(f)
  }

  class AppState {
    +home: Home
    +index: IndexService
    +llm: LlmRuntime
    +downloads: DownloadManager
    +mcp_http: EmbeddedMcpServer
    +updater: UpdaterState
    +jobs: JobQueue
  }

  class IndexService {
    -handle: Option~Arc~IndexHandle~~
    -tx: Sender~IndexTask~
    +notify_docs_changed(uris)
    +notify_code_changed(repo_id, rel_paths)
    +enqueue_reconcile_repo(repo_id)
    +enqueue_rebuild_all()
  }

  class EmbeddedMcpServer {
    -home: Home
    -index: Option~Arc~IndexHandle~~
    -app: AppHandle
  }

  class WatcherHandle {
    -debouncer: Arc~Mutex~Debouncer~~
    -watched_repos: Arc~Mutex~HashSet~PathBuf~~~
    +refresh_watched_repos(home)
  }

  Registry *-- ProjectEntry
  Registry *-- RepoEntry
  Store --> Home
  Store --> Registry
  Store ..> Uri
  Store ..> Doc
  Doc *-- DocMeta
  CoreError ..> CmdError : From~CoreError~

  ToolCtx *-- Home
  ToolCtx o-- IndexHandle
  IndexHandle *-- IndexDb

  AppState *-- Home
  AppState *-- IndexService
  AppState *-- EmbeddedMcpServer
  AppState *-- LlmRuntime
  AppState *-- DownloadManager
  AppState *-- UpdaterState
  AppState *-- JobQueue
  IndexService o-- IndexHandle
  EmbeddedMcpServer o-- IndexHandle
  WatcherHandle ..> IndexService : 投递文档/代码变更
  EmbeddedMcpServer ..> ToolCtx : handle_jsonrpc
```

### 4.2 关系索引数据流

```mermaid
flowchart LR
  MD["Markdown 知识文件"] --> DOCS["index::docs"]
  SRC["仓库源代码"] --> CODE["index::code (tree-sitter)"]
  TOK["index::tokenize (jieba)"] --> DOCS
  TOK --> CODE
  TOK --> QRY["index::query"]
  DOCS --> DB[("~/.contexta/index.db\n(WAL + FTS5)")]
  CODE --> DB
  DB --> RES["index::resolve"]
  RES --> DB
  DB --> QRY
  DB --> GR["index::graph"]
  QRY --> MCP["mcp_tools / commands::index"]
  GR --> MCP
```

### 4.3 前端状态与页面关系

```mermaid
flowchart TD
  APP["App.tsx (HashRouter + subscribeEvents)"] --> HOME["HomePage (/)"]
  APP --> DOC["DocPage (/doc)"]
  APP --> SCOPE["ScopeDetailPage (/scope)"]
  APP --> SET["SettingsPage (/settings)"]
  APP --> CMD["CommandPalette"]
  APP --> UPD["UpdateModal"]

  HOME --> PS["ProjectSwitcher"]
  HOME --> TB["TodoBell"]
  HOME --> FSV["FoundationSplitView"]
  HOME --> TBC["TreemapBlockCard"]

  HOME & DOC & SCOPE & SET --> STORES["Zustand Stores\n(ui / projects / todos / llm)"]
  STORES & CMD & SET --> API["lib/api.ts (Tauri invoke)"]
  APP & SET --> EV["lib/events.ts (Tauri listen)"]
```

---

## 5. 给编码 Agent 的约定

1. **不要直接写基石层知识**：编写代码或知识文档时，通用经验应先写入项目/仓库层，再调用 `propose_foundation` 提交待办。
2. **索引是派生数据**：所有写入路径均为“读文件 → 抽取 → 写库”；任何索引失败（`SQLITE_BUSY`、损坏、版本不匹配）都不能让 `write_doc` / `register_repo` 等主操作失败，必须降级并记 warn 日志。
3. **保持 `crates/contexta-core` 为单一事实源**：MCP 工具逻辑只改 `crates/contexta-core/src/mcp_tools.rs`，由 `contexta-mcp` 与内嵌 HTTP MCP 共用。
4. **Windows 与多进程安全**：
   - `index.db` 永远放在 `~/.contexta/` 下，不要移入仓库目录；watcher 必须忽略 `index.db*` 与 `.git/`。
   - 重建索引优先使用 `IndexHandle::reset_schema()`（`BEGIN EXCLUSIVE`），避免在 Windows 上尝试删除正被其他 MCP 进程占用的数据库文件。
   - `contexta-mcp` 日志只写文件 `mcp.log`，禁止向 stdout 打印非 JSON-RPC 内容。
5. **代码解析与扩展**：
   - 新增或升级 tree-sitter 语法包后，必须跑 `cargo test -p contexta-core --test relation_index` 验证 9 个 `.scm` 查询文件仍有效。
   - 关闭 `code-index` feature 时，需保持 `cargo check -p contexta-core --no-default-features` 通过。
6. **遵守三层依赖边界**：新增 Rust 功能时，纯基础设施（文件锁/SQLite/LLM 协议）不反向依赖知识领域或桌面宿主；`contexta-core` 不得引入 Tauri 或 GUI 依赖；跨模块业务流程（如 `RepoInit`）放在 `src-tauri/src/jobs/` 编排，不要写进底层 `llm/` 或 `index/`。
7. **文档同步提醒**：修改 MCP 工具 schema、frontmatter 字段或索引行为时，注意同步 [docs/RELATION_INDEX.md](docs/RELATION_INDEX.md) 与 [docs/DESIGN.md](docs/DESIGN.md)。
8. **前端优先使用 `@headlessui/react` 预定义组件**：新增或重构交互控件时，优先使用 `@headlessui/react`（v2）及项目封装的基础组件，禁止手写简易下拉、弹窗遮罩、原生 `<select>` 或 `role="switch"` / `role="dialog"`：
   - 下拉菜单：`Menu`（`MenuButton` / `MenuItems` / `MenuItem` / `MenuSeparator`，如 [ProjectSwitcher.tsx](src/components/ProjectSwitcher.tsx)）
   - 浮层面板：`Popover`（`PopoverButton` / `PopoverPanel`，如 [TodoBell.tsx](src/components/TodoBell.tsx)）
   - 模态弹窗：`Dialog`（`DialogBackdrop` / `DialogPanel` / `DialogTitle`，如 [CommandPalette.tsx](src/components/CommandPalette.tsx)、[UpdateModal.tsx](src/components/UpdateModal.tsx)）
   - 选择器：`AppSelect`（基于 `Listbox`，已配置 `anchor` 浮层定位避免被 `overflow-hidden` 卡片裁剪，见 [AppSelect.tsx](src/components/ui/AppSelect.tsx)）
   - 开关与单选组：`ToggleSwitch`（基于 `Switch`，见 [ToggleSwitch.tsx](src/components/ui/ToggleSwitch.tsx)）、`RadioGroup` / `Radio`（如 [SettingsPage.tsx](src/pages/SettingsPage.tsx)），以及按需使用的 `Combobox`、`Disclosure`、`Tabs`
   - **Tauri 拖拽区兼容约定**：非模态的 `Menu` / `Popover` 建议设置 `modal={false}` 并配合 [OutsidePointerDismiss](src/components/ui/OutsidePointerDismiss.tsx)（捕获阶段监听 `pointerdown`），确保点击 `TitleBar` 的 `data-tauri-drag-region` 区域时也能立即关闭浮层。
9. **前端优先使用 Tailwind CSS 预定义类名**：编写样式时统一使用 Tailwind CSS 预定义设计 token，禁止使用 `max-w-[740px]`、`text-[13px]`、`rounded-[12px]`、`border-[#E4E7EC]`、`shadow-[...]` 等方括号任意值（arbitrary values）及非常规数字刻度（如 `max-w-185`、`h-4.75`）：
   - 容器与最大宽度：优先使用语义化预设档位（`max-w-xs` ~ `max-w-4xl`、`w-md`、`w-56`、`w-72`、`w-3/5` 等）与标准间距/尺寸刻度（`0.5`、`1`、`2`、`3`、`4`、`5`、`6`、`8`、`9`、`10`、`12`、`16`、`20`、`24`、`64` 等）。
   - 排版、圆角与阴影：字号使用 `text-xs` / `text-sm` / `text-base` / `text-lg`，圆角使用 `rounded-sm` / `rounded-md` / `rounded-lg` / `rounded-xl` / `rounded-2xl` / `rounded-full`，阴影与模糊使用 `shadow-xs` / `shadow-sm` / `shadow-md` / `shadow-xl` / `shadow-2xl` 与 `backdrop-blur-xs` / `backdrop-blur-sm`。
   - 颜色与透明度：使用 Tailwind 标准色板（`slate-*`、`zinc-*`、`blue-*`、`amber-*`、`emerald-*`、`red-*` 等）及内置透明度修饰符（如 `bg-black/5`、`hover:bg-white/8`）。
   - 动态值与 CSS 变量：引用 CSS 变量使用 Tailwind v4 括号简写（如 `min-w-(--button-width)`、`border-(--ctx-window-bg)`）；仅在确实无法用预定义类名表达的动态计算场景（如 Treemap 绝对定位坐标、动态列数 `gridTemplateColumns`）使用内联 `style`。
