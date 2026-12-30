# Contexta 通用文件夹 Explore Agent 实施方案与执行计划

> 状态：方案评审 / 待实施 ｜ 关联文档：[DESIGN.md](./DESIGN.md) · [RELATION_INDEX.md](./RELATION_INDEX.md)
>
> **适用范围**：支持用户将任意异构本地文件夹（C/C++ 等代码仓库、Markdown/DOCX/PDF 文档堆、Blender/3D 设计稿、图片素材库或混合目录）接入项目，由内嵌 Explore Agent 自主侦察并沉淀为 `ctxa://` 知识文档。

---

## 0. 目录

1. [背景、目标与已确认约束](#1-背景目标与已确认约束)
2. [初步设想可行性评估（Goose / Codex-rs / CodeGraph）](#2-初步设想可行性评估goose--codex-rs--codegraph)
3. [推荐总体架构（严格对齐 3 层 8 模块）](#3-推荐总体架构严格对齐-3-层-8-模块)
4. [核心模块详细设计](#4-核心模块详细设计)
   - 4.1 文件夹模型向后兼容泛化
   - 4.2 确定性文件夹画像（Folder Profiler）
   - 4.3 `LlmClient` 升级：Tool Calling + Prompt-JSON 降级 + Vision 多模态
   - 4.4 `ExploreBackend` 抽象与内嵌 `ExploreRunner`
   - 4.5 可插拔只读工具箱（通用 / CodeGraph / 文档 / 3D 与视觉）
   - 4.6 动态文档规划、断点续跑与待办审批流
5. [Rust 依赖选型与构建开关](#5-rust-依赖选型与构建开关)
6. [分阶段执行计划与里程碑（M0–M6）](#6-分阶段执行计划与里程碑m0m6)
7. [测试策略与降级容错矩阵](#7-测试策略与降级容错矩阵)
8. [V2 演进路线：Sidecar 接入外部 Agent（Goose / Codex）](#8-v2-演进路线sidecar-接入外部-agentgoose--codex)

---

## 1. 背景、目标与已确认约束

### 1.1 现状痛点
当前 Contexta 的仓库初始化链路（`crates/contexta-core/src/scan.rs` + `src-tauri/src/jobs/repo_init.rs`）假设每个接入的目录都是**标准软件代码仓库**：
- `scan_repo()` 仅扫描 Git 信息、前 2 层目录树、代码扩展名统计、依赖清单与 README。
- `run_repo_init()` 采用单轮固定流水线，强制生成 `repo.md`、`structure.md`、`tech-stack.md`、`features.md`。
- `LlmClient`（`crates/contexta-core/src/llm.rs`）仅支持纯文本单轮对话，不支持多轮 Tool Calling，也不支持图像输入。

当用户在一个项目下陆续接入**散落各处的异构文件夹**（如 Blender 3D 工程目录、策划/研究 PDF+DOCX+MD 文件夹、C++ 工程、或代码与资产混放的目录）时，现有初始化机制无法理解内容。

### 1.2 已确认产品与工程约束
1. **双模型兼容**：本地 `MiniCPM5-2B`（`llama-server`）与云端 OpenAI 兼容模型**都要支持**；第一版优先跑通端到端闭环，后续再打磨效果。
2. **先内嵌、后 Sidecar**：V1 阶段全部以**纯 Rust 内嵌**在 `contexta-core` / `src-tauri` 中运行（零 Python/Node 安装前提），架构上为 V2 的 Sidecar 模式预留适配器边界。
3. **支持看懂画面内容**：对于 Blender 工程（`.blend`）、图片素材、含图 PDF 等视觉资产，不仅提取结构化元数据，还需要提取/渲染画面并由视觉模型理解内容。
4. **文档结构动态化**：代码仓库可沿用成熟骨架；非代码或混合文件夹不强行套用 `tech-stack.md` / `features.md`，允许 Explore Agent 按文件夹实际内容动态决定产出哪些文档。

---

## 2. 初步设想可行性评估（Goose / Codex-rs / CodeGraph）

针对最初设想的「`aaif-goose/goose` 读非代码 + `codex-rs` 读代码 + `codegraph` 建持久化代码关系」，逐项做工程可行性评估如下：

| 组件设想 | 结论 | 详细技术依据 | 推荐替代/落地策略 |
|---|---|---|---|
| **`codegraph`**（持久代码关系） | **高度可行，且无需引入外部仓库** | Contexta 自身已在 `crates/contexta-core/src/index/` 完整实现了纯 Rust、SQLite WAL 多进程安全的 **tree-sitter 符号级 CodeGraph**（支持 C/C++、Rust、TS/JS、Python、Go、Java，已含定义/导入/调用/类型/继承边，以及 `find_symbols`、`neighbors`、`callers`、`docs_for_code`）。若再引入外部 CodeGraph（如基于 SurrealDB/libSQL 的仓库），会造成双数据库、重复解析与多进程锁冲突。 | **直接复用现有 `IndexHandle` 作为 CodeGraph 引擎**，仅补齐面向 Explore Agent 的少量高层查询（文件符号大纲、入口文件识别、目录依赖聚合）。 |
| **`codex-rs` 直接内嵌读代码** | **直接 Cargo 内嵌不可行；思想与协议可借鉴，V2 可走 Sidecar** | 1. `openai/codex` 的 `codex-core` 深度耦合其整个 workspace（`codex-exec-server`、`codex-network-proxy`、`codex-login`、sandbox 等十余个内部 crate），官方尚未提供干净的独立嵌入式 library 边界，推荐接入方式是 `codex app-server` 子进程。<br>2. `codex-rs` 强绑定 OpenAI **Responses API** 与特定工具格式，难以兼容本地 `llama-server`（`/v1/chat/completions` + `MiniCPM5-2B`）及各类国内 OpenAI 兼容云端模型。 | V1 在 `contexta-core` 内嵌 **Code Explorer 工具集**（借鉴 `codex-rs` 的只读沙箱、行号读取、token 裁剪与输出预算控制，并叠加现有 CodeGraph）；V2 通过 `ExploreBackend` trait 以 sidecar 对接 `codex app-server`。 |
| **`aaif-goose/goose` 直接内嵌读非代码** | **直接 Cargo 内嵌风险极高；工具集思路可复用，V2 可走 ACP Sidecar** | 1. `crates/goose` 是完整桌面/CLI Agent 应用核心，依赖树庞大（多套 Provider SDK、完整 MCP 运行时、独立 session 存储等），直接引入极易与 Contexta 当前的 Rust Edition 2024、`rusqlite 0.44`、`reqwest 0.12` 冲突，且会显著膨胀 Tauri 安装包。<br>2. Goose 本身并不原生支持 Blender 渲染看图，其非代码能力本质是「文档解析工具 + 多轮 Tool-Calling Loop」。 | V1 在 `contexta-core` 内嵌轻量统一引擎 + **General/Doc/3D 工具集**（纯 Rust 文档解析 + Blender 元数据/渲染 + 视觉看图）；V2 通过 `ExploreBackend` trait 以 sidecar 对接 `goose-acp-server`。 |

### 核心结论
**“按内容分治探索 + 持久化 CodeGraph”的思路完全正确**；但 V1 阶段在“先内嵌 + 同时兼容 `MiniCPM5-2B` 与云端模型 + 支持视觉看图”的约束下，**不应把 `goose` 和 `codex-rs` 两个完整应用的代码库硬塞进 `Cargo.toml`**，而应当：
1. 在 `contexta-core` 实现一套**轻量、统一、纯 Rust 内嵌的 `ExploreRunner`**（同时定义 `ExploreBackend` trait，保证 V2 可无痛插拔 `goose` / `codex-rs` sidecar）。
2. 通过 **双模式/可组合工具包（Code Profile + General/Doc/Creative Profile）** 实现专精探索，且天然支持**混合文件夹**（同一目录里既有 C++ 代码、又有 PDF 设计文档和 Blender 模型）。
3. **直接复用 Contexta 现有的 SQLite + tree-sitter 关系索引**作为持久化 CodeGraph。

---

## 3. 推荐总体架构（严格对齐 3 层 8 模块）

保持 `AGENTS.md` 中的单向依赖原则（`上层 → 中间层 → 下层`），不新增独立调度层，不破坏 `contexta-mcp.exe` 的轻量化。

```mermaid
flowchart TB
  subgraph Top["上层：接入与用例编排 (src-tauri)"]
    CMD["commands/registry.rs\n注册任意文件夹 (Git / 非Git)"]
    JOBS["jobs/mod.rs + jobs/explore.rs\n后台 Explore 任务流 + 进度事件 + 待办"]
  end

  subgraph Mid["中间层：知识领域与分析引擎 (contexta-core)"]
    PROF["explore/profile.rs\n确定性文件夹画像 (Profiler)"]
    RUNNER["explore/runner.rs\nExploreBackend Trait + 内嵌 ReAct 循环"]
    PLAN["explore/plan.rs\n动态文档规划 + 断点 (.explore-state.json)"]
    TOOLS["explore/tools/*\n统一只读工具箱"]
    T_FS["fs 工具\nlist/glob/grep/read"]
    T_CODE["codegraph 工具\n复用 IndexHandle"]
    T_DOC["doc 工具\nPDF/DOCX/PPTX/MD"]
    T_VIS["creative/vision 工具\n.blend/glTF/图片/渲染+VLM"]
    STORE["store.rs + inbox.rs\n写入 ctxa:// 草稿 + 创建审批待办"]
  end

  subgraph Bot["下层：基础设施"]
    LLM["core::llm\nchat_with_tools + Prompt-JSON + Vision"]
    IDX["core::index (index.db)\n持久化 SQLite + tree-sitter CodeGraph"]
    FS["fsutil / paths / config"]
  end

  CMD --> JOBS
  JOBS --> PROF --> RUNNER --> PLAN --> STORE
  RUNNER --> TOOLS
  TOOLS --> T_FS & T_CODE & T_DOC & T_VIS
  RUNNER --> LLM
  T_CODE --> IDX
  T_VIS --> LLM
  STORE --> FS & IDX
```

### 一次文件夹接入的端到端流程

```mermaid
sequenceDiagram
  participant User as 用户 (UI)
  participant Reg as Registry / JobQueue
  participant Idx as IndexService (CodeGraph)
  participant Prof as FolderProfiler
  participant Agent as ExploreRunner (Embedded)
  participant LLM as LlmClient (Local/Cloud/VLM)
  participant Store as Store & TodoBell

  User->>Reg: 接入文件夹 D:\Projects\MyScene (选择归属项目)
  Reg->>Prof: Phase 0: 秒级确定性画像扫描
  Prof-->>Reg: FolderProfile (tags: ["code:cpp", "3d:blender", "docs:pdf"])
  opt 包含代码标签
    Reg->>Idx: 触发/等待当前源的 tree-sitter CodeGraph 建索引（带超时预算）
  end
  Reg->>Agent: Phase 1: 按画像挂载对应工具包并启动探索
  loop 多轮只读探索 (受步数与 token 预算约束)
    Agent->>LLM: 发送系统提示 + 画像摘要 + 可用工具
    LLM-->>Agent: ToolCall (如 codegraph_outline / doc_toc / inspect_blend / inspect_image)
    Agent-->>Agent: 沙箱内只读执行工具，裁剪结果并写断点
  end
  Agent->>LLM: Phase 2: 汇总产出动态文档清单与正文
  Agent->>Store: 写入 ctxa://repo/<id>/*.md (status: draft) + 更新关系索引
  Store-->>User: TodoBell 弹出「文件夹初始化草稿待确认」
```

---

## 4. 核心模块详细设计

### 4.1 文件夹模型向后兼容泛化

为避免全库破坏性重构，V1 **保留 `ctxa://repo/<id>/...` URI 协议与 `Registry.repos` 字段名**，通过向后兼容的可选字段扩展 `RepoEntry`（`crates/contexta-core/src/registry.rs`）：

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub storage: String, // "in_repo" | "local"
    pub added: String,
    /// 新增：文件夹类型标签（由 Profiler 自动填充，向后兼容默认空）
    #[serde(default)]
    pub source_kind: String, // "code" | "docs" | "creative_3d" | "media" | "mixed" | ""
    /// 新增：是否为 Git 仓库（false 表示普通散落文件夹）
    #[serde(default)]
    pub is_git: bool,
}
```

**接入行为调整**：
- 新增参数 `detect_git_root: bool`（或前端弹窗自动提示）：
  - 若选中目录自身含 `.git` → `is_git = true`，默认 storage 按用户配置（`local` 或 `in_repo`）。
  - 若选中目录**不含 `.git`** → 不再强制上溯误抓父级无关仓库，默认以当前选中目录直接注册，`is_git = false`，且**默认 `storage = "local"`**（知识存 `~/.contexta/repos/<id>/contexta/`，避免在用户的设计稿/文档目录里写入 `.contexta/` 污染原文件夹）。
- `watcher.rs` 同步适配：非代码文件夹同样监听变更，但在 `IndexService` 中仅对包含代码文件的源执行 `tree-sitter` 代码索引，避免对纯 Blender/图片目录空跑代码解析。

### 4.2 确定性文件夹画像（Folder Profiler）

新增 `crates/contexta-core/src/explore/profile.rs`，作为 `scan.rs` 的泛化升级版（保留原 `scan_repo` 兼容）：

- **输入**：任意目录 `root: &Path`（带最大扫描文件数上限如 20,000 与目录排除表 `.git`, `node_modules`, `target`, `build`, `.contexta`）。
- **输出**：`FolderProfile`（序列化缓存到 `~/.contexta/repos/<id>/facts.json`）：
  - `primary_kind`: `Code | Docs | Creative3D | Media | Mixed | Unknown`
  - `tags`: 多标签列表，例如 `["code:cpp", "docs:pdf", "docs:markdown", "3d:blender", "media:image"]`
  - `stats`: 按类别聚合的文件数量与总字节数（代码 / 文档 / 3D 资产 / 图片 / 音视频 / 其他二进制）
  - `top_tree`: 前 2–3 层精简目录树（受行数预算控制）
  - `code_facts`: 若含代码，复用现有 `scan_repo` 的 Git、语言分布、manifest、README 摘要
  - `notable_files`: 自动挑出的高价值入口文件（如 `README*`, `CMakeLists.txt`, `Cargo.toml`, 最大的或顶层的 `.blend` / `.pdf` / `.docx`）

**路由规则**：
- 含 `code:*` → 挂载 **FS 工具 + CodeGraph 工具**；
- 含 `docs:*` → 挂载 **FS 工具 + Document 工具**；
- 含 `3d:*` 或 `media:*` → 挂载 **FS 工具 + 3D/Media + Vision 看图工具**；
- 混合目录自动叠加对应工具集，无需硬拆成多个隔离进程。

### 4.3 `LlmClient` 升级：Tool Calling + Prompt-JSON 降级 + Vision 多模态

在 `crates/contexta-core/src/llm.rs` 扩展，同时保持现有 `chat()` 方法 100% 兼容：

1. **多模态消息模型**：
   将消息内容抽象为 `MessageContent::Text(String)` 与 `MessageContent::Parts(Vec<ContentPart>)`，其中 `ContentPart::ImageUrl { url: "data:image/png;base64,..." }` 遵循标准 OpenAI Chat Completions Vision 格式（同时兼容云端 GPT-4o / Claude 兼容网关 / Gemini / Qwen-VL 与本地支持 `--mmproj` 的 `llama-server`）。
2. **Tool Calling 双模式协议（核心：让 `MiniCPM5-2B` 和云端模型都能跑）**：
   - `ToolCallMode::Native`：在请求体传标准 OpenAI `tools: Vec<ToolDef>` 与 `tool_choice: "auto"`，解析响应中的 `message.tool_calls`。默认用于云端模型，或用户开启原生函数调用的本地模型。
   - `ToolCallMode::PromptJson`：在 System Prompt 中注入精简工具清单与严格 JSON 调用格式（例如输出 ```` ```tool_call\n{"name":"list_dir","arguments":{"path":"."}}\n``` ````），由 Rust 侧容错解析器提取工具调用并把工具输出作为 `user` 消息反馈。**用于本地 `MiniCPM5-2B` 或任何返回 400 不支持 `tools` 参数的端点**；当 `Native` 模式收到 400/不支持工具错误时自动降级到 `PromptJson`。
3. **`LlmConfig` 最小增量配置**（`crates/contexta-core/src/config.rs`，全部 `#[serde(default)]`）：
   - `vision_mode`: `"auto" | "dedicated" | "disabled"`（默认 `"auto"`：云端模型尝试直接传图，或使用单独配置的视觉端点；本地支持配置可选的 `mmproj_path` 传递给 `llama-server --mmproj`）
   - `vision_base_url` / `vision_api_key` / `vision_model`（当主模型是纯文本模型如 DeepSeek-V3 或本地 2B 时，用户可单独配一个便宜的云端 VLM 专门负责看图）
   - `blender_path`: `String`（留空则自动探测 Windows 常见安装目录与 `PATH` 中的 `blender.exe`）

### 4.4 `ExploreBackend` 抽象与内嵌 `ExploreRunner`

新增 `crates/contexta-core/src/explore/` 模块：

```rust
#[async_trait]
pub trait ExploreBackend: Send + Sync {
    fn name(&self) -> &'static str;
    async fn explore(
        &self,
        ctx: &ExploreContext<'_>,
        progress: &(dyn Fn(&str, &str) + Send + Sync),
    ) -> Result<ExploreOutput>;
}
```

- **V1 实现：`EmbeddedExploreBackend`**（`explore/runner.rs`）：
  - **沙箱安全**：所有工具路径必须通过 `canonicalize` 并验证位于目标文件夹 `root` 之内，严格**只读**（严禁执行任意 shell 命令或修改用户原文件夹）。
  - **预算保护**：
    - 云端模型默认最大探索轮次 `max_steps = 16`、单次工具输出上限 `6,000 chars`、总上下文软上限按 `effective_ctx_size()` 的 70% 自动滚动摘要/截断旧工具输出。
    - 本地 2B 小模型默认收敛预算 `max_steps = 6`、单次工具输出上限 `1,800 chars`，并开启“连续 2 轮无法解析有效工具调用 → 立即跳出循环并基于已采集事实生成总结”的防死循环保护。
  - **模型能力感知的探索策略**：
    - 云端强模型：自主决定探索路径（`Explore → Plan Docs → Write Docs`）。
    - 本地 `MiniCPM5-2B`：启用 **Guided Explore（引导式探索）**——Rust 先确定性预采集关键线索（目录树、CodeGraph 顶层模块/入口、前几个文档目录、`.blend` 结构与预览描述），把浓缩线索作为初始观察喂给 2B 模型，允许它做有限次补充查询后再产出文档，大幅提升 2B 的成功率。

### 4.5 可插拔只读工具箱（`explore/tools/`）

全部工具实现统一 trait `ExploreTool`，按 `FolderProfile` 动态注册给 Agent：

#### A. 通用文件系统工具（借鉴 `codex-rs` / `goose`）
| 工具名 | 功能 | 裁剪与安全策略 |
|---|---|---|
| `list_dir` | 列出指定相对目录（含文件大小、类型、子项数） | 最多返回 100 项，自动跳过 `.git`/`target`/`node_modules` |
| `glob_files` | 按 glob 模式查找文件 | 基于 `ignore` crate，遵守 `.gitignore`/`.contextaignore`，最多 100 条 |
| `grep_text` | 在文本/源码文件中按关键字或正则搜索 | 自动跳过二进制文件，最多返回 50 条匹配（含行号与前后 1 行） |
| `read_file` | 按行范围读取文本文件（`start_line`, `end_line`） | 单次最多 200 行，单行超 500 字符截断 |

#### B. 持久化 CodeGraph 工具（直接复用现有 `contexta-core::index::IndexHandle`）
> **无需外部 CodeGraph**：在 `crates/contexta-core/src/index/graph.rs` 与 `query.rs` 补充 2~3 个轻量只读查询即可。

| 工具名 | 底层实现 | 用途 |
|---|---|---|
| `code_overview` | 新增聚合查询 `IndexHandle::repo_code_overview(repo_id)` | 返回该仓各目录文件数、语言分布、高频被引用核心符号（按入度排序）、入口文件猜测（`main`/`lib`/`index`/`CMakeLists`） |
| `code_find_symbol` | 复用现有 `IndexHandle::find_symbols` | 按符号名/前缀/类型定位类、函数、结构体及其文件行号 |
| `code_file_outline` | 新增查询 `IndexHandle::file_symbols(repo_id, rel_path)` | 不读完整源码，直接看一个大 C++/Rust 文件里的所有类/函数签名骨架 |
| `code_relations` | 复用现有 `IndexHandle::neighbors` + `callers` | 查某文件或某符号的导入、被调用方、继承/实现关系（1–2 跳） |

#### C. 文档探针工具（借鉴 `MinerU-Document-Explorer`，纯 Rust 零 Python）
| 工具名 | 底层实现 | 用途 |
|---|---|---|
| `doc_inspect` | `.md` 原生解析；`.docx`/`.pptx`/`.xlsx`/`.epub` 走纯 Rust 解析；`.pdf` 走 `pdf-inspector` / `lopdf` | 返回文档元信息（页数/工作表数/字数）、**标题大纲 TOC**、是否为扫描件 PDF |
| `doc_read_section` | 按页码范围（PDF）或标题章节/偏移范围读取并输出干净 Markdown | 渐进式深读，防止几百页文档撑爆上下文 |

#### D. 3D 资产与视觉看图工具（满足“看懂 Blender 与画面内容”）
| 工具名 | 底层实现 | 用途 |
|---|---|---|
| `inspect_3d_asset` | `.blend` 用 Rust crate `blend`（或自写轻量 SDNA/块头解析）；`.glb`/`.gltf` 用 `gltf` crate；`.fbx` 用 `fbxcel-dom` | **零外部软件依赖**，直接提取 Blender 版本、Scene/Collection/Object 层级、Mesh 数量、Material 名称、外部贴图路径引用 |
| `render_blend_preview` | **两级策略**：<br>1. **优先/默认极速层**：纯 Rust 直接从 `.blend` 二进制 `TEST` 块提取内嵌 128×128 缩略图并保存为 PNG（0.01s，无需装 Blender）。<br>2. **高清增强层**：若本机检测到 `blender.exe`（或用户已配置路径），执行 `blender -b <file.blend> --python-expr <内置只读脚本>` 用 Workbench/EEVEE 渲染 1~2 张 768×768 预览图到 `~/.contexta/cache/previews/<repo_id>/`（带 25s 超时保护与 `CREATE_NO_WINDOW`）。 | 将不可直接阅读的 3D 场景转为标准 PNG 预览图，供 `describe_visual` 观看 |
| `describe_visual` | 使用 Rust `image` crate 将指定图片（或 `render_blend_preview` 生成的预览图、或扫描件 PDF 首页）缩放到长边 ≤ 1024px 转 base64，调用支持 Vision 的 `LlmClient`（专用子调用，隔离主探索上下文） | 返回对画面的结构化文字描述（主体内容、风格、构图/场景元素、文字信息、技术特征）；若当前无可用视觉模型，明确返回“视觉模型未配置，已保留元数据与预览图路径”而不报错中断 |

> **关键设计点（上下文解耦）**：`describe_visual` 采用**子调用（Sub-call）模式**——视觉模型看图并产出 200~400 字的精准文字观察报告，主 Explore Agent 只接收文字结果，不把几百 KB 的图片 base64 留在多轮对话历史里。这样做有两个巨大好处：
> 1. 主 Explore Agent 即便是纯文本模型（甚至 `MiniCPM5-2B`），只要用户配置了一个云端 VLM（或本地 mmproj），照样能“看懂”Blender 和图片！
> 2. 极大节省多轮探索的 Token 消耗。

### 4.6 动态文档规划、断点续跑与待办审批流

#### 文档产出规则
- **代码仓库（`primary_kind == Code`）**：
  - 保留既有核心 4 篇（`repo.md`、`structure.md`、`tech-stack.md`、`features.md`），保证与现有文档模板、关系索引规则和用户习惯无缝兼容；允许 Agent 视规模额外补充专题文档（如 `architecture.md`、`build-and-deploy.md`），并在 frontmatter 自动填入探测到的 `code_refs`。
- **非代码 / 混合文件夹（`Docs` / `Creative3D` / `Media` / `Mixed`）**：
  - **统一入口**：固定生成 1 篇入口总览 `overview.md`（或保留 `repo.md` 作为统一入口文件名，frontmatter `kind: "overview"`，UI 按 `source_kind` 展示名称——**建议继续用 `repo.md` 或允许首页自动识别 `overview.md` / `repo.md`**，在 M1 中统一兼容）。
  - **其余文档完全动态规划**：Agent 在探索结束后输出 `ExplorePlan`（建议 1~5 篇，避免过度碎片化），例如：
    - **Blender 设计稿目录** → `overview.md`、`scene-and-assets.md`（场景/物体/材质清单 + 画面视觉描述）、`textures-and-refs.md`（贴图与参考图整理）
    - **MD/DOCX/PDF 文档堆** → `overview.md`、`document-index.md`（各文档核心摘要与主题分类）、`<核心主题>.md`
    - **混合文件夹（如游戏项目含 C++ + Blender + 策划 Doc）** → `overview.md`、`code-architecture.md`、`art-assets.md`、`design-docs.md`
  - **安全约束**：所有动态文件名经 `slug` 规范化并限制在 `<source_id>/` 下、后缀必须为 `.md`、单次探索最多产出 8 篇草稿；继续保留现有 `can_overwrite()` 保护逻辑（绝不覆盖用户已经确认过 `status != "draft"` 的文档）。

#### 断点续跑（借鉴 `langchain-ai/openwiki`）
- 在 `~/.contexta/repos/<id>/explore-state.json` 记录探索状态：
  - `phase`: `profiling | indexing | exploring | synthesizing | done | failed`
  - `profile_hash`: 目录画像哈希
  - `observations`: 已采集的关键工具观察摘要（包含已生成的视觉描述，避免重跑时重复调 Blender 渲染和 VLM 看图）
  - `planned_docs` / `written_uris`
- 若任务中断或用户点击“重试”，可复用缓存的预览图与已有观察结果，避免从头白跑。

#### 与 `TodoBell` 和 `IndexService` 联动
- 沿用 `src-tauri/src/jobs/mod.rs` 中的 `JobQueue` 与 `job://progress` 事件，细化阶段进度推送（`profiling` / `indexing` / `exploring (step 3/10)` / `visualizing` / `writing` / `done`）。
- 探索落盘后：
  1. 自动调用 `IndexService::notify_docs_changed(&written_uris)`，新产出的动态文档立即进入 SQLite FTS5 全文检索和关系图。
  2. 生成一条 `repo_init_review` 待办进 `TodoBell`，展示探测到的文件夹类型、生成的文档列表和预览摘要，由人类最终确认或要求重新探索。

---

## 5. Rust 依赖选型与构建开关

保持 `contexta-core` 轻量且支持 Windows 零外部运行时打包，新依赖尽量纯 Rust，并放在独立的 Cargo feature `explore` 下（`default = ["code-index", "explore"]`）：

| 能力 | 推荐 Crate | 说明与备选 |
|---|---|---|
| 文本匹配 / 正则搜索 | `regex`（+ 已有 `ignore`、`walkdir`） | 纯 Rust，用于 `grep_text` 工具 |
| Office 文档（DOCX/PPTX/XLSX） | 优先评估 `anydoc`（或成熟纯 Rust 组合：`zip` + `quick-xml` / `docx-rs` / `calamine`） | 若 `anydoc` 在 crates.io 版本或 Edition 2024 下有兼容问题，直接用 `zip` + `quick-xml` 提取 DOCX/PPTX 正文与标题结构（仅 ~150 行纯 Rust，极其稳定） |
| PDF 文本与目录提取 | 优先评估 `pdf-inspector` / `pdf-extract` / `lopdf` | V1 优先纯 Rust 文本与大纲提取；检测到扫描件（纯图无文字）时记录标记，交由视觉路径或 V2 OCR 增强 |
| 3D `.blend` 解析 | 自写轻量 `.blend` 头 + `TEST` 缩略图 + DNA/ID 块读取器，或引入 `blend` crate | `.blend` 文件头和 `TEST` 缩略图格式非常简单且跨版本稳定（需支持 gzip/zstd 压缩检测，依赖 `flate2` / `zstd`）；SDNA 块可提取全部 `OB`/`ME`/`MA`/`CA`/`IM`/`GR` 名称 |
| 3D `glTF`/`GLB` 解析 | `gltf`（开启 `names`, `extras`） | Khronos 生态标准纯 Rust crate |
| 图像处理与缩放 | `image` + `base64` | 本地缩放预览图（长边 ≤ 1024px）与 PNG 编码，送入 Vision API |
| 异步 Trait | `async-trait`（或原生 Rust 2024 `async fn` in trait + `Pin<Box<dyn Future>>`） | Rust Edition 2024 可减少额外宏依赖 |

> **实施纪律（避免依赖踩坑）**：在 M0/M2 引入任何新 crate 前，先运行 `cargo check --workspace` 与 `cargo check -p contexta-core --no-default-features` 验证 Windows + Rust Edition 2024 编译与 `contexta-mcp.exe` 体积影响。

---

## 6. 分阶段执行计划与里程碑（M0–M6）

每个里程碑均可独立开发、自测与合入，遵循“先跑通最小闭环，再补齐异构感官，最后打磨体验”的顺序。

### M0：模型层与基础设施准备（预计 1–2 天）
- **目标**：打通 `LlmClient` 的 Tool Calling（原生 + Prompt-JSON）与 Vision 多模态基础能力，并把 `IndexService` 注入 `JobQueue`。
- **关键改动文件**：
  - `crates/contexta-core/src/config.rs`：在 `LlmConfig` 增加 `vision_mode`、`vision_base_url`、`vision_api_key`、`vision_model`、`mmproj_path`、`blender_path`（全部 `#[serde(default)]`）。
  - `crates/contexta-core/src/llm.rs`：新增 `ToolDef`、`ToolCall`、`MessageContent`、`chat_with_tools()`、`describe_image()` 及 `PromptJson` 容错解析器。
  - `src-tauri/src/llm/local.rs`：若用户配置了 `mmproj_path`，启动 `llama-server` 时自动附加 `--mmproj`。
  - `src-tauri/src/jobs/mod.rs` & `src-tauri/src/lib.rs`：将 `IndexService` 传入 `JobQueue::spawn`，供 Explore 任务直接查询现有 CodeGraph。
- **验收标准**：
  - 单元测试覆盖 `Native` 与 `PromptJson` 两种 Tool Call 响应解析（含非法 JSON 容错）。
  - 云端端点和本地 `llama-server` 均可通过单元测试/冒烟测试完成 1 次工具调用往返。

### M1：文件夹泛化注册与确定性画像（Folder Profiler）（预计 1–2 天）
- **目标**：允许用户接入任意非 Git 文件夹，并秒级识别文件夹类型画像。
- **关键改动文件**：
  - `crates/contexta-core/src/registry.rs`：`RepoEntry` 新增 `source_kind`、`is_git`；新增 `add_folder`（或扩展 `add_repo`）支持非 Git 目录按当前路径直接接入且默认 `storage = "local"`。
  - `crates/contexta-core/src/explore/mod.rs` & `profile.rs`：实现 `profile_folder(path) -> FolderProfile`，准确区分 `code` / `docs` / `creative_3d` / `media` / `mixed`。
  - `src-tauri/src/commands/registry.rs` & `src/lib/types.ts`：`RepoView` 透出 `sourceKind` 与 `isGit`。
- **验收标准**：
  - 针对 4 类测试目录（纯 C++ 仓、MD/DOCX/PDF 目录、含 `.blend` + 贴图目录、混合目录），`profile_folder` 均在 1 秒内输出准确 `primary_kind` 与 `tags`。
  - 注册非 Git 目录不会误扫父级 `.git`，也不会在原目录创建 `.contexta/`。

### M2：内嵌 ExploreRunner 核心引擎 + 通用/CodeGraph 工具集（预计 2–3 天）
- **目标**：完成 `ExploreBackend` trait、纯 Rust `EmbeddedExploreBackend` 多轮只读循环，并用现有 `IndexHandle` 打通 C++ 等代码仓库的自主探索。
- **关键改动文件**：
  - `crates/contexta-core/src/index/graph.rs` & `query.rs`：新增 `repo_code_overview()` 与 `file_symbols()` 两个 CodeGraph 只读查询。
  - `crates/contexta-core/src/explore/runner.rs`：实现 `ExploreBackend`、`EmbeddedExploreBackend`、沙箱路径校验、步数与 Token 预算控制、2B 小模型 Guided Explore 模式与防死循环降级。
  - `crates/contexta-core/src/explore/tools/fs.rs`：`list_dir`、`glob_files`、`grep_text`、`read_file`。
  - `crates/contexta-core/src/explore/tools/codegraph.rs`：`code_overview`、`code_find_symbol`、`code_file_outline`、`code_relations`。
  - `src-tauri/src/jobs/explore.rs`（取代或升级 `repo_init.rs`）：接入 `JobQueue`，实时推送 `job://progress` 探索步数。
- **验收标准**：
  - 接入一个 C++ 或 Rust 仓库，Explore Agent 能通过 `code_overview` → `code_file_outline` → `code_relations` → `read_file` 多轮探索并生成包含准确 `code_refs` 的文档草稿。
  - 切换为本地 `MiniCPM5-2B` 时也能在限定步数内稳定结束并产出草稿（不死循环、不崩溃）。

### M3：文档探针工具（Markdown / DOCX / PDF / PPTX / XLSX）（预计 2 天）
- **目标**：让 Explore Agent 能渐进式阅读杂乱文档文件夹，并动态规划输出知识文档。
- **关键改动文件**：
  - `crates/contexta-core/src/explore/tools/docs.rs`：实现 `doc_inspect`（TOC/页数/元信息）与 `doc_read_section`（按页/章节读取并转 Markdown）。
  - `crates/contexta-core/src/explore/plan.rs`：实现动态文档规划与落盘协议（`ExplorePlan` 校验、slug 归一化、最多 8 篇草稿保护、`can_overwrite` 保护）以及 `explore-state.json` 断点保存。
- **验收标准**：
  - 接入包含多个 `.md`、`.docx`、`.pdf` 的测试文件夹，Agent 能先看目录/大纲再按需深读章节，动态产出如 `overview.md` + 主题归纳文档，并全部写入 SQLite FTS5 可被 `search` 检出。

### M4：Blender / 3D 资产解析与视觉看图管线（预计 2–3 天）
- **目标**：让 Explore Agent 既能读懂 `.blend` / `.glb` / `.fbx` 的内部结构，也能**看懂画面内容**。
- **关键改动文件**：
  - `crates/contexta-core/src/explore/tools/creative3d.rs`：
    - `.blend` 二进制解析（支持未压缩 / gzip / zstd）：读取版本、提取内嵌 `TEST` 缩略图 PNG、解析核心数据块名称（Scene / Collection / Object / Mesh / Material / Image 外部路径）。
    - `.glb`/`.gltf` 元数据与节点层级读取。
  - `crates/contexta-core/src/explore/tools/vision.rs`：
    - 本机 `blender.exe` 自动探测 + 内置只读 Python 渲染脚本（`CREATE_NO_WINDOW`、25s 超时保护、无头渲染 Workbench/EEVEE 768×768 预览图到 `~/.contexta/cache/previews/<id>/`）。
    - `describe_visual` 工具：`image` crate 缩放编码 → 调用 Vision `LlmClient` 子调用产出画面文字描述，结果写入缓存避免重复看图。
- **验收标准**：
  - **无 Blender 环境**：仍能提取 `.blend` 内嵌 `TEST` 缩略图 + 物体/材质清单，并送入 VLM 产出基础画面描述。
  - **有 Blender 环境**：能自动无头渲染清晰多角度预览图，VLM 能准确描述场景主体、构图与风格，Agent 据此生成可读的资产说明文档。
  - 普通图片文件夹（`.png`/`.jpg`/`.webp`）可直接抽样看图并归纳素材内容。

### M5：前端交互适配与设置页补充（预计 1–2 天）
- **目标**：让用户能顺畅接入任意文件夹、查看实时探索进度与动态产出的文档，并能配置视觉模型/Blender 路径。
- **关键改动文件**：
  - `src/pages/SettingsPage.tsx`：在模型设置区块补充“视觉模型（可选单独配置 / 本地 mmproj）”与“Blender 可执行文件路径（留空自动检测）”。
  - `src/components/home/` & `src/pages/ScopeDetailPage.tsx`：
    - 接入入口文案从“添加仓库”微调为“接入文件夹 / 仓库”，展示文件夹类型徽标（代码 / 文档 / 3D / 混合）。
    - 首页与详情页自动兼容入口文档（`overview.md` 或 `repo.md`）以及 Agent 动态生成的任意文档列表。
    - 展示 `job://progress` 的探索阶段与当前步数（如“正在探索第 4/12 步：分析 scene.blend 画面…”）。
- **验收标准**：
  - `npx tsc --noEmit` 与 `npm run build` 通过；端到端在 UI 中完成“新建项目 → 接入 Blender/文档/C++ 文件夹 → 观察探索进度 → 在 `TodoBell` 中确认草稿 → 打开动态文档阅读”。

### M6：端到端验收、清理与文档同步（预计 1 天）
- 跑通 4 类真实目录（C++ 仓、混合文档目录、Blender 工程、混合目录）× 2 种模型（本地 `MiniCPM5-2B`、云端带视觉模型）的完整回归矩阵。
- 同步更新 `AGENTS.md` 与 `docs/DESIGN.md` 中关于“资料源/文件夹泛化”与“Explore Agent”的章节。

---

## 7. 测试策略与降级容错矩阵

### 7.1 自动化测试（`crates/contexta-core/tests/explore_agent.rs`）
- **Profiler 测试**：构造临时混合目录（`.cpp` + `.md` + 模拟 `.blend` 头 + `.png`），验证分类与标签。
- **Mock LLM 引擎测试**：使用本地 mock HTTP server 分别模拟 `Native ToolCall`、`PromptJson ToolCall`、返回非法工具名、连续失败触发降级，验证循环终止性与文档落盘安全性（禁止路径穿越 `../`、禁止覆盖已确认文档）。
- **CodeGraph 联动测试**：对临时 C++ 工程建 `IndexHandle`，验证 `code_overview` / `code_file_outline` / `code_relations` 返回准确结果。
- **`.blend` 解析测试**：使用最小合法 `.blend` 测试样本（含 `TEST` 块），验证无 Blender 环境下缩略图与元数据提取。

### 7.2 降级容错矩阵（确保“第一版先跑通，永不卡死”）

| 故障/缺失场景 | 降级策略 | 用户体验 |
|---|---|---|
| 本地 `MiniCPM5-2B` 不支持原生 `tools` 或输出格式错乱 | 自动切换 `PromptJson` + Guided Explore；连续 2 轮解析失败即结束探索，基于已采集的确定性画像/CodeGraph/TOC 做单轮总结 | 一定能生成可用草稿，不死循环 |
| 当前模型不支持 Vision，且未配置单独视觉模型 | `describe_visual` 返回友好提示，跳过视觉描述，保留文件元数据、`.blend` 物体/材质清单与预览图本地路径 | 仍生成结构化资产清单文档，并提示在设置中配置视觉模型以启用看图 |
| 本机未安装 Blender 或无头渲染超时（>25s） | 自动回退读取 `.blend` 内嵌 `TEST` 缩略图；若无缩略图则仅使用 SDNA 元数据 | 永不阻塞任务队列，无后台僵尸进程 |
| PDF 为纯扫描图片，无文本层 | `doc_inspect` 标记 `is_scanned = true`，可按需标记提示或抽样转图（V2 可接 OCR/MinerU sidecar） | 明确告知扫描件状态，不输出乱码 |
| 文件夹超大（>20,000 文件或 >10GB 资产） | Profiler 截断并记录采样说明，Explore Agent 仅做代表性采样与目录级总结，不读取大二进制文件正文 | 内存与耗时可控 |

---

## 8. V2 演进路线：Sidecar 接入外部 Agent（Goose / Codex）

当 V1 内嵌引擎跑通并验证产品价值后，利用 M2 已定义的 `ExploreBackend` trait，可在不改动上层队列、前端和 `Store` 的前提下扩展以下 Sidecar 后端：

1. **`GooseAcpBackend`（面向复杂非代码/多模态工作流）**：
   - 将 `aaif-goose/goose` 作为可选下载的 Sidecar（复用现有 `DownloadManager` 机制），通过 **ACP（Agent Client Protocol / JSON-RPC over stdio）** 驱动，挂载 Contexta 的只读工具与 MCP 知识写入工具。
2. **`CodexAppServerBackend`（面向超大型 C++/多模块代码仓深度分析）**：
   - 检测用户本机已安装的 `codex`（或下载 sidecar），通过 `codex app-server` JSON-RPC 协议执行只读代码研究，配合 Contexta 内置 MCP（`http://127.0.0.1:47315/mcp`）直接查询 CodeGraph 与写入知识草稿。
3. **重型解析增强（可选扩展）**：
   - 对复杂学术 PDF / 扫描件 / 大批量表格，按需挂载 `MinerU` 或 `Docling` 作为外部解析器补充 `doc_inspect` / `doc_read_section`。
