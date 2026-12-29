# Contexta 产品与技术方案（v0.1 / MVP）

> 本文档是 Contexta 的唯一设计依据，供人类与 AI 编码助手共同使用。
> **给编码 AI 的说明**：请严格按本文档的目录结构、数据格式、接口签名实现；若发现文档有矛盾或缺失，不要自行发明接口，先在代码里留 `// TODO(design): ...` 并向人类报告。每个里程碑（第 13 章）可以单独交给一个模型完成。

---

## 0. 目录

1. 产品定位
2. 核心概念与术语
3. 总体架构
4. 数据目录与磁盘布局
5. 知识文档格式（Markdown + Frontmatter）
6. 注册表、仓库接入与存储位置
7. MCP 服务器（给大模型用）
8. 本地小模型运行时（llama.cpp + MiniCPM5-2B）
9. 待办事项（Inbox）
10. 知识墙
11. 桌面端界面（Tauri + React）
12. 代码结构与依赖
13. 里程碑与验收标准
14. 已确认的设计决策与剩余约定

---

## 1. 产品定位

### 1.1 一句话
Contexta 是一个**以 AI 为主要读写者**的跨项目知识库桌面应用：大模型通过 MCP 读写项目知识，本地小模型在后台辅助整理，人类通过"待办 + 知识墙"了解 AI 在项目里用了什么知识、做了什么决定。

### 1.2 与 Notion / Obsidian 的区别

| 维度 | Notion / Obsidian | Contexta |
|---|---|---|
| 主要写入者 | 人 | AI（大模型 + 本地小模型） |
| 知识性质 | 通用知识，人复习用 | 项目绑定的具体知识，可沉淀为通用知识 |
| 主界面 | 页面列表 + 编辑器 | 以项目为单位的**待办 + 知识墙** |
| 人的角色 | 阅读、写作、整理 | 提出意图、确认 AI 的判断、按需深入了解 |

### 1.3 对人类的价值
1. 管理跨项目、跨仓库的上下文，减少重复 prompt，让 AI 更全面地获取项目知识。
2. 了解 AI 做了什么、用了什么技术、为什么用，以及人需要学什么才能跟上。
3. 加深对项目的整体把握，更好地决定发展方向。

### 1.4 MVP 范围
- ✅ 单机、单用户、本地优先
- ✅ 三层知识结构（基石层 / 项目层 / 仓库层），全部为 Markdown 文件
- ✅ 内置 MCP 服务器（stdio），供 Claude Code / Codex / Cursor / Antigravity 等接入
- ✅ 内置 llama.cpp 运行时，接入本地 MiniCPM5-2B GGUF 模型，打通接口；首个小模型任务是"仓库初始化"
- ✅ 主页：待办事项与知识墙（有待办时默认先展示待办，支持单条忽略或直接切换到知识墙）
- ❌ 不做：团队协作与同步、会话/任务日报记录、向量检索 / Embedding、知识图谱视图（预留接口）、小模型除"仓库初始化"以外的任务（预留框架）

优先级标记：**P0** = MVP 必须；**P1** = MVP 之后紧接着做；**P2** = 远期。

---

## 2. 核心概念与术语

| 术语 | 英文标识 | 说明 |
|---|---|---|
| 基石层 | `foundation` | 所有项目共享：通用知识、个人编码风格与偏好。存放在 App 数据目录。 |
| 项目 | `project` | 由多个仓库组成，含项目总体规划、跨仓库架构等宏观文档。存放在 App 数据目录。 |
| 仓库 | `repo` | 一个 git 仓库。是最基本的知识单元载体：定位、技术栈、功能、结构、术语等。 |
| 知识文档 | `doc` | 一个 `.md` 文件，是所有知识的基本存储单位。 |
| 知识根目录 | `knowledge root` | 某一层（某个项目 / 仓库 / 基石）的文档所在目录。 |
| 文档 URI | `ctxa://...` | 文档的全局唯一地址，见 §5.4。 |
| 待办 | `todo` / inbox item | 需要人类确认或处理的事项，显示在主页。 |
| 知识墙 | `wall` | 项目主页的可视化，每块"砖"是一份文档或一个术语。 |
| 潜意识 | `subconscious` | 本地小模型的后台任务框架（MVP 只实现"仓库初始化"）。 |

**关系**：
- 一个项目包含 0..n 个仓库；一个仓库可以属于 0..n 个项目（多对多，项目只是"引用"仓库）。
- 不属于任何项目的仓库，在界面上归入虚拟项目"未分组仓库"。

```
基石层 foundation        ← 全局唯一，所有项目共享
项目层 project (n 个)     ← 引用若干仓库
仓库层 repo (n 个)        ← 可被多个项目引用
```

---

## 3. 总体架构

```mermaid
flowchart LR
  subgraph Agents["外部大模型 Agent"]
    CC["Claude Code"]
    CX["Codex"]
    CU["Cursor / Antigravity ..."]
  end

  subgraph App["Contexta 桌面应用（Tauri）"]
    UI["React 前端\n待办 / 知识墙 / 设置"]
    BE["Rust 后端\nTauri commands"]
    W["文件监听 watcher"]
    J["潜意识任务队列 jobs"]
    L["llama-server 子进程管理"]
  end

  MCP["contexta-mcp.exe\n(stdio MCP 服务器)"]
  CORE["contexta-core\n(Rust 库：存储/注册表/检索/待办)"]
  FS[("Markdown 文件\n~/.contexta + 各仓库 .contexta/")]
  LLAMA["llama-server\nMiniCPM5-2B GGUF"]

  CC & CX & CU -- "stdio JSON-RPC" --> MCP
  MCP --> CORE
  BE --> CORE
  CORE --> FS
  W -- "文件变化" --> BE
  BE --> UI
  J --> L --> LLAMA
  MCP -. "可选：读 runtime.json 调用小模型" .-> LLAMA
```

**关键设计决策**：
1. **文件即真相**：所有知识都是磁盘上的 Markdown 文件；注册表与待办是 JSON 文件。没有数据库。MCP 进程和桌面应用各自读写文件，通过文件监听同步界面。
2. **MCP 采用独立的 stdio 可执行文件** `contexta-mcp.exe`：由 Agent 拉起，桌面应用不运行时也能用。（P2：桌面应用内置 Streamable HTTP MCP 端点。）
3. **共享核心库** `contexta-core`：MCP 和桌面后端共用同一套读写逻辑，保证行为一致。
4. **小模型以子进程运行**：桌面应用启动并管理 `llama-server.exe`，通过 OpenAI 兼容的 HTTP 接口调用。不做 FFI 绑定。

---

## 4. 数据目录与磁盘布局

