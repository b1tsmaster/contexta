# Contexta

**Contexta** 是一个**面向 AI Agent 的跨项目桌面知识库**（当前面向 Windows + NVIDIA 显卡，单机本地优先）。

与 Notion、Obsidian 等面向人类写作和复习的工具不同，它的核心思路是**文件即真相、AI 主读写、人类做决策和看全局**：

- **大模型（Claude Code / Codex / Cursor / Antigravity 等）**通过 MCP 协议读取上下文、沉淀项目知识，但不能直接写入基石层通用知识，需提交提议由用户确认。
- **本地小模型（`llama.cpp` + `MiniCPM5-2B`）**作为后台“潜意识”运行时，负责新仓库初始化草稿生成，并为后续的后台审查、整理、主动观点预留框架。
- **人类**不以管理复杂导航为主，而是通过极简的 3 个页面（首页、所见即所得文档页、设置页）以及右上角**小铃铛待办浮层**把握全局并做关键决策。

知识采用三层 Markdown 结构，全部通过统一的 `ctxa://` URI 定位：

- **基石层（`foundation`）**：全局共享的个人偏好（`preferences/`，AI 必读可写）与通用知识（`knowledge/`，只能通过“提议 → 用户确认”移入）。
- **项目层（`project`）**：多个仓库组成的整体，存放规划、路线图、跨仓库架构（存放在 `~/.contexta/projects/`）。
- **仓库层（`repo`）**：单个 Git 仓库的知识（`repo.md`、`tech-stack.md`、`features.md`、`structure.md`、`glossary.md` 等），支持存放在本机 `~/.contexta/repos/` 或仓库内 `.contexta/` 并一键互移。

完整设计见 [docs/DESIGN.md](docs/DESIGN.md)。

## 技术栈

- **桌面壳**：Tauri 2 + Rust（共享核心库 `contexta-core` + 独立 stdio MCP 服务 `contexta-mcp` + 内置 HTTP MCP 服务）
- **前端**：React 19 + TypeScript + Vite + Tailwind CSS 4 + Zustand + React Router
- **本地小模型**：`llama-server`（OpenAI 兼容 HTTP 接口，Windows + NVIDIA CUDA 12.4）+ `MiniCPM5-2B` GGUF

## 项目模块划分

仓库是 Tauri 2 + Cargo Workspace（Rust）+ React 19（TypeScript）结构：

| 模块 / 目录 | 职责 |
|---|---|
| `crates/contexta-core/` | **共享核心库**：路径与配置、原子写入与文件锁、`ctxa://` URI 解析、Frontmatter Markdown 读写、注册表、检索、上下文包组装、静默读取统计、待办与引用改写、知识墙生成、仓库扫描、**关系索引与 CodeGraph（`index/`）**、**通用文件夹 Explore Agent（`explore/`）**、LLM 客户端（含 Tool Calling 与 Vision 多模态）、共享 MCP 工具逻辑。 |
| `crates/contexta-mcp/` | **独立 stdio MCP 服务器**：编译为 `contexta-mcp.exe` 随安装包分发（sidecar），桌面应用不运行时 Agent 也可直接调用；日志只写 `mcp.log`，不污染 stdout。 |
| `src-tauri/` | **Tauri 桌面后端**：<br>• `commands/`：面向前端的 IPC 命令（应用、注册表、文档、知识墙、待办、LLM、MCP、索引、探索会话回放）。<br>• `llm/`：`llama-server.exe` 子进程管理（Windows Job Object 防残留、可选 `--mmproj` 多模态支持）+ 云端 OpenAI 兼容模型切换 + ModelScope / llama.cpp CUDA 12.4 一键下载解压。<br>• `mcp_http.rs`：随 App 自动启动的内置 HTTP MCP 服务（`http://127.0.0.1:47315/mcp`）。<br>• `jobs/`：后台任务队列、`explore.rs` 通用文件夹 Explore 任务流与 `ExploreSessionStore` 会话缓存（兼容保留 `repo_init.rs`）。<br>• `watcher.rs`：防抖文件监听，联动界面刷新、关系索引增量更新与 `needs_init` 检测。<br>• `updater.rs`：基于 semver 分级的后台自动更新模块。 |
| `src/` | **React 前端界面**：<br>• `pages/`：`HomePage`（首页）、`DocPage`（所见即所得文档页）、`ScopeDetailPage`（板块/文件夹详情页）、`ExploringPage`（实时探索进度页）、`SettingsPage`（设置页）。<br>• `components/`：`TitleBar`（自定义无边框标题栏）、`ProjectSwitcher`（左上角项目切换器）、`TodoBell`（右上角小铃铛待办浮层）、`TrayMenu`、`UpdateModal`、`ui/` 基础控件。<br>• `lib/` 与 `store/`：类型定义、Tauri API、主题/字体/语言、`markdownCodec`、事件订阅与 Zustand 状态管理。 |
| `scripts/` & `.github/workflows/` | **构建与发布**：[scripts/build-mcp.ps1](scripts/build-mcp.ps1)（构建并拷贝 MCP sidecar）与 [.github/workflows/release.yml](.github/workflows/release.yml)（打 `v*` tag 自动构建发布 Windows 安装包）。 |

## 已经实现的功能

1. **三层知识库与注册表（`contexta-core`）**
   - 原子写入、排他文件锁、`ctxa://` 唯一路径解析与非法路径拦截。
   - YAML Frontmatter 容错解析、未知字段保留、文档模板初始化（`crates/contexta-core/src/templates/`）。
   - 项目增删改（删除进 `trash/`）、仓库接入（自动定位 Git 根目录、`repo_id` 冲突/移动处理、幂等注册、slug 去重）、仓库与项目多对多关联及 `project.md` 仓库列表自动同步。
   - 仓库存储位置一键在 `local`（`~/.contexta/repos/`）与 `in_repo`（`.contexta/`）之间迁移。
   - `write_doc` 乐观并发冲突检测（`base_updated`）、禁止直接写 `foundation/knowledge/`、软废弃 `deprecate_doc`。
   - 中英文检索（含中文 2-gram）与 `stats/usage.json` 静默读取计数。

2. **双形态 MCP 服务（共享 `crates/contexta-core/src/mcp_tools.rs`）**
   - **独立 stdio**：`crates/contexta-mcp/src/main.rs`（原生 JSON-RPC 2.0）。
   - **内置 HTTP**：`src-tauri/src/mcp_http.rs`（App 启动自动监听 `127.0.0.1:47315/mcp`，含 `/health`）。
   - 全部 9 个工具已实现：`get_context`、`list_docs`、`read_doc`、`search`、`write_doc`、`deprecate_doc`、`propose_foundation`、`register_repo`、`list_projects`。
   - 设置页提供运行状态查看及 Claude Code / Codex / JSON 配置与 Agent 规则一键复制。

3. **待办收件箱与知识墙**
   - `foundation_proposal`（通用知识提议）：支持**确认移入基石层**（直接删除原文件，并自动扫描全库改写正文与 `related` 中的旧 URI 引用）、**保留在项目**（标记不再重复提议）、**忽略**（恢复原状允许以后再提议）。
   - `repo_init_review`（初始化草稿确认 / 重新生成）与 `job_failed`（重试 / 忽略）；所有待办卡片均支持「忽略」。
   - 主页有待办时默认展示待办，可随时点击「直接看知识墙」切换，不被强制阻塞。
   - 错缝砖墙按层级配色、按读取计数与引用数分三档宽度，支持 `draft` 虚线、`isNew` 圆点、术语跳转及文档抽屉（Markdown 渲染、`ctxa://` 内链跳转、原文编辑与保存）。

4. **本地小模型运行时与一键安装**
   - `src-tauri/src/llm/runtime.rs`：`CREATE_NO_WINDOW` 静默启动 `llama-server.exe`（默认 `-ngl 99`、`ctx_size 8192`），绑定 Windows Job Object 防止残留进程，支持健康检查、崩溃自动重启（最多 3 次）、`runtime.json` 暴露与测试对话。
   - `src-tauri/src/llm/download.rs`：启动自动检测安装目录下是否缺少 `llama.cpp (CUDA 12.4)` 与 `MiniCPM5-2B-Q4_K_M.gguf`（ModelScope 直链），缺失时顶部弹出横幅支持**一键下载解压并自动启动**（带实时进度与取消），若工作区已有模型也支持一键导入；下载路径均落在**程序安装目录**，设置页自定义路径默认留空。
   - `src-tauri/src/jobs/repo_init.rs`：确定性扫描 Git 信息、目录树、语言分布和依赖清单，并调用小模型补全仓库文档草稿；模型不可用时自动降级写入确定性部分。