### 4.1 App 数据目录位置
- 默认：`%USERPROFILE%\.contexta\`（与 Codex 的 `~/.codex` 一致）。
- 可用环境变量 `CONTEXTA_HOME` 覆盖（测试时必须用它指向临时目录）。
- 不放在安装目录：Windows 下 `Program Files` 普通用户不可写。

### 4.2 App 数据目录结构

```
~/.contexta/
├── config.json                 # 应用设置（§4.4）
├── registry.json               # 项目与仓库注册表（§6.1）
├── runtime.json                # 运行时状态，由桌面应用写入（§8.4）
├── foundation/                 # 基石层知识根目录
│   ├── README.md               # 基石层说明（自动生成，告诉 AI 这里放什么）
│   ├── preferences/            # 个人偏好
│   │   └── coding-style.md
│   └── knowledge/              # 通用知识
│       └── *.md
├── projects/
│   └── <project-slug>/         # 项目层知识根目录
│       ├── project.md          # 项目总体说明
│       ├── roadmap.md          # 规划与方向
│       ├── architecture.md     # 跨仓库架构
│       ├── knowledge/*.md      # 项目级其他知识
│       └── .local/             # 非知识数据（不会被当作文档）
│           ├── wall.json       # 知识墙缓存
│           └── state.json      # UI 状态，如 last_viewed_at
├── repos/
│   └── <repo-id>/
│       ├── contexta/           # 仅当 storage = "local" 时：仓库层知识根目录
│       └── cache/              # 扫描结果等缓存
├── stats/
│   └── usage.json              # MCP read_doc 静默累计的文档读取计数（§7.5.3）
├── inbox/
│   └── <todo-id>.json          # 待办事项（§9）
├── models/                     # 默认模型目录（也可在设置里指向电脑上任意已下载的 .gguf 文件）
│   └── MiniCPM5-2B-Q4_K_M.gguf
├── bin/
│   └── llama/                  # llama.cpp 可执行文件（用户指定或自动下载）
└── logs/
    ├── app.log
    ├── mcp.log
    └── llama.log
```

### 4.3 仓库层知识根目录结构
无论在仓库内（`<repo>/.contexta/`）还是在本地（`~/.contexta/repos/<id>/contexta/`），结构完全相同：

```
.contexta/
├── repo.md          # 仓库定位；frontmatter 含 repo_id（§5.3）
├── tech-stack.md    # 已采用的技术及原因
├── features.md      # 已实现 / 进行中 / 计划中的功能
├── structure.md     # 目录结构说明
├── glossary.md      # 术语表
└── knowledge/       # 其他知识：决策、踩坑、实现细节……
    └── *.md
```

### 4.4 `config.json`

```json
{
  "version": 1,
  "llm": {
    "enabled": true,
    "auto_start": true,
    "llama_server_path": "C:\\Users\\jovi\\.contexta\\bin\\llama\\llama-server.exe",
    "model_path": "C:\\Users\\jovi\\.contexta\\models\\MiniCPM5-2B-Q4_K_M.gguf",
    "port": 0,
    "ctx_size": 8192,
    "gpu_layers": 99,
    "threads": 0,
    "extra_args": [],
    "hf_endpoint": "https://huggingface.co"
  },
  "ui": {
    "language": "zh-CN",
    "wall_style": "bricks"
  },
  "repo_defaults": {
    "new_repo_storage": "local"
  }
}
```
- `port: 0` 表示启动时自动选择空闲端口。
- `threads: 0` 表示让 llama.cpp 自动决定。
- `hf_endpoint` 为 P1 一键下载模型预留，可改为 `https://hf-mirror.com` 方便国内下载。
- 文件不存在时使用上述默认值并写入磁盘；读取时缺失的字段一律用默认值补齐（`#[serde(default)]`）。

### 4.5 文件写入规则（所有模块必须遵守）
1. **原子写入**：先写 `<file>.tmp-<random>`，再 `rename` 覆盖目标文件。
2. **加锁**：修改 `registry.json`、`config.json`、`stats/usage.json`、inbox 文件前，对 `~/.contexta/.lock` 加排他文件锁（`fd-lock` crate），超时 5 秒返回错误。MCP 进程和桌面应用可能同时写入，这一步不能省。
3. **编码**：UTF-8，无 BOM，换行符 `\n`。
4. **忽略规则**：列举文档时，跳过任何以 `.` 开头的路径段（例如 `.local/`），只认 `.md` 文件。

---

## 5. 知识文档格式

### 5.1 基本规则
- 每份文档一个 `.md` 文件，文件名用 kebab-case 英文或拼音，例如 `tauri-ipc.md`。
- 文件开头是 YAML frontmatter，接着是 Markdown 正文。
- 正文语言不限，默认中文。

### 5.2 Frontmatter 字段

```yaml
---
title: Tauri IPC 通信方式           # 必填
kind: knowledge                     # 见下方枚举，默认 knowledge
summary: 前端通过 invoke 调用 Rust command，事件用 emit/listen   # ≤ 80 字，用于索引和砖块提示
terms: [Tauri, IPC, invoke]         # 本文涉及的技术名词，知识墙用它生成"术语砖"
tags: []
status: active                      # draft | active | deprecated，默认 active
generality: project                 # project | candidate | foundation，默认按所在层推断
author: claude-code                 # 最后写入者：claude-code | codex | cursor | minicpm | user | ...
created: 2026-12-22T16:00:00+08:00
updated: 2026-12-22T16:30:00+08:00
related: [ctxa://repo/contexta/tech-stack.md]
---
```

`kind` 枚举：

| kind | 用途 | 典型文件 |
|---|---|---|
| `overview` | 仓库 / 项目 / 基石层的总说明 | `repo.md`、`project.md`、`foundation/README.md` |
| `tech-stack` | 技术栈 | `tech-stack.md` |
| `features` | 功能清单 | `features.md` |
| `structure` | 目录结构 | `structure.md` |
| `glossary` | 术语表 | `glossary.md` |
| `roadmap` | 规划 | `roadmap.md` |
| `architecture` | 架构 | `architecture.md` |
| `decision` | 技术决策（为什么选 A 不选 B） | `knowledge/*.md` |
| `pitfall` | 踩坑记录 | `knowledge/*.md` |
| `preference` | 个人偏好 / 编码风格 | `foundation/preferences/*.md` |
| `knowledge` | 其他知识（默认值） | `knowledge/*.md` |

**解析容错**：没有 frontmatter 或 YAML 解析失败时，不报错：`title` 取正文第一个 `# 标题`，没有就用文件名；其余字段取默认值；并在日志里记一条 warn。未知字段原样保留，回写时不能丢。

`generality` 的默认推断：基石层文档为 `foundation`，其余为 `project`。

### 5.3 `repo.md` 的特殊字段

```yaml
---
title: contexta
kind: overview
repo_id: contexta                   # 必填，仓库在注册表中的 ID
remote: https://github.com/xxx/contexta.git
summary: Contexta 桌面应用本体
---
```
- **不要**在 `repo.md` 里写本机绝对路径：`.contexta/` 可能提交进 git，换台机器路径就不对了。本机路径只记在 `registry.json` 里。

### 5.4 文档 URI

| 层 | URI 格式 | 示例 |
|---|---|---|
| 基石层 | `ctxa://foundation/<相对路径>` | `ctxa://foundation/preferences/coding-style.md` |
| 项目层 | `ctxa://project/<project-slug>/<相对路径>` | `ctxa://project/contexta-suite/roadmap.md` |
| 仓库层 | `ctxa://repo/<repo-id>/<相对路径>` | `ctxa://repo/contexta/knowledge/tauri-ipc.md` |

规则：
- 相对路径用 `/` 分隔，必须以 `.md` 结尾，不得包含 `..`、`\`、绝对路径或以 `.` 开头的路径段。
- `project-slug` 和 `repo-id` 的格式：`^[a-z0-9][a-z0-9-]{0,63}$`。
- URI 到磁盘路径的解析函数是唯一入口（`contexta_core::uri::resolve`），其他模块不得自己拼路径。

### 5.5 文档模板
新建仓库 / 项目 / 基石层时，用下面的模板生成初始文件（`author: user`，`status: draft`）。模板正文以注释形式告诉 AI 每份文件该写什么：

**`repo.md`**
```markdown
# <仓库名>

<!-- 这个仓库是做什么的？在整个项目中扮演什么角色？由 AI 维护。 -->

## 定位

## 与其他仓库的关系

## 入口与运行方式
```

**`tech-stack.md`**
```markdown
# 技术栈

<!-- 每项技术：名称、版本、用途、为什么选它。由 AI 维护。 -->

| 技术 | 版本 | 用途 | 选择原因 |
|---|---|---|---|
```

**`features.md`**
```markdown
# 功能

## 已实现

## 进行中

## 计划中
```

**`structure.md`**
```markdown
# 目录结构

<!-- 关键目录与文件的职责说明。由 AI 维护。 -->
```

**`glossary.md`**
```markdown
# 术语表

<!-- 每个术语使用三级标题，下面写解释。知识墙会把每个三级标题当作一块术语砖。 -->

### 示例术语
解释……
```

**`project.md`**
```markdown
# <项目名>

## 项目目标

## 包含的仓库
<!-- 由 Contexta 根据注册表自动维护此列表，也可补充说明 -->

## 当前阶段
```

**`roadmap.md`**、**`architecture.md`**：标题加一行注释即可。

**`foundation/README.md`**
```markdown
# 基石层

这里存放跨项目通用的知识，以及用户的个人偏好。

- `preferences/`：用户的编码风格、沟通偏好等。所有项目的 AI 都必须遵守。
- `knowledge/`：从具体项目中沉淀出的通用知识。只能通过"提议移入基石层 → 用户确认"的流程加入。
```

**`foundation/preferences/coding-style.md`**
```markdown
# 编码风格

<!-- 用户的编码偏好。AI 在任何项目里写代码前都应阅读本文件。 -->
```

---

## 6. 注册表、仓库接入与存储位置

### 6.1 `registry.json`

```json
{
  "version": 1,
  "projects": [
    {
      "slug": "contexta-suite",
      "name": "Contexta 全家桶",
      "repos": ["contexta", "contexta-site"],
      "created": "2026-12-22T16:00:00+08:00"
    }
  ],
  "repos": [
    {
      "id": "contexta",
      "name": "contexta",
      "path": "C:\\Users\\jovi\\Desktop\\contexta",
      "storage": "in_repo",
      "added": "2026-12-22T16:00:00+08:00"
    }
  ]
}
```
- `storage`：`"in_repo"`（知识根目录为 `<path>/.contexta/`）或 `"local"`（知识根目录为 `~/.contexta/repos/<id>/contexta/`）。
- `path` 一律存 git 根目录的绝对路径（规范化：去掉末尾分隔符，Windows 下盘符大写）。

### 6.2 添加仓库流程（UI 与 MCP `register_repo` 共用 `core::registry::add_repo`）

```mermaid
flowchart TD
  A["输入路径"] --> B{"路径存在且是目录?"}
  B -- 否 --> E1["错误 INVALID_PATH"]
  B -- 是 --> C["向上查找 .git，得到 git 根目录\n找不到就用输入路径本身"]
  C --> D{"该路径已注册?"}
  D -- 是 --> R1["返回已有仓库（幂等）"]
  D -- 否 --> F{"根目录/.contexta/repo.md 存在?"}
  F -- 是 --> G["读取 repo_id"]
  G --> H{"注册表里已有同 ID 仓库?"}
  H -- "有，且旧路径已不存在" --> H1["更新旧记录的 path（视为仓库被移动）"]
  H -- "有，且旧路径仍存在" --> E2["错误 REPO_ID_CONFLICT\n提示用户先移除旧注册"]
  H -- 没有 --> I["注册：storage=in_repo"]
  F -- 否 --> J["生成 repo_id：目录名转 slug，重名加 -2、-3"]
  J --> K["注册：storage = config.repo_defaults.new_repo_storage（默认 local）\n按模板创建知识根目录"]
  K --> L["加入潜意识任务：repo_init（§8.6）"]
  I & H1 & L --> M{"指定了项目?"}
  M -- 是 --> N["把 repo_id 加入项目 repos，并更新 project.md 的仓库列表"]
  M -- 否 --> O["完成"]
  N --> O
```

- 仓库名转 slug：转小写，非 `[a-z0-9]` 的字符替换为 `-`，合并连续的 `-`，去掉首尾 `-`；结果为空时用 `repo`。中文目录名转出来为空，同样用 `repo`（重名再加后缀）。

### 6.3 存储位置切换（仅 UI，P0）
- **移入仓库**（local → in_repo）：
  1. 检查 `<path>/.contexta/` 不存在，存在则报错 `TARGET_EXISTS`。
  2. 把 `~/.contexta/repos/<id>/contexta/` 整个移动到 `<path>/.contexta/`（跨盘时先复制再删除）。
  3. 更新注册表 `storage = "in_repo"`。
  4. 界面提示："知识文件已移入仓库，是否提交到 git 由你决定。"
- **移出仓库**（in_repo → local）：反向操作。
- `cache/` 永远留在 `~/.contexta/repos/<id>/`，不跟着移动。

### 6.4 移除仓库
- 仅从注册表和所有项目中移除。
- 若 `storage = local`，弹窗询问是否同时删除 `~/.contexta/repos/<id>/`；`in_repo` 的知识文件永不删除。

### 6.5 项目操作
- 创建项目：输入名称 → 生成 slug（规则同 §6.2，冲突加后缀）→ 按模板创建 `projects/<slug>/`。
- 重命名：只改 `name`，slug 不变。
- 删除：从注册表删除，并把 `projects/<slug>/` 移到 `~/.contexta/trash/<slug>-<时间戳>/`，不直接删除。
- 每次项目的仓库列表变化时，自动重写 `project.md` 中 `## 包含的仓库` 小节，格式为 `- [<repo name>](ctxa://repo/<id>/repo.md) — <repo.md 的 summary>`。该小节以外的内容不动。

### 6.6 从工作目录解析上下文（`core::registry::resolve_cwd`）
输入任意路径 `cwd`，返回：
- 匹配的仓库：在已注册仓库中找 `path` 是 `cwd` 前缀（或与之相等）的记录，有多个时取最长匹配；Windows 下比较时忽略大小写。
- 该仓库所属的全部项目。
- 找不到时返回 `NOT_REGISTERED`，并附上建议注册的 git 根目录。

---

## 7. MCP 服务器（给大模型用）

### 7.1 形态
- 可执行文件：`contexta-mcp.exe`，传输方式为 **stdio**，协议为 MCP（JSON-RPC 2.0）。
- 使用官方 Rust SDK `rmcp`（启用 `server`、`transport-io`、`macros` 特性）。实现前先查阅该 crate 当前版本的文档和示例，以实际 API 为准。
- **stdout 只用于协议消息**。所有日志写到 `~/.contexta/logs/mcp.log`（以及 stderr）。往 stdout 打印任何其他内容都会破坏协议。
- 启动时不需要桌面应用在运行。
- 支持命令行参数 `--home <dir>`，作用同环境变量 `CONTEXTA_HOME`。

### 7.2 接入配置（桌面应用"设置 → MCP 接入"页面提供一键复制）

**Claude Code**
```bash
claude mcp add contexta -- "C:\Program Files\Contexta\contexta-mcp.exe"
```

**Codex**（`~/.codex/config.toml`）
```toml
[mcp_servers.contexta]
command = "C:\\Program Files\\Contexta\\contexta-mcp.exe"
args = []
```

**Cursor / Antigravity / 其他支持 JSON 配置的客户端**
```json
{
  "mcpServers": {
    "contexta": {
      "command": "C:\\Program Files\\Contexta\\contexta-mcp.exe",
      "args": []
    }
  }
}
```
上面的路径由桌面应用根据实际安装位置自动填写。

### 7.3 Agent 行为规则（让用户粘贴到 `AGENTS.md` / `CLAUDE.md` / 全局规则）
设置页同样提供一键复制。这段规则决定了大模型会不会真的去读写知识库，非常重要：

```markdown
## Contexta 知识库规则

你可以使用 `contexta` MCP 工具读写跨项目知识库。

1. **开始任务前**：调用 `get_context`（传入当前工作目录 cwd 和任务简述），阅读返回的基石层偏好、项目说明和仓库说明。需要细节时用 `search` / `read_doc`。
2. **仓库未注册时**：询问用户是否注册，同意后调用 `register_repo`。
3. **工作过程中**，出现以下情况时更新知识（用 `write_doc`）：
   - 引入或替换了技术 → 更新 `tech-stack.md`，写明原因。
   - 完成或新增了功能 → 更新 `features.md`。
   - 目录结构有明显变化 → 更新 `structure.md`。
   - 出现了项目特有的术语 → 更新 `glossary.md`。
   - 做了重要的技术决策 → 新建 `knowledge/<主题>.md`，kind 为 `decision`，写明备选方案和取舍理由。
   - 踩了坑并解决 → 新建 `knowledge/<主题>.md`，kind 为 `pitfall`。
   写入前先 `read_doc` 读取最新内容，在其基础上修改，不要整篇覆盖掉别人写的内容。
4. **判断通用性**：如果某条知识不依赖当前项目、在其他项目中也成立（例如某个库的通用用法或坑），在仓库/项目层写好后调用 `propose_foundation`，说明你的判断和依据。不要直接写入基石层，由用户确认。
5. 必须遵守 `ctxa://foundation/preferences/` 下的用户偏好。
```

### 7.4 通用约定
- 所有工具的返回值都是 MCP `content` 中的**一段文本**：先写给模型看的 Markdown 说明，必要时附带一个 ```json 代码块，放结构化数据。
- 出错时设置 `isError: true`，文本以错误码开头，例如 `NOT_FOUND: ctxa://repo/x/a.md 不存在`。
- 错误码：`INVALID_ARGUMENT`、`INVALID_URI`、`INVALID_PATH`、`NOT_FOUND`、`NOT_REGISTERED`、`CONFLICT`、`REPO_ID_CONFLICT`、`FORBIDDEN`、`LOCK_TIMEOUT`、`INTERNAL`。
- 所有接收 `cwd` 的工具，`cwd` 都可以是仓库内的任意子目录。

### 7.5 工具清单（P0）

#### 7.5.1 `get_context`
开始任务时调用，返回分层上下文包。

```json
{
  "type": "object",
  "properties": {
    "cwd": { "type": "string", "description": "当前工作目录的绝对路径" },
    "task": { "type": "string", "description": "本次任务的简述（可选）" },
    "max_chars": { "type": "integer", "default": 12000, "minimum": 2000, "maximum": 60000 }
  },
  "required": ["cwd"]
}
```

返回的文本按以下顺序拼接，超过 `max_chars` 时从后往前截断（必须保留第 1、2、5 节）：

```markdown
# Contexta 上下文

## 1. 用户偏好（基石层，必须遵守）
<foundation/preferences/*.md 的正文全文，按文件名排序>

## 2. 当前仓库：<repo name>（ctxa://repo/<id>/repo.md）
<repo.md 正文全文>

## 3. 所属项目：<project name>（ctxa://project/<slug>/project.md）
<project.md 正文全文；属于多个项目时每个项目各一节>

## 4. 文档索引
| URI | 标题 | 类型 | 摘要 | 更新时间 |
<当前仓库、所属项目、基石层 knowledge/ 下的全部文档，status=deprecated 的不列；
 每层内按 updated 倒序>

## 5. 提示
- 需要细节请用 read_doc(uri)；不确定在哪里请用 search(query)。
- 引入新技术、完成功能、做重要决策或踩坑后，请顺手用 write_doc 更新对应文档。
```
- `cwd` 未注册时**不要报错**：仍返回第 1 节和基石层索引，并在开头提示"当前目录未注册，建议的仓库根目录是 X，可调用 register_repo"。
- `task` 在 MVP 中只记入日志。P1：小模型根据 `task` 挑选、压缩相关文档，进一步节省大模型 token。

#### 7.5.2 `list_docs`
```json
{
  "type": "object",
  "properties": {
    "scope": { "type": "string", "enum": ["foundation", "project", "repo"] },
    "target": { "type": "string", "description": "project slug 或 repo id；不填则根据 cwd 推断" },
    "cwd": { "type": "string" },
    "include_deprecated": { "type": "boolean", "default": false }
  },
  "required": ["scope"]
}
```
返回：Markdown 表格，外加 JSON 数组 `[{uri,title,kind,summary,status,updated}]`。

#### 7.5.3 `read_doc`
```json
{
  "type": "object",
  "properties": { "uri": { "type": "string" } },
  "required": ["uri"]
}
```
返回：文档原文（包含 frontmatter）。在原文之前加一行注释 `<!-- uri: ... | updated: ... -->`，方便模型在 `write_doc` 时回传 `base_updated`。
- 副作用（静默统计）：读取成功时，在 `~/.contexta/stats/usage.json` 中将该 URI 的 `reads` 计数 +1 并更新 `last_read`（供知识墙计算砖块权重，不消耗大模型 token；写入统计失败只记 warn，不影响返回）。

#### 7.5.4 `search`
```json
{
  "type": "object",
  "properties": {
    "query": { "type": "string" },
    "cwd": { "type": "string" },
    "scopes": {
      "type": "array",
      "items": { "type": "string", "enum": ["foundation", "project", "repo", "all"] },
      "default": ["repo", "project", "foundation"]
    },
    "limit": { "type": "integer", "default": 10, "maximum": 50 }
  },
  "required": ["query"]
}
```
- `scopes` 中的 `repo` / `project` 指 cwd 对应的仓库和项目；`all` 表示所有已注册的层。
- MVP 算法（`core::search`）：
  1. 把 query 切成词：按空白和标点切分；对连续的中文字符额外生成 2-gram。
  2. 对每份文档打分：`title` 命中每词 +5，`terms`/`tags` 命中每词 +4，`summary` 命中每词 +3，正文命中每次 +1（单词上限 +5）。全部不区分大小写。
  3. 结果按分数倒序，返回 `uri`、`title`、`summary`，以及正文中第一个命中位置前后各 80 字的片段。
- P1：换成 `tantivy` 全文索引。P2：向量检索。

#### 7.5.5 `write_doc`
创建或整篇替换一份文档。

```json
{
  "type": "object",
  "properties": {
    "uri": { "type": "string" },
    "title": { "type": "string" },
    "content": { "type": "string", "description": "Markdown 正文，不含 frontmatter" },
    "kind": { "type": "string" },
    "summary": { "type": "string" },
    "terms": { "type": "array", "items": { "type": "string" } },
    "tags": { "type": "array", "items": { "type": "string" } },
    "status": { "type": "string", "enum": ["draft", "active", "deprecated"] },
    "author": { "type": "string", "description": "调用方标识，如 claude-code、codex" },
    "base_updated": { "type": "string", "description": "read_doc 时看到的 updated；文件已被他人修改则返回 CONFLICT" }
  },
  "required": ["uri", "title", "content", "author"]
}
```
行为：
- **禁止写入** `ctxa://foundation/knowledge/...`，返回 `FORBIDDEN`，并提示改用 `propose_foundation`。`ctxa://foundation/preferences/...` 允许写入（用户可能让 AI 记录偏好）。
- 文件已存在时：保留 `created`、未知字段和 `generality`；未提供的可选字段保留原值；`updated` 设为当前时间。
- 提供了 `base_updated` 但与文件当前的 `updated` 不一致时，返回 `CONFLICT`，并附上当前最新的 `updated`。
- `summary` 未提供且原文件也没有时，取正文第一段的前 80 个字。
- 父目录不存在时自动创建。
- 返回：`uri`、`created`（true / false）、`updated`。

#### 7.5.6 `deprecate_doc`
不提供删除功能，只能标记为废弃。
```json
{
  "type": "object",
  "properties": {
    "uri": { "type": "string" },
    "reason": { "type": "string" },
    "replaced_by": { "type": "string", "description": "替代文档的 URI（可选）" },
    "author": { "type": "string" }
  },
  "required": ["uri", "reason", "author"]
}
```
行为：`status` 设为 `deprecated`，在正文开头插入 `> ⚠️ 已废弃：<reason>（替代：<replaced_by>）`。

#### 7.5.7 `propose_foundation`
大模型认为某条知识是通用的，提议移入基石层。
```json
{
  "type": "object",
  "properties": {
    "uri": { "type": "string", "description": "现有的仓库层或项目层文档" },
    "reason": { "type": "string", "description": "判断结果：为什么认为它是通用的" },
    "evidence": { "type": "string", "description": "依据：例如它在哪些场景下同样成立" },
    "suggested_path": { "type": "string", "description": "建议的基石层相对路径，如 knowledge/rust/error-handling.md" },
    "author": { "type": "string" }
  },
  "required": ["uri", "reason", "author"]
}
```
行为：
- 文档的 `generality` 必须是 `project`。已经是 `candidate` 时返回 `CONFLICT`（已在等待确认）。
- 把文档 `generality` 设为 `candidate`。
- 创建一条 `foundation_proposal` 待办（§9.3）。
- 返回："已提交给用户确认"。

#### 7.5.8 `register_repo`
```json
{
  "type": "object",
  "properties": {
    "path": { "type": "string" },
    "project": { "type": "string", "description": "加入的项目 slug（可选，必须已存在）" }
  },
  "required": ["path"]
}
```
行为：调用 `core::registry::add_repo`（§6.2）。返回 repo 信息和知识根目录。新建的仓库会在桌面应用下次运行时触发 `repo_init`。实现方式：在 `~/.contexta/repos/<id>/cache/needs_init` 写一个标记文件，由桌面应用检测并消费。

#### 7.5.9 `list_projects`
无参数。返回所有项目及其仓库（id、name、path、storage），以及未分组的仓库。

### 7.6 MCP Resources（P1）
把每份文档暴露为资源 `ctxa://...`，供支持 resources 的客户端直接浏览。MVP 不做。

---

## 8. 本地小模型运行时

### 8.1 选型
- 推理引擎：**llama.cpp** 的 `llama-server`（OpenAI 兼容 HTTP 接口），由桌面应用作为子进程启动。
- 模型：**OpenBMB / MiniCPM5-2B**，GGUF 格式（如 `MiniCPM5-2B-Q4_K_M.gguf`）。默认由用户在设置中直接选择本地已下载的 `.gguf` 文件路径（不限制具体文件名或存放目录）。
- MiniCPM5 需要较新的 llama.cpp 版本，设置页显示 `llama-server --version` 的输出，方便排查。
- 只有 MCP 进程和桌面后端通过 HTTP 调用小模型，前端不直接调用。

### 8.2 获取 llama.cpp 与模型
| 功能 | 优先级 | 说明 |
|---|---|---|
| 手动指定 `llama-server.exe` 路径 | P0 | 设置页文件选择框（默认检测 `~/.contexta/bin/llama/llama-server.exe`） |
| 手动指定本地 `.gguf` 路径 | P0 | 设置页文件选择框，指向已下载的模型文件 |
| 一键下载模型 | P1 | 从 `{hf_endpoint}/openbmb/MiniCPM5-2B-GGUF/resolve/main/<文件名>` 下载到 `~/.contexta/models/`，显示进度，支持取消；先写 `.part`，完成后改名 |
| 一键下载 llama.cpp | P1 | 从 GitHub Releases `ggml-org/llama.cpp` 下载 Windows 包（按硬件选 CPU / Vulkan / CUDA），解压到 `~/.contexta/bin/llama/` |

### 8.3 进程管理（`src-tauri/src/llm/runtime.rs`）
启动命令：
```
llama-server.exe -m <model_path> --host 127.0.0.1 --port <port> -c <ctx_size> -ngl <gpu_layers> [-t <threads>] --jinja <extra_args...>
```
- Windows 下用 `CREATE_NO_WINDOW` 标志启动，避免弹出控制台窗口。
- stdout / stderr 写入 `~/.contexta/logs/llama.log`，超过 10MB 时轮转。
- `port = 0` 时，先绑定 `127.0.0.1:0` 拿到一个空闲端口，释放后再传给 llama-server。
- 健康检查：每 500ms 请求一次 `GET /health`，返回 200 视为就绪；60 秒仍未就绪则视为失败，杀掉进程。
- 状态机：`Stopped → Starting → Ready → Stopping → Stopped`，任意状态都可能进入 `Error(msg)`。每次状态变化发出 Tauri 事件 `llm://status`。
- 应用退出时必须杀掉子进程。在 Windows 上把子进程加入 Job Object（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`），这样应用崩溃时子进程也会被清理。
- `config.llm.enabled && auto_start` 为真时，应用启动后自动拉起。
- Ready 运行中异常退出：最多自动重启 3 次，之后保持 `Error`。

### 8.4 `runtime.json`
状态变为 Ready 时写入，Stopped 时删除：
```json
{
  "llm": {
    "base_url": "http://127.0.0.1:52341",
    "model": "MiniCPM5-2B-Q4_K_M",
    "pid": 12345,
    "app_pid": 6789,
    "started": "2026-12-22T16:40:00+08:00"
  }
}
```
MCP 进程需要小模型时读取此文件；如果 `app_pid` 对应的进程已不存在，视为不可用。

### 8.5 调用接口（`contexta_core::llm::LlmClient`，MCP 与桌面后端共用）
```rust
pub struct ChatMessage { pub role: String, pub content: String }   // role: system | user | assistant

pub struct ChatOptions {
    pub temperature: f32,          // 默认 0.3
    pub max_tokens: u32,           // 默认 1024
    pub stop: Vec<String>,
    pub timeout_secs: u64,         // 默认 120
}

pub struct LlmClient { base_url: String, http: reqwest::Client }

impl LlmClient {
    pub fn from_runtime(home: &Path) -> Result<Option<LlmClient>>;   // 读取 runtime.json
    pub async fn health(&self) -> Result<bool>;                       // GET /health
    pub async fn chat(&self, msgs: &[ChatMessage], opts: &ChatOptions) -> Result<String>;
    // POST /v1/chat/completions，stream=false，返回 choices[0].message.content
}
```
- 调用前估算输入长度：按"字符数 / 2"粗略估算 token，超过 `ctx_size - max_tokens - 256` 时截断用户消息的尾部，并在日志中记录。
- MiniCPM 系列可能输出 `<think>...</think>` 思考内容，`chat` 返回前统一剔除。

### 8.6 潜意识任务框架（`src-tauri/src/jobs/`）
小模型具体负责哪些事以后再定，所以先搭一个通用的任务队列。

```rust
pub enum JobKind {
    RepoInit { repo_id: String },          // P0：已实现
    ReviewDoc { uri: String },             // 预留：大模型修改文档后，小模型审查
    WallRefresh { project: String },       // 预留：小模型整理知识墙分组
    Thought { project: String },           // 预留：小模型主动提出观点
}

pub struct Job { pub id: String, pub kind: JobKind, pub created: DateTime<Local>, pub attempts: u32 }
```
- 单 worker，串行执行（2B 模型同一时间只跑一个任务）。
- 队列只存在内存里；应用启动时扫描 `repos/*/cache/needs_init` 标记文件，补回 `RepoInit` 任务。
- 进度通过事件 `job://progress` `{ id, kind, stage, message }` 推给前端。
- 失败最多重试 2 次，之后生成一条 `job_failed` 待办（§9.3）。
- 文件监听（§11.6）检测到文档变化时调用 `jobs::on_docs_changed(uris)`。MVP 中这个钩子只写日志，为 `ReviewDoc` 预留。
- 预留的任务类型在代码里只定义，不实现，入队直接忽略并写日志。

### 8.7 首个任务：仓库初始化 `RepoInit`
目标：新接入一个**没有 `.contexta/`** 的仓库时，由小模型生成第一版仓库文档（草稿），再交给用户确认。

**第 1 步：确定性扫描**（`contexta_core::scan::scan_repo(path) -> RepoFacts`，不调用模型）
```rust
pub struct RepoFacts {
    pub name: String,
    pub remote: Option<String>,          // git remote get-url origin
    pub branch: Option<String>,          // git rev-parse --abbrev-ref HEAD
    pub tree: Vec<String>,               // 深度 ≤ 2 的目录树，遵守 .gitignore，最多 200 行
    pub manifests: Vec<Manifest>,        // 见下
    pub languages: Vec<(String, u32)>,   // 按扩展名统计的文件数，取前 8
    pub readme_excerpt: Option<String>,  // README* 前 3000 字
}
pub struct Manifest { pub file: String, pub kind: String, pub name: Option<String>, pub deps: Vec<String> }
```
- 识别的清单文件：`package.json`、`Cargo.toml`、`pyproject.toml`、`requirements.txt`、`go.mod`、`pom.xml`、`build.gradle(.kts)`、`*.csproj`、`composer.json`、`Gemfile`、`pubspec.yaml`。只在根目录和深度 1 的子目录里找。
- 依赖只提取包名，每个清单最多 50 个。
- 用 `ignore` crate 遍历；没有 git 命令时 `remote` / `branch` 为 `None`。
- 结果缓存到 `repos/<id>/cache/facts.json`。