5. **分级自动更新与发布流水线**
   - `src-tauri/src/updater.rs` + `src/components/UpdateModal.tsx`：启动后后台静默检查并下载新版本：
     - **Patch（第 3 位，如 `1.1.0 → 1.1.1`）**：静默暂存，退出时自动安装，下次打开即新版。
     - **Minor（第 2 位，如 `1.1.0 → 1.2.0`）**：弹窗询问「立即重启 / 稍后重启」。
     - **Major（第 1 位，如 `1.1.0 → 2.0.0`）**：弹窗强制提示「立即重启 / 关闭应用」。
   - `.github/workflows/release.yml`：GitHub Actions 自动构建 `contexta-mcp` + Windows 安装包并发布 Release（配置签名 Secrets 后自动开启 `latest.json` 签名）。

## Explore Agent 模块设计

为支持将任意异构本地文件夹（代码仓库、Markdown / PDF / DOCX 文档堆、Blender / 3D 设计稿、图片素材库或混合目录）接入项目并沉淀为 `ctxa://` 知识文档，Contexta 在 `crates/contexta-core/src/explore/` 中实现了**纯 Rust 内嵌、零外部 Python/Node 依赖**的通用文件夹 Explore Agent（完整方案见 [docs/EXPLORE_AGENT_PLAN.md](docs/EXPLORE_AGENT_PLAN.md)）。

### 总体流程

```mermaid
flowchart LR
  P0["Phase 0: 画像扫描\n(profile.rs)"] --> P05["Phase 0.5: 代码索引\n(按需触发 CodeGraph)"]
  P05 --> P1["Phase 1: 引导/自主探索\n(EmbeddedExploreBackend)"]
  P1 --> P2["Phase 2: 动态文档规划\n(plan.rs + JSON 综合)"]
  P2 --> P3["Phase 3: 安全落盘与审核\n(Store + Index + TodoBell)"]
```

1. **文件夹模型泛化（`registry.rs`）**：`RepoEntry` 新增向后兼容字段 `source_kind` 与 `is_git`。通过 `Registry::add_folder()` 注册非 Git 目录时，不会上溯误抓父级 `.git`，且默认强制使用 `local` 存储（写入 `~/.contexta/repos/<id>/contexta/`，避免污染用户原文件夹），初始仅创建最小 `overview.md`。
2. **确定性画像与工具路由（`explore/profile.rs`）**：扫描最多 20,000 个文件（自动跳过 `.git`、`node_modules`、`target`、`build`、`.contexta` 等），识别主类型（`code` / `docs` / `creative_3d` / `media` / `mixed` / `unknown`）、多标签、高价值入口文件及 `profile_hash`，按画像动态挂载只读工具组合。
3. **可插拔引擎抽象（`explore/runner.rs`）**：定义 `ExploreBackend` trait（为 V2 通过 sidecar 接入 Goose ACP / Codex app-server 预留边界）。V1 实现 `EmbeddedExploreBackend`：
   - **双模型兼容（`core::llm`）**：默认优先尝试 `Native` Tool Calling（实测云端 OpenAI 兼容接口与本地 `llama-server --jinja` + `MiniCPM5-2B` 均稳定支持）；若端点返回不支持 `tools` 错误，自动降级为 `PromptJson` 容错解析。
   - **能力自适应策略**：云端模型走自主多轮探索（默认 `max_steps = 16`、单工具输出上限 `6000` 字符）；本地 2B 小模型启用 **Guided Explore**（Rust 先确定性预采集关键线索，限制 `max_steps = 6`、输出上限 `1800` 字符）。
   - **稳定性保护**：上下文达 `effective_ctx_size()` 的 70% 时滚动压缩旧工具输出；重复 `(tool, args)` 调用自动去重；连续 2 轮失败或模型未输出合法计划 JSON 时自动回退确定性兜底计划，确保不死循环、必有可用草稿。