**第 2 步：生成文档**（每份文档单独调用一次模型，减轻 2B 模型的负担）

| 文档 | 生成方式 |
|---|---|
| `structure.md` | 目录树由代码直接写入代码块；小模型只补一段"关键目录说明"，输入是 tree |
| `tech-stack.md` | 表格的"技术 / 版本"列由代码根据 manifests 和 languages 填好；小模型补"用途"列，"选择原因"列统一写"待补充" |
| `repo.md` | 小模型根据 README 摘录、manifests 名称和 tree 写"定位"小节（3~5 句话） |
| `features.md` | 小模型根据 README 摘录列出"已实现"条目；如果 README 没有相关信息，写"待 AI 补充" |
| `glossary.md` | 保留模板，不调用模型 |

统一的 system prompt：
```
你是一个代码仓库文档助手。只根据用户提供的事实写作，不要编造不存在的功能或技术。
输出简体中文 Markdown 正文，不要输出 frontmatter，不要用代码块包裹整个回答。
不确定的地方写"待补充"。
```

`repo.md` 的 user prompt 示例：
```
仓库名：{name}
远程地址：{remote}
主要语言：{languages}
清单文件：{manifests 的 file 与 name}
目录结构（节选）：
{tree 前 60 行}
README 摘录：
{readme_excerpt 前 2000 字}

请用 3~5 句话写出这个仓库的"定位"：它是做什么的、面向谁、核心模块有哪些。只输出这几句话。
```
其余几份文档的 prompt 按同样格式编写，放在 `src-tauri/src/jobs/prompts/*.txt`，用 `include_str!` 引入，方便后续调整。