4. **四大只读工具箱（`explore/tools/`）**：全部工具通过 `canonicalize` 强制校验位于目标目录沙箱内，严禁写入原文件夹或执行任意命令：
   - **文件系统（`fs.rs`）**：`list_dir`、`glob_files`、`grep_text`、`read_file`（行号切片、跳过二进制、行数与单行长度裁剪）。
   - **持久化 CodeGraph（`codegraph.rs`）**：直接复用现有 SQLite + tree-sitter 关系索引 `IndexHandle`（无需外部图数据库），提供 `code_overview`（目录/语言/入口/入度核心符号）、`code_find_symbol`、`code_file_outline` 与 `code_relations`。
   - **文档探针（`docs.rs`）**：纯 Rust 解析 `.md`/`.txt`、`.docx`、`.pptx`、`.xlsx`、`.epub` 与 `.pdf`（`lopdf`，自动检测疑似扫描件 `is_scanned`），提供 `doc_inspect`（大纲/元信息）与 `doc_read_section`（按页/偏移渐进式阅读）。
   - **3D 资产与视觉理解（`creative3d.rs`、`vision.rs`）**：
     - `inspect_3d_asset`：零外部依赖解析 `.blend`（支持未压缩 / gzip / Blender 3.0+ 多帧 seekable zstd，兼容经典 12 字节及 Blender 5.0+ 17 字节头与 `struct ID` 偏移扫描，提取 `Scene`/`Collection`/`Object`/`Mesh`/`Material`/`Camera`/`Light`/`Image` 与 `TEST` 缩略图）、`.glb`/`.gltf`、`.obj`/`.fbx`/`.stl`。
     - `render_blend_preview`：两级预览策略——优先自动探测或按配置调用本机 `blender.exe -b` 无头渲染 `768×768` Workbench PNG（`CREATE_NO_WINDOW`、25s 超时保护并缓存至 `~/.contexta/cache/previews/<id>/`）；无 Blender 或失败/超时时回退提取 `.blend` 内嵌 `TEST` 缩略图。
     - `describe_visual`：采用**子调用隔离模式**，使用 `image` crate 缩放至长边 ≤1024px 转 PNG base64 送入独立或主视觉模型（支持本地 `--mmproj`），仅将文字描述返回主对话并缓存结果；未配置视觉模型时优雅降级返回元数据。
5. **动态文档规划、断点与安全落盘（`explore/plan.rs`）**：
   - 代码仓沿用标准骨架（`repo.md`、`structure.md`、`tech-stack.md`、`features.md` + `code_refs`）；非代码/混合文件夹固定产出入口 `overview.md`，其余文档按内容动态规划。
   - 所有动态文件名经 `slugify` 规范化、强制单层 `.md`、单次上限 8 篇，并通过 `can_overwrite()` 绝不覆盖用户已确认（`status != "draft"`）的文档。
   - 探索观察与视觉描述缓存至 `cache/explore-state.json`，中断重试时跳过重复渲染与 VLM 调用。
6. **实时过程可视化（`ExploreEvent` + `/exploring`）**：
   - `llm.rs` 的 `split_think_tags()` 会同时提取 `<think>...</think>` 与 `reasoning_content` 推理内容。
   - `ExploreBackend::explore_with_events()` 实时发出结构化 `ExploreEvent`（`stage` / `thought` / `tool_call` / `tool_result` / `plan` / `done` / `error`），由 `src-tauri/src/jobs/explore.rs` 中的 `ExploreSessionStore` 缓存（每源保留最近 200 条）并通过 Tauri `explore://event` 推送到前端。
   - 前端通过 `/exploring` 页面（[ExploringPage.tsx](src/pages/ExploringPage.tsx)）与 `get_explore_sessions` IPC 支持实时观看与中途/完成后回放。

> **构建开关与依赖**：重型解析依赖集中在 `contexta-core` 的 `explore` feature（默认开启：`default = ["code-index", "explore"]`），关闭后仍可保持 `contexta-core` 极简编译。

## 界面与页面逻辑

当前版本遵循**极简、零向导、无常驻侧边栏**的设计原则，主窗口仅保留 **3 个页面**，并统一采用自定义无边框标题栏（`decorations: false`）与 Heroicons 图标（`@heroicons/react`）：