**第 3 步：写入与提交确认**
- 所有生成的文档：`status: draft`，`author: minicpm`。frontmatter 由代码组装，模型输出只作为正文。
- 删除 `needs_init` 标记文件。
- 创建一条 `repo_init_review` 待办（§9.3）。
- 小模型不可用时（未配置、未启动或调用失败）：只写入确定性部分（目录树、技术栈表格），需要模型生成的小节写"待补充（本地模型不可用）"，待办里注明这一点。**不要因为模型不可用而阻塞仓库接入。**

---

## 9. 待办事项（Inbox）

### 9.1 定位
待办是 **AI 需要人类拍板的事**。项目有未处理的待办时，主页默认先显示待办列表，但**不阻塞查看知识墙**：页面顶部提供“直接看知识墙”切换按钮，用户随时可以跳过待办去看墙；在知识墙视图顶部也会保留一条轻提示（“还有 N 条待办 · 去处理”）。当所有待办处理完或忽略后，主页自动显示知识墙。

### 9.2 存储格式：`~/.contexta/inbox/<id>.json`
```json
{
  "id": "20261222-164000-a1b2",
  "type": "foundation_proposal",
  "scope": { "kind": "repo", "id": "contexta" },
  "title": "建议将「Tauri 2 打包时的图标要求」移入基石层",
  "body": "**判断**：……\n\n**依据**：……",
  "payload": { },
  "status": "pending",
  "created": "2026-12-22T16:40:00+08:00",
  "created_by": "claude-code",
  "resolution": null
}
```
- `id`：`<YYYYMMDD-HHmmss>-<4 位随机十六进制>`。
- `scope.kind`：`repo`（附 `id`）、`project`（附 `slug`）或 `global`。
- `status`：`pending` 或 `resolved`。处理后写入 `resolution: { "action": "...", "at": "...", "note": "..." }`，并把文件移到 `inbox/archive/<YYYY-MM>/`。
- **哪些待办显示在哪个项目主页**：
  - `scope = repo` → 显示在包含该仓库的所有项目主页；仓库未分组时显示在"未分组仓库"页。
  - `scope = project` → 只显示在该项目主页。
  - `scope = global` → 显示在所有项目主页和基石层页面。
  - 在任何一个页面处理后，其他页面同步消失。

### 9.3 待办类型

| type | 由谁创建 | payload | 可选操作 |
|---|---|---|---|
| `foundation_proposal` | MCP `propose_foundation` | `{ uri, reason, evidence, suggested_path }` | **确认移入**（可修改目标路径）/ **保留在项目** / **忽略** / 打开文档 |
| `repo_init_review` | `RepoInit` 任务 | `{ repo_id, docs: [uri], llm_used: bool }` | **确认** / **重新生成** / **忽略** / 打开文档 |
| `job_failed` | 任务框架 | `{ job_kind, error }` | **重试** / **忽略** |
| `review_suggestion` | 预留（小模型审查） | `{ uri, suggestion }` | 已阅 / 采纳 / 忽略 |
| `thought` | 预留（小模型观点） | `{ text, related: [uri] }` | 已阅 / 转为知识 / 忽略 |

### 9.4 各操作的行为（`core::inbox::resolve(id, action, params)`）

**通用操作 `dismiss`（忽略）**
- 所有类型的待办均支持。
- 将待办标记为 `resolved`（`action: "dismiss"`）并移到 `inbox/archive/<YYYY-MM>/`。
- 若待办为 `foundation_proposal`，同时将原文档的 `generality` 恢复为 `project`（不写 `foundation_rejected: true`，后续仍可再次提议）。

**`foundation_proposal`**
- `accept`（参数 `target_path`，默认取 `suggested_path`，再没有就用 `knowledge/<原文件名>`）：
  1. 目标文件已存在时，在文件名后加 `-2`、`-3`。
  2. 把原文档的内容写入 `ctxa://foundation/<target_path>`，设置 `generality: foundation`、`status: active`，保留 `created`，更新 `updated`。
  3. **删除原文件，不留旧副本或指路文档**。
  4. **改写全库引用**：扫描基石层、所有项目层、所有仓库层的 `.md` 文档，将其 frontmatter 的 `related` 字段和正文中的所有旧 URI 字符串替换为新的 `ctxa://foundation/<target_path>`（只写有实际变化的文档，且不覆盖其 `author`）。
  5. `resolution.note` 记录最终的 URI 和改写的引用文档数量。
- `reject`（保留在项目）：原文档设置 `generality: project`，并加上字段 `foundation_rejected: true`。之后对它再调用 `propose_foundation` 会返回 `CONFLICT: 用户此前已拒绝`。

**`repo_init_review`**
- `accept`：把 `docs` 中仍然是 `status: draft` 且 `author: minicpm` 的文档改为 `active`。
- `regenerate`：重新放入 `RepoInit` 任务，只覆盖仍然是 `draft` 且 `author: minicpm` 的文档；用户或大模型已修改过的文档不覆盖。本条待办标记为已处理，任务完成后会生成新的待办。

**`job_failed`**：`retry` 重新放入原任务。

### 9.5 待办卡片的界面
- 标题、来源（`created_by` + 时间）、正文（Markdown 渲染）。
- 涉及文档时提供"查看文档"按钮，打开文档抽屉（§11.4）。
- 操作按钮按 §9.3 排列，主要操作用主色按钮，所有卡片均提供"忽略"按钮。
- `foundation_proposal` 卡片：正文展示 AI 的**判断**和**依据**；目标路径用可编辑的输入框。

---

## 10. 知识墙

### 10.1 定位
以项目为单位，把项目里的知识可视化成一面墙。每块砖是**一份文档**或**一个技术名词**，点击就打开对应文档。墙的数据由代码根据文档自动生成（P0）；以后由小模型优化分组和排序（`WallRefresh`，预留）。展示形式可插拔，MVP 只实现"砖墙"，以后可以加知识图谱等。

### 10.2 数据结构（`core::wall`，Rust 与 TS 同构）
```ts
type Layer = 'foundation' | 'project' | 'repo';

interface WallData {
  scope: { kind: 'project'; slug: string } | { kind: 'foundation' } | { kind: 'ungrouped' };
  generatedAt: string;
  rows: WallRow[];
}

interface WallRow {
  category: WallCategory;
  label: string;          // 中文行名
  bricks: Brick[];
}

type WallCategory =
  | 'plan' | 'repos' | 'tech' | 'features' | 'decisions'
  | 'pitfalls' | 'knowledge' | 'terms' | 'foundation_used';

interface Brick {
  id: string;             // 文档砖为 uri；术语砖为 "term:<规范化名>"
  type: 'doc' | 'term';
  label: string;
  summary?: string;
  uri?: string;           // 文档砖：要打开的文档；术语砖：术语表条目所在文档（如有）
  anchor?: string;        // 术语砖：术语表中的锚点
  refs?: string[];        // 术语砖：提到该术语的文档 uri 列表
  layer: Layer;
  repoId?: string;
  kind?: string;
  weight: 1 | 2 | 3;      // 决定砖块宽度
  status: 'draft' | 'active';
  updated?: string;
  isNew: boolean;         // 上次查看之后新增或更新过
}
```

### 10.3 生成规则（`core::wall::build_project(slug)`）
数据来源：项目层文档、项目下所有仓库的文档、被这些文档引用过的基石层文档，以及 `~/.contexta/stats/usage.json` 中的文档读取计数。`deprecated` 的文档一律不上墙。

| 行（按顺序） | label | 内容 |
|---|---|---|
| `plan` | 规划与架构 | 项目层的 `overview` / `roadmap` / `architecture` 文档 |
| `repos` | 仓库 | 每个仓库的 `repo.md`，砖块文字用仓库名 |
| `tech` | 技术栈 | 每个仓库 `tech-stack.md` 表格第一列的技术名（去重后作为术语砖），再加上 `tech-stack.md` 本身（文档砖） |
| `features` | 功能 | 每个仓库的 `features.md` |
| `decisions` | 决策 | kind 为 `decision` 的文档 |
| `pitfalls` | 踩坑 | kind 为 `pitfall` 的文档 |
| `knowledge` | 知识 | kind 为 `knowledge` 的文档（含 `structure`、`glossary` 文档本身） |
| `terms` | 术语 | 各 `glossary.md` 中的三级标题，加上所有文档 `terms` 字段中**未出现在技术栈行**的词 |
| `foundation_used` | 用到的通用知识 | 项目层或仓库层文档在 `related` 或正文链接中指向的基石层文档 |

- 某一行没有砖块时不显示。行内按 `weight` 降序排列，同权重按 `updated` 降序。
- **术语规范化**：去掉首尾空格后转小写作为 key；显示文字用第一次出现时的写法。
- **权重**：
  - 文档砖：`score = usage.json 中该文档的 reads 次数 + 本项目内其他文档引用该 URI 的次数`。`score = 0` → 1，`1–3` → 2，`≥ 4` → 3。
  - 术语砖：`score = 提到该术语的文档数`。`score ≤ 1` → 1，`2–3` → 2，`≥ 4` → 3。
- **isNew**：`updated` 晚于 `projects/<slug>/.local/state.json` 中的 `last_viewed_at`。
- 基石层页面的墙（`build_foundation`）：行为 `偏好`（preferences）和 `通用知识`（knowledge，按一级子目录分组，每个子目录一行）。
- 生成结果缓存到 `.local/wall.json`；任何相关文档或 `usage.json` 变化时作废缓存。

### 10.4 交互
- **点击文档砖** → 打开文档抽屉。
- **点击术语砖**：
  - 有术语表条目 → 打开 `glossary.md` 并滚动到锚点。
  - 没有条目但 `refs` 只有 1 个 → 直接打开该文档。
  - `refs` 有多个 → 弹出小菜单列出这些文档。
  - `refs` 为空 → 弹出提示"暂无文档，可以让 AI 在下次任务中补充"，并提供"复制提问"按钮，复制内容为 `请在 Contexta 中为「<术语>」写一份知识文档，结合本项目的用法说明`。
- **悬停** → 显示 summary、所在仓库、更新时间、作者。
- 停留在墙页面 3 秒后，或离开页面时，调用 `mark_wall_viewed` 更新 `last_viewed_at`。

### 10.5 视觉规范（砖墙样式）
- 每行左侧是固定宽度 96px 的行名，右侧砖块 `flex-wrap` 排列。
- **错缝**：偶数行左边多缩进半块砖（48px），看起来像真实的砖墙。
- 砖块高 44px，宽度按 weight：1 → 120px，2 → 180px，3 → 240px；圆角 4px；文字单行省略。
- 颜色按 layer 区分：仓库层为中性色，项目层为蓝色系，基石层为琥珀色系；术语砖用浅底色，文档砖用实底色。
- `draft` 砖用虚线边框；`isNew` 砖右上角加小圆点。
- 支持浅色和深色主题（Tailwind `dark:`）。

### 10.6 可插拔展示
```ts
interface WallRendererProps { data: WallData; onOpenBrick: (b: Brick) => void }
type WallRenderer = React.FC<WallRendererProps>;
const renderers: Record<string, WallRenderer> = { bricks: BrickWall /*, graph: GraphWall (P2) */ };
```
根据 `config.ui.wall_style` 选择；找不到对应样式时回退到 `bricks`。

---

## 11. 桌面端界面

### 11.1 整体布局
- 窗口默认 1280×800，最小 960×600。
- 左侧边栏宽 220px，从上到下：
  1. Logo "Contexta"
  2. 🧱 基石层
  3. 分组标题"项目"，下面是项目列表（每项右侧显示待办数量角标），以及"+ 新建项目"
  4. 未分组仓库（有未分组仓库时才显示）
  5. 底部：本地模型状态点（灰 = 停止，黄 = 启动中，绿 = 就绪，红 = 错误）和 ⚙️ 设置
- 右侧是主区域。

### 11.2 路由（`react-router` v7，使用 HashRouter）
| 路径 | 页面 | 说明 |
|---|---|---|
| `/` | 重定向 | 没有项目 → `/onboarding`；否则 → 上次打开的项目 |
| `/onboarding` | 首次使用向导 | §11.7 |
| `/project/:slug` | 项目主页 | 待办或知识墙 |
| `/project/:slug/settings` | 项目设置 | 仓库管理、项目改名和删除 |
| `/foundation` | 基石层 | 全局待办或基石层知识墙 |
| `/ungrouped` | 未分组仓库 | 仓库列表，以及把仓库加入项目 |
| `/settings` | 应用设置 | 三个标签页：通用 / 本地模型 / MCP 接入 |

### 11.3 项目主页
```
┌──────────────────────────────────────────────────────────────┐
│ 项目名                     [仓库A] [仓库B] [+ 添加仓库]  [⚙]  │
├──────────────────────────────────────────────────────────────┤
│ 有待办时（默认视图，可随时切到知识墙）：                         │
│   "还有 3 件事需要你确认"                    [直接看知识墙 →]  │
│   [待办卡片（含 忽略）] [待办卡片（含 忽略）] ...               │
│                                                              │
│ 知识墙视图（没有待办时默认显示；若有未处理待办，顶部显示提醒条）：│
│   (如有待办) "还有 3 条待办未处理"                [去处理 →]   │
│   ┌────────────────────── 知识墙 ──────────────────────┐      │
│   │ 规划    [roadmap] [architecture]                  │      │
│   │ 仓库      [仓库A] [仓库B]                          │      │
│   │ 技术栈  [Tauri] [React] [Rust] ...                │      │
│   │ 决策      [MCP 选型] [三层存储]                    │      │
│   └───────────────────────────────────────────────────┘      │
└──────────────────────────────────────────────────────────────┘
```
- 仓库标签：点击打开仓库详情抽屉，内容包括 `repo.md` 渲染、本机路径、存储位置，以及"移入仓库 / 移出仓库""在资源管理器中打开""从项目移除"按钮。
- 顶部的搜索框（P1）调用 `search`。

### 11.4 文档抽屉
- 从右侧滑出，宽度为窗口的 60%，按 Esc 关闭。
- 头部：标题；kind / status / author / updated 标签；URI（点击复制）；按钮"在资源管理器中显示""编辑"。
- 正文：`react-markdown` + `remark-gfm` + `rehype-slug`。`ctxa://` 链接在抽屉内跳转；普通 http 链接用系统浏览器打开（`plugin-opener`）。
- 编辑模式：用等宽字体的 textarea 编辑原文（包括 frontmatter）。保存时调用 `write_doc_raw`，`author` 会被强制设为 `user`。MVP 不做所见即所得编辑。

### 11.5 Tauri 命令（`src-tauri/src/commands/`）
前端在 `src/lib/api.ts` 中封装同名、带类型的函数。Rust 侧所有命令返回 `Result<T, CmdError>`，其中 `CmdError { code: String, message: String }`。