| 路由 | 页面 | 交互与职责 |
|---|---|---|
| `/` | **首页**（[HomePage.tsx](src/pages/HomePage.tsx)） | • **顶部标题栏**（[TitleBar.tsx](src/components/TitleBar.tsx)）：去掉系统默认标题栏，空白处支持拖拽与双击最大化，右侧集成最小化 / 最大化 / 关闭控制按钮。<br>• **左上角项目切换器**（[ProjectSwitcher.tsx](src/components/ProjectSwitcher.tsx)）：**基石层**作为独立项与普通项目并列；尚未创建任何项目时默认直接显示基石层（无引导向导）；菜单底部支持内联 `+ 新建项目`。<br>• **右上角小铃铛**（[TodoBell.tsx](src/components/TodoBell.tsx)）：位于设置按钮左侧，有待办时显示数字角标；点击展开右对齐浮层处理待办（确认移入 / 保留 / 重新生成 / 重试 / 单条或全部忽略，以及跳转查看文档）。<br>• **主体内容区**：当前保持留空（待后续确定仓库与文档的展示方式）。 |
| `/doc?uri=...` | **文档详情页**（[DocPage.tsx](src/pages/DocPage.tsx)） | • **无「编辑」按钮**：打开即像 Word 文档一样所见即所得直接修改 Markdown（基于 [markdownCodec.ts](src/lib/markdownCodec.ts)，编辑正文时完整保留原 YAML frontmatter）。<br>• **关闭时自动落盘**：左上角轻量状态点提示修改状态，点击右上角圆形关闭按钮或按 `Esc` 自动保存并返回首页。<br>• **文档互联**：正文内 `ctxa://` 链接和底部 `related` 关联文档标签均支持点击直接跳转（跳转前自动保存当前修改）。 |
| `/scope?kind=...` | **板块 / 文件夹详情页**（[ScopeDetailPage.tsx](src/pages/ScopeDetailPage.tsx)） | • 展示某个项目、仓库或异构文件夹下的全部文档与类型徽标；探索进行中时展示实时入口胶囊跳转 `/exploring`。 |
| `/exploring?repoId=...` | **实时探索进度页**（[ExploringPage.tsx](src/pages/ExploringPage.tsx)） | • 接入新文件夹后自动进入，也可点击首页/详情页探索中标签进入。<br>• 展示 5 阶段流水线进度条、步数与实时计时、多任务切换栏，以及按 **AI 思考 / 执行动作 / 观察结果 / 文档规划 / 错误提示** 分层的时间线。<br>• 长工具结果支持折叠展开，上滚阅读历史时自动暂停滚屏；完成后直接列出可点击的 `ctxa://` 草稿文档。 |
| `/settings` | **设置页**（[SettingsPage.tsx](src/pages/SettingsPage.tsx)） | • 左上角胶囊状 **「← 返回」** 按钮返回首页（避免与窗口右上角关闭按钮混淆），按 `Esc` 同样返回；单页分组卡片布局。<br>• **外观与语言**：浅色 / 深色 / 暖纸色 / 自定义窗口颜色、字体族与字号、界面语言（简体中文 / English），即时生效并持久化。<br>• **服务、端口与模型**：内置 HTTP MCP 服务端口自定义与启停开关、本地 `MiniCPM5-2B` 与云端 OpenAI 兼容模型切换、视觉模型（独立 VLM / 自动 / 禁用）、本地 `mmproj` 与 `blender.exe` 路径配置。<br>• **MCP 接入与存储**：动态显示当前端口的 HTTP 端点及配置/规则一键复制、数据目录打开、新仓库默认存储位置、关系索引状态与重建。 |

> **独立小窗**：系统托盘快捷菜单（[TrayMenu.tsx](src/components/TrayMenu.tsx)）为独立 Tauri 窗口，提供 MCP HTTP 服务开关、本地模型开关、显示主窗口与退出。

## 尚未实现 / 收尾项

- **预留能力（仅定义未实现）**：`JobKind` 中的 `ReviewDoc`、`WallRefresh`、`Thought`，以及知识墙的图谱渲染器（`WallView` 已预留可插拔接口）。
- **启用自动更新签名**：需在本地生成密钥并将 `TAURI_SIGNING_PRIVATE_KEY`、`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`、`TAURI_UPDATER_PUBKEY` 填入 GitHub 仓库 Secrets。
- **小清理项**：`src-tauri/src/llm/download.rs` 的 `is_running` 有一条未使用 warning。
- **文档同步**：[docs/DESIGN.md](docs/DESIGN.md) 尚未同步后续新增的「安装目录下载、内置 HTTP MCP、分级自动更新与 GitHub Actions 流水线」这几项改动。

## 开发

```bash
npm install
cargo test -p contexta-core
npm run tauri dev
```

## 构建

```bash
npm run tauri build
```

构建前会自动运行 `scripts/build-mcp.ps1` 编译并打包 `contexta-mcp` sidecar。