```ts
// 应用
getAppInfo(): Promise<{ version: string; home: string; mcpPath: string }>
getConfig(): Promise<Config>
saveConfig(cfg: Config): Promise<void>

// 注册表
listProjects(): Promise<{ projects: ProjectView[]; ungrouped: RepoView[] }>
createProject(name: string): Promise<ProjectView>
renameProject(slug: string, name: string): Promise<void>
deleteProject(slug: string): Promise<void>
addRepo(path: string, project?: string): Promise<RepoView>
removeRepo(id: string, deleteLocal: boolean): Promise<void>
attachRepo(project: string, repoId: string): Promise<void>
detachRepo(project: string, repoId: string): Promise<void>
moveRepoStorage(id: string, to: 'in_repo' | 'local'): Promise<void>
revealPath(path: string): Promise<void>

// 文档
listDocs(scope: Layer, target?: string): Promise<DocMeta[]>
readDoc(uri: string): Promise<{ meta: DocMeta; raw: string; body: string }>
writeDocRaw(uri: string, raw: string): Promise<DocMeta>
revealDoc(uri: string): Promise<void>
search(query: string, scopes: string[], cwd?: string): Promise<SearchHit[]>

// 知识墙
getWall(scope: WallData['scope']): Promise<WallData>
markWallViewed(slug: string): Promise<void>

// 待办
listTodos(filter: { project?: string; foundation?: boolean; ungrouped?: boolean }): Promise<Todo[]>
resolveTodo(id: string, action: string, params?: Record<string, string>): Promise<void>

// 本地模型
llmStatus(): Promise<LlmStatus>   // { state: 'stopped'|'starting'|'ready'|'stopping'|'error'; message?: string; baseUrl?: string; version?: string }
llmStart(): Promise<void>
llmStop(): Promise<void>
llmTest(prompt: string): Promise<string>
// P1 可选：downloadModel() / cancelDownload()

// MCP 接入
getMcpSnippets(): Promise<{ claudeCode: string; codex: string; json: string; agentRules: string }>
```

公共类型：
```ts
interface RepoView { id: string; name: string; path: string; storage: 'in_repo' | 'local'; knowledgeRoot: string; exists: boolean; pendingTodos: number }
interface ProjectView { slug: string; name: string; repos: RepoView[]; pendingTodos: number }
interface DocMeta { uri: string; title: string; kind: string; summary?: string; terms: string[]; tags: string[]; status: string; generality: string; author?: string; created?: string; updated?: string; path: string }
interface SearchHit { uri: string; title: string; summary?: string; snippet: string; score: number }
interface Todo { id: string; type: string; scope: { kind: string; id?: string; slug?: string }; title: string; body: string; payload: Record<string, unknown>; status: string; created: string; createdBy: string }
```

后端推送的事件（前端用 `listen` 订阅，收到后刷新对应数据）：
| 事件 | 载荷 | 前端动作 |
|---|---|---|
| `kb://changed` | `{ uris: string[] }` | 刷新墙、文档列表；已打开的文档有变化时提示"已被修改，点击刷新" |
| `registry://changed` | `{}` | 刷新侧边栏 |
| `inbox://changed` | `{}` | 刷新待办和角标 |
| `llm://status` | `LlmStatus` | 更新状态点和设置页 |
| `job://progress` | `{ id, kind, stage, message }` | 在仓库标签上显示"初始化中…" |
| `download://progress`（P1） | `{ received, total }` | 更新下载进度条 |

### 11.6 文件监听（`src-tauri/src/watcher.rs`）
- 使用 `notify` + `notify-debouncer-full`，防抖 500ms。
- 监听：`~/.contexta/`（递归，排除 `logs/`、`models/`、`bin/`、`*.tmp-*`），以及每个 `storage = in_repo` 仓库的 `.contexta/` 目录。
- `registry.json` 变化时，重建仓库目录的监听列表，并发出 `registry://changed`。
- 知识文件变化：把路径映射成 URI，作废相关的墙缓存，发出 `kb://changed`，然后调用 `jobs::on_docs_changed`。
- `inbox/` 变化 → 发出 `inbox://changed`。
- 出现 `repos/*/cache/needs_init` → 放入 `RepoInit` 任务。

### 11.7 首次使用向导
1. **欢迎**：一句话介绍产品，显示数据目录位置。
2. **创建第一个项目**：输入项目名，然后用文件夹选择器添加若干仓库（可以跳过）。
3. **本地模型**（可跳过）：选择本机 `llama-server.exe` 路径和已下载的 `.gguf` 模型路径；点击"启动并测试"会发送"你好，请用一句话介绍你自己"，并显示回复。
4. **接入 AI**：显示 §7.2 的配置和 §7.3 的规则，各带复制按钮。
5. 完成 → 进入项目主页。

### 11.8 设置页
- **通用**：数据目录（只读，带"打开"按钮）；新仓库默认存储位置（local / in_repo）；主题（跟随系统 / 浅色 / 深色）。
- **本地模型**：启用开关；随应用自动启动；llama-server 路径；本地 `.gguf` 模型路径（下载按钮与 Hugging Face 端点为 P1）；端口；ctx_size；gpu_layers；threads；额外参数；状态与版本；启动 / 停止；测试输入框；"打开日志"。
- **MCP 接入**：`contexta-mcp.exe` 路径，各客户端的配置片段，Agent 规则片段，均带复制按钮。

---

## 12. 代码结构与依赖

### 12.1 目录结构
```
contexta/
├── Cargo.toml                    # [workspace] members = ["src-tauri", "crates/*"]，resolver = "3"
├── crates/
│   ├── contexta-core/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── error.rs          # CoreError 与错误码
│   │       ├── paths.rs          # 数据目录解析（CONTEXTA_HOME）
│   │       ├── fsutil.rs         # 原子写入、文件锁、移动目录
│   │       ├── config.rs
│   │       ├── slug.rs
│   │       ├── uri.rs            # Uri 解析与到磁盘路径的转换（唯一入口）
│   │       ├── doc.rs            # Frontmatter 解析与序列化，Doc / DocMeta
│   │       ├── templates.rs      # §5.5 的模板（include_str!）
│   │       ├── templates/*.md
│   │       ├── registry.rs       # 项目、仓库、resolve_cwd、存储位置切换
│   │       ├── store.rs          # list / read / write / deprecate 文档
│   │       ├── search.rs
│   │       ├── context.rs        # get_context 的上下文包
│   │       ├── stats.rs          # stats/usage.json 访问计数
│   │       ├── inbox.rs
│   │       ├── wall.rs
│   │       ├── scan.rs           # RepoFacts
│   │       └── llm.rs            # LlmClient
│   └── contexta-mcp/
│       └── src/
│           ├── main.rs           # 参数解析、日志、stdio 服务启动
│           └── tools.rs          # §7.5 的工具，只做参数转换，逻辑都调用 core
├── src-tauri/
│   ├── binaries/                 # 打包时放 contexta-mcp-<target-triple>.exe
│   └── src/
│       ├── main.rs
│       ├── lib.rs                # Builder、插件、状态、启动流程
│       ├── state.rs              # AppState：home、llm runtime、job 队列、watcher
│       ├── commands/{mod,app,registry,docs,wall,inbox,llm,mcp}.rs
│       ├── llm/{mod,runtime}.rs  # download.rs 为 P1
│       ├── jobs/{mod,repo_init}.rs
│       ├── jobs/prompts/*.txt
│       └── watcher.rs
├── src/
│   ├── main.tsx
│   ├── App.tsx                   # 路由与布局
│   ├── lib/{api.ts,types.ts,events.ts}
│   ├── store/{projects.ts,todos.ts,llm.ts}   # zustand
│   ├── components/
│   │   ├── Sidebar.tsx
│   │   ├── TodoList.tsx, TodoCard.tsx
│   │   ├── DocDrawer.tsx, Markdown.tsx
│   │   ├── RepoDrawer.tsx
│   │   └── wall/{WallView.tsx,BrickWall.tsx,Brick.tsx}
│   └── pages/{ProjectHome,ProjectSettings,FoundationPage,UngroupedPage,SettingsPage,Onboarding}.tsx
├── scripts/build-mcp.ps1         # 编译 contexta-mcp 并复制到 src-tauri/binaries/
└── docs/DESIGN.md
```

### 12.2 Rust 依赖
| crate | 用途 | 所在位置 |
|---|---|---|
| `serde`、`serde_json` | 序列化 | 全部 |
| `serde_yml`（或 `serde_norway`） | frontmatter YAML。用 `serde_yml::Mapping` 保留未知字段 | core |
| `chrono` | 时间，统一 RFC 3339 带本地时区 | core |
| `thiserror`、`anyhow` | 错误处理 | core 用 thiserror，bin 用 anyhow |
| `fd-lock` | 文件锁 | core |
| `dirs` | 用户主目录 | core |
| `ignore` | 遍历仓库并遵守 .gitignore | core |
| `walkdir` | 遍历知识目录 | core |
| `rand` | 生成随机 ID | core |
| `reqwest`（json、rustls-tls） | 调用 llama-server（P1 也用于下载模型） | core / tauri |
| `tokio` | 异步运行时 | mcp / tauri |
| `rmcp` | MCP 服务端 | mcp |
| `tracing`、`tracing-subscriber`、`tracing-appender` | 日志 | mcp / tauri |
| `notify`、`notify-debouncer-full` | 文件监听 | tauri |
| `tauri-plugin-dialog` | 文件夹 / 文件选择 | tauri |
| `tauri-plugin-opener` | 打开链接和资源管理器（已有） | tauri |
| `tauri-plugin-single-instance` | 防止两个实例同时管理 llama-server | tauri |
| `windows`（Job Object、`CREATE_NO_WINDOW`） | 子进程管理 | tauri，仅 Windows |
| `tempfile` | 测试 | dev |

frontmatter 的解析自己实现即可：文件以 `---\n` 开头，找到下一行 `---`，中间是 YAML。不需要额外的 crate。

### 12.3 前端依赖
`react-router`、`zustand`、`react-markdown`、`remark-gfm`、`rehype-slug`、`clsx`、`@tauri-apps/plugin-dialog`。样式用现有的 Tailwind CSS 4。不引入大型组件库。

### 12.4 core 关键 API（签名约定）
```rust
pub struct Home { pub root: PathBuf }               // paths.rs
impl Home { pub fn resolve(override_: Option<&Path>) -> Result<Home>; pub fn ensure_layout(&self) -> Result<()>; }

pub enum Uri { Foundation { rel: String }, Project { slug: String, rel: String }, Repo { id: String, rel: String } }
impl Uri {
    pub fn parse(s: &str) -> Result<Uri>;
    pub fn to_path(&self, home: &Home, reg: &Registry) -> Result<PathBuf>;
    pub fn from_path(path: &Path, home: &Home, reg: &Registry) -> Option<Uri>;
}

pub struct Doc { pub meta: DocMeta, pub extra: serde_yml::Mapping, pub body: String }
impl Doc { pub fn parse(raw: &str, fallback_title: &str) -> Doc; pub fn to_string(&self) -> String; }

pub struct Store<'a> { home: &'a Home, reg: &'a Registry }
impl Store<'_> {
    pub fn list(&self, scope: Scope, include_deprecated: bool) -> Result<Vec<DocMeta>>;
    pub fn read(&self, uri: &Uri) -> Result<Doc>;
    pub fn write(&self, uri: &Uri, input: WriteInput) -> Result<WriteResult>;   // §7.5.5 语义
    pub fn write_raw(&self, uri: &Uri, raw: &str, author: &str) -> Result<DocMeta>;
    pub fn deprecate(&self, uri: &Uri, reason: &str, replaced_by: Option<&Uri>, author: &str) -> Result<()>;
}

pub enum Scope { Foundation, Project(String), Repo(String) }

impl Registry {
    pub fn load(home: &Home) -> Result<Registry>;
    pub fn add_repo(home: &Home, path: &Path, project: Option<&str>) -> Result<AddRepoOutcome>;
    pub fn resolve_cwd(&self, cwd: &Path) -> Result<CwdContext>;
    // create_project / rename_project / delete_project / attach / detach / remove_repo / move_storage ...
}
```
所有修改注册表的函数内部自己完成"加锁 → 重新读取 → 修改 → 原子写入 → 解锁"，调用方不需要关心锁。

### 12.5 打包
- `tauri.conf.json`：`identifier` 改为 `com.contexta.app`；`bundle.externalBin: ["binaries/contexta-mcp"]`；窗口尺寸按 §11.1 设置。
- `scripts/build-mcp.ps1`：执行 `cargo build -p contexta-mcp --release`，把产物复制为 `src-tauri/binaries/contexta-mcp-x86_64-pc-windows-msvc.exe`。在 `beforeBuildCommand` 中先运行它。
- 运行时通过当前可执行文件所在目录找到 `contexta-mcp.exe`。开发模式下回退到 `target/debug/contexta-mcp.exe`。

### 12.6 测试要求
- core 的每个模块都要有单元测试。测试一律通过 `tempfile::TempDir` 作为 `CONTEXTA_HOME`；需要 git 仓库时，在临时目录里建一个 `.git/` 空目录来模拟。
- 必须覆盖的用例：
  1. URI 解析：合法格式；以及 `..`、反斜杠、非 `.md`、以 `.` 开头的路径段等非法情况。
  2. frontmatter 往返：未知字段不丢失；没有 frontmatter 的文件也能正确读取。
  3. `add_repo`：已有 `.contexta`、没有 `.contexta`、重复注册、`repo_id` 冲突、旧路径已不存在、slug 重名。
  4. `write`：新建、更新时保留 `created`、`base_updated` 冲突、禁止写入 `foundation/knowledge`。
  5. 存储位置切换：local → in_repo → local 后内容一致；目标已存在时报错。
  6. `resolve_cwd`：子目录匹配、最长匹配、Windows 大小写。
  7. `search`：标题命中排在正文命中之前；中文 2-gram 能命中。
  8. `inbox`：`foundation_proposal` 的 `accept`（验证原文件已删除、基石层已生成新文件、其他文档正文和 `related` 中的旧 URI 已全部改写）、`reject` 和 `dismiss` 全流程。
  9. `wall`：每一行的生成规则、基于访问计数与引用数的权重阈值、isNew。
- MCP 用 `npx @modelcontextprotocol/inspector <path>\contexta-mcp.exe` 手动验证每个工具。

---

## 13. 里程碑与验收标准

依赖关系：

```mermaid
flowchart LR
  M0["M0 工程改造"] --> M1["M1 core 存储与注册表"] --> M2["M2 core 检索/上下文/统计/待办/墙"]
  M2 --> M3["M3 MCP 服务器"]
  M2 --> M4["M4 桌面外壳"]
  M4 --> M5["M5 待办与知识墙界面"]
  M4 --> M6["M6 本地模型运行时"]
  M6 --> M7["M7 仓库初始化任务"]
  M3 --> M8["M8 接入页与打包"]
  M5 --> M8
  M7 --> M8
```

| 里程碑 | 内容 | 验收标准 |
|---|---|---|
| **M0** 工程改造 | 建立根 Cargo workspace；新建 `crates/contexta-core`、`crates/contexta-mcp` 空骨架；添加 §12.2 / §12.3 的依赖；按 §11.1 / §12.5 调整窗口和 identifier；在 `.gitignore` 中加入 `*.gguf` 防止误提交模型文件；更新 README 中的产品介绍 | `cargo build --workspace` 和 `npm run tauri dev` 都成功，窗口为 1280×800 |
| **M1** core 存储与注册表 | `paths`、`fsutil`、`config`、`slug`、`uri`、`doc`、`templates`、`registry`、`store` | §12.6 中第 1~6 条测试通过 |
| **M2** core 其余模块 | `search`、`context`、`stats`、`inbox`、`wall`、`scan`、`llm`（只做客户端） | §12.6 中第 7~9 条测试通过；`scan` 对本仓库能输出正确的清单文件和目录树 |
| **M3** MCP 服务器 | §7 的全部 9 个工具 | 用 Inspector 依次调用 9 个工具，结果符合 §7.5；在 Claude Code / Codex 中接入后，"注册仓库 → get_context → read_doc → write_doc → propose_foundation"全流程可用；stdout 中没有日志 |
| **M4** 桌面外壳 | 侧边栏、路由、项目增删改、添加仓库（文件夹选择器）、仓库抽屉、存储位置切换、文档抽屉（阅读和编辑）、文件监听、首次使用向导第 1、2 步 | 在界面中创建项目、添加仓库后，磁盘上出现 §4 规定的文件；在外部编辑器修改一份 md，1 秒内界面自动刷新 |
| **M5** 待办与知识墙界面 | `TodoList` / `TodoCard`（含忽略按钮）、待办与知识墙自由切换、`BrickWall`、基石层页面 | 通过 MCP 调用 `propose_foundation` 后，主页默认显示待办且可点"直接看知识墙"切换；确认移入后原文件被删除且引用被改写，墙正常刷新且符合 §10.3 / §10.5 |
| **M6** 本地模型运行时 | `llm/runtime`、设置页"本地模型"标签（选择本机 `llama-server.exe` 和 `.gguf`）、状态点、向导第 3 步 | 配置好路径后能启动，状态变为绿色；测试对话能返回中文回复；关闭应用后任务管理器中没有残留的 llama-server 进程 |
| **M7** 仓库初始化任务 | `jobs` 框架、`RepoInit`、prompts、`needs_init` 标记检测 | 添加一个没有 `.contexta` 的仓库后，1~3 分钟内生成 5 份草稿文档和一条 `repo_init_review` 待办；关闭模型后再添加仓库，仍会生成确定性部分和待办 |
| **M8** 接入页与打包 | 设置页"MCP 接入"标签、向导第 4 步、`build-mcp.ps1`、externalBin | `npm run tauri build` 生成的安装包安装后，复制出来的配置可以直接让 Claude Code / Codex 连上 |

**交给其他模型实现时的建议**：
- 每次只给一个里程碑，同时附上本文档全文。
- 要求它不得修改已完成里程碑的公共接口（§7.5、§11.5、§12.4）。确实需要修改时，先改本文档，再改代码。
- 每个里程碑完成后，由人类或更强的模型对照验收标准检查。

---

## 14. 已确认的设计决策与剩余约定

### 已确认
1. **数据目录**：放在 `%USERPROFILE%\.contexta\`（支持 `CONTEXTA_HOME` 覆盖），不放在安装目录。
2. **待办与知识墙**：有待办时主页默认先展示待办，每张卡片提供“忽略”按钮，且顶部提供“直接看知识墙”切换入口，不强制清零才能看墙。
3. **移入基石层不留尾巴**：确认移入后直接删除原文件，并自动改写全库文档（正文与 `related`）中的旧 URI 引用。
4. **不记录 AI 会话总结**：去掉 `log_session` 与“最近 AI 活动”时间线，大模型只负责读写知识；知识墙权重由 MCP 在 `read_doc` 时静默统计读取次数加文档引用数得到。
5. **本地模型配置**：MVP 通过文件选择器直接指向本机已下载的 `.gguf` 模型与 `llama-server.exe`；一键下载作为 P1 功能。

### 默认约定（如需调整随时修改）
6. **新仓库默认存放在本地**（`storage = local`），用户可在界面一键移入或移出仓库。
7. **基石层写入权限**：通用知识（`foundation/knowledge/`）只能通过"提议 → 用户确认"进入；个人偏好（`foundation/preferences/`）允许大模型直接写入。
8. **人类编辑文档**：MVP 只提供原文编辑（含 frontmatter），不做所见即所得编辑。
