# Contexta 关系索引（Relation Index）技术方案

> 状态：已确认选型，待实现 ｜ 关联文档：[DESIGN.md](./DESIGN.md)
>
> **给编码 AI 的说明**：本文档是关系索引模块的唯一实现依据。请严格按本文档的表结构、模块划分和接口签名实现；如果发现与 DESIGN.md 矛盾或有缺失，不要自行发明接口，先在代码里留 `// TODO(design): ...` 并向人类报告。第 15 章的每个里程碑都可以单独交给一个模型完成。

---

## 0. 目录

1. 背景、目标与非目标
2. 选型结论
3. 总体架构
4. 依赖与构建
5. 数据模型（SQLite 表结构）
6. 连接、并发与生命周期
7. 分词与全文检索（FTS5 + 自行分词）
8. 文档索引
9. 代码索引（tree-sitter 符号级）
10. 关系解析
11. 查询 API 与图遍历
12. MCP 工具变更
13. 桌面端变更
14. 降级、容错与性能指标
15. 里程碑与验收标准
16. 测试要求
17. 需要同步修改的 DESIGN.md 章节
18. 风险与后续演进

---

## 1. 背景、目标与非目标

### 1.1 背景
DESIGN.md §3 规定"文件即真相、没有数据库"。随着知识量增长，有两个问题越来越明显：
- `search` 每次都要遍历并解析全部 Markdown（`core::search::search_docs`），慢，而且排序粗糙。
- Agent 拿不到"文档 ↔ 文档""文档 ↔ 代码""代码 ↔ 代码"之间的关系。为了理解一段代码相关的知识，或者某条决策影响哪些代码，Agent 只能自己反复 grep，消耗大量 token。

### 1.2 目标
1. 引入一个**嵌入式、单文件、可重建**的关系索引 `~/.contexta/index.db`。
2. 存储并查询以下关系：
   - 文档 → 文档：frontmatter `related`、正文 `ctxa://` 链接、废弃替代关系。
   - 文档 → 代码：frontmatter `code_refs`、正文中提到的代码路径和符号、`structure.md` 中描述的目录。
   - 代码 → 代码（**符号级**）：定义 / 包含、导入、调用、类型引用、继承 / 实现。
3. 用 SQLite FTS5 + 自行分词替代现有的线性扫描检索，也替代 DESIGN.md §7.5.4 原计划 P1 引入的 tantivy。
4. 支持 C / C++、Java、TypeScript / JavaScript、Python、Go、Rust 六类语言。
5. MCP stdio 进程、桌面应用（含内嵌 HTTP MCP）**多进程并发读写**都安全。

### 1.3 非目标
- ❌ 数据库不是真相来源：删掉 `index.db` 后，必须能从 Markdown 和源代码完整重建。
- ❌ 不做类型推断级的精确调用图（不接 LSP / SCIP）。tree-sitter 只做语法分析，跨文件调用靠"名字 + 导入 + 作用域"推断，每条边都带置信度。
- ❌ 不由 Agent 通过 MCP 直接写入关系，也不由小模型推断关系。**所有关系都来自对文件的确定性扫描**（Agent 想声明文档与代码的关系，就把 `code_refs` 写进文档的 frontmatter，见 §8.3）。
- ❌ 不做源代码全文检索（Agent 自己有 grep），只检索符号名。
- ❌ 不做向量检索（P2，见 §18）。

---

## 2. 选型结论

| 决策 | 结论 | 理由 |
|---|---|---|
| 存储引擎 | **SQLite**（`rusqlite`，`bundled`） | WAL 模式下可以多进程并发读、写操作排队，能满足"多个 `contexta-mcp.exe` 加桌面应用同时读写"的硬约束；体积约 1–2MB；非常成熟 |
| 数据库定位 | **可重建的派生索引** | 符合"文件即真相"；in_repo 知识跟着 git 走，`index.db` 只在本机存在 |
| 全文检索 | **FTS5 + 在 Rust 中自行分词** | 和关系表在同一事务里，数据一致；没有 tantivy 单写入者锁的问题；中文由 jieba-rs 预先分词 |
| 中文分词 | **jieba-rs** `cut_for_search`，并把项目术语加入词典 | 分词质量好；术语表和 `terms` 字段动态加入词典，项目专有名词不会被切碎 |
| 代码解析 | **tree-sitter** + 6 类语言的语法包 | 增量、容错、多语言统一；有成熟的 tags 查询约定 |
| 图遍历 | SQL 递归 CTE；复杂算法需要时再把子图读进 `petgraph` | 2–3 层邻居查询用 CTE 足够，不需要专门的图数据库 |
| 被否决的方案 | LadybugDB / Kùzu、SurrealDB、CozoDB、DuckDB、redb + petgraph、tantivy | 只允许单进程写或进程独占文件，与本项目多进程架构冲突；或已停更、体积过大 |

---

## 3. 总体架构

```mermaid
flowchart LR
  subgraph Writers["读写方（多进程）"]
    MCP1["contexta-mcp.exe #1\n(Claude Code)"]
    MCP2["contexta-mcp.exe #2\n(Codex)"]
    APP["桌面应用\nTauri 后端 + 内嵌 HTTP MCP"]
  end

  subgraph Core["contexta-core::index"]
    DB["db.rs\n连接/PRAGMA/迁移"]
    TOK["tokenize.rs\njieba + 标识符拆分"]
    DOCS["docs.rs\n文档抽取"]
    CODE["code/*\ntree-sitter 解析"]
    RES["resolve.rs\n关系解析"]
    Q["query.rs / graph.rs\n检索与遍历"]
    SYNC["sync.rs\n对账与增量"]
  end

  FILES[("Markdown 知识文件")]
  SRC[("仓库源代码")]
  IDX[("~/.contexta/index.db\n(WAL)")]

  MCP1 & MCP2 & APP --> Core
  DOCS --> FILES
  CODE --> SRC
  Core --> IDX
  APP -- "watcher: 知识目录 + 仓库工作区" --> SYNC
```

**核心原则**：
1. **索引只写由文件推导出的事实**。任何写入路径都是"读文件 → 抽取 → 写库"，不存在"只写库"的路径。
2. **原始事实与派生关系分离**：解析出的"原始引用"（文档提到了什么、代码调用了什么名字）单独存表；"边"是解析后的派生结果。目标节点变化时只重新解析关系，不重新读文件（§10）。
3. **节点 ID 稳定**：节点用稳定的 `key` 做唯一键，重新索引时 upsert，不整体删除重建，避免指向它的边丢失。
4. **任何进程都能做增量更新**；全量构建由持有租约的一个进程完成（§6.4）。
5. **失败不阻塞主功能**：索引不可用时退回现有的文件扫描逻辑（§14.1）。

### 3.1 写入触发点

| 触发 | 进程 | 动作 |
|---|---|---|
| `Store::write` / `write_raw` / `deprecate` 成功后 | 任意 | `index::on_doc_changed(&[uri])` |
| `inbox::resolve` 的 foundation `accept`（移动文档 + 改写引用） | 任意 | 对删除、新建、被改写的全部 URI 调用 `on_doc_changed` |
| `registry` 的 add / remove repo、存储位置切换、项目增删、attach / detach | 任意 | `index::on_registry_changed()`（修正 repo / 项目归属，必要时标记需要全量） |
| watcher 发现知识文件变化（外部编辑器修改） | 桌面应用 | `on_doc_changed` |
| watcher 发现仓库源代码变化 | 桌面应用 | `on_code_changed(repo_id, &[rel_path])` |
| MCP 查询时发现涉及的文件已过期 | MCP | 就地增量更新这些文件（带时间预算，§9.8） |
| 应用启动 / 仓库首次注册 / 索引 schema 升级 | 桌面应用（无桌面应用时由 MCP 兜底） | `sync::reconcile(repo)` 对账 |

---

## 4. 依赖与构建

### 4.1 新增 crate（加到根 `Cargo.toml` 的 `[workspace.dependencies]`，由 `contexta-core` 引用）

| crate | 版本 | 用途 |
|---|---|---|
| `rusqlite` | `0.44`，features `["bundled"]` | SQLite（自带较新的 SQLite，FTS5、trigram 分词器、`contentless_delete` 均可用） |
| `jieba-rs` | `0.12` | 中文分词（使用内置默认词典） |
| `tree-sitter` | `0.27` | 解析运行时 |
| `streaming-iterator` | `0.1` | 遍历 `QueryCursor::matches` 的结果（tree-sitter ≥ 0.24 返回 StreamingIterator） |
| `tree-sitter-rust` | `0.24` | Rust |
| `tree-sitter-typescript` | `0.23` | TypeScript 与 TSX（`LANGUAGE_TYPESCRIPT` / `LANGUAGE_TSX`） |
| `tree-sitter-javascript` | `0.25` | JavaScript / JSX |
| `tree-sitter-python` | `0.25` | Python |
| `tree-sitter-go` | `0.25` | Go |
| `tree-sitter-java` | `0.23` | Java |
| `tree-sitter-c` | `0.24` | C |
| `tree-sitter-cpp` | `0.23` | C++ |
| `xxhash-rust` | `0.8`，features `["xxh3"]` | 文件内容哈希（变更检测，不需要密码学强度） |

> [!NOTE]
> 语法包的版本以实现时 crates.io 上的最新版为准。它们都通过 `tree-sitter-language` 导出 `LANGUAGE: LanguageFn`，用 `parser.set_language(&tree_sitter_rust::LANGUAGE.into())` 加载，和 `tree-sitter` 0.25+ 兼容。升级任何语法包后都要跑 §16 的查询文件测试，因为节点类型名可能变化。

### 4.2 Cargo feature
在 `contexta-core` 中定义：
```toml
[features]
default = ["code-index"]
code-index = ["dep:tree-sitter", "dep:streaming-iterator", "dep:tree-sitter-rust", "..."]
```
- `contexta-mcp` 和 `src-tauri` 默认都启用 `code-index`。原因是 MCP 必须能脱离桌面应用独立工作（DESIGN.md §3 决策 2），包括给过期文件做增量解析。
- 关闭 `code-index` 时，代码相关的查询返回"未启用代码索引"，文档索引和 FTS 照常工作。这个开关留给以后想精简 MCP 体积时使用。

### 4.3 体积与编译
- 预计每个可执行文件增加约 8–14MB（C++ 和 TypeScript 语法包最大，jieba 词典约 5MB）。`[profile.release]` 已开启 `lto` 和 `strip`，无需额外配置。
- 语法包会编译 C 代码。Windows 上需要 MSVC 工具链，Tauri 开发环境本来就有，CI（`.github/workflows/release.yml`）无需改动。
- jieba 词典在首次分词时用 `OnceLock<Jieba>` 懒加载（约 100–200ms），不影响 MCP 进程启动。

---

## 5. 数据模型（SQLite 表结构）

### 5.1 节点 key 规范

所有节点都有一个全局唯一、可读、稳定的 `key`：

| 节点类型 `kind` | key 格式 | 示例 |
|---|---|---|
| `doc` | 文档 URI（DESIGN.md §5.4） | `ctxa://repo/contexta/knowledge/tauri-ipc.md` |
| `file` | `code://<repo-id>/<相对路径>` | `code://contexta/crates/contexta-core/src/store.rs` |
| `dir` | `code://<repo-id>/<相对路径>/`（以 `/` 结尾） | `code://contexta/crates/contexta-core/src/` |
| `symbol` | `code://<repo-id>/<相对路径>#<限定名>` | `code://contexta/crates/contexta-core/src/store.rs#Store::list` |
| `module` | `ext://<语言>/<模块名>`（仓库外部依赖） | `ext://rust/serde_json`、`ext://ts/react` |

规则：
- 相对路径用 `/` 分隔，相对于 git 根目录，保留大小写。
- 限定名的生成规则见 §9.5。同一文件中出现完全相同的限定名时（例如 C++ / Java 重载），追加 `~<参数个数>`；仍然冲突时再追加 `~<序号>`，序号按出现顺序从 2 开始。例如 `Foo::bar~2`。
- `module` 节点不归属任何 repo，用于记录外部依赖，方便回答"哪些代码用到了 serde_json"。

### 5.2 DDL（`crates/contexta-core/src/index/schema.sql`，用 `include_str!` 引入）

```sql
-- ===== 元数据 =====
CREATE TABLE meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
-- 已知 key：schema_version、tokenizer_version、dict_hash、created、last_full_build

-- 每个仓库的索引状态
CREATE TABLE repo_state (
  repo_id        TEXT PRIMARY KEY,
  root_path      TEXT NOT NULL,          -- 规范化后的 git 根目录
  code_status    TEXT NOT NULL DEFAULT 'none',   -- none | building | ready | error
  code_indexed   TEXT,                   -- 最近一次完成全量/对账的时间（RFC 3339）
  doc_indexed    TEXT,
  file_count     INTEGER NOT NULL DEFAULT 0,
  symbol_count   INTEGER NOT NULL DEFAULT 0,
  error          TEXT
);

-- 全量构建租约（§6.4）
CREATE TABLE lease (
  name       TEXT PRIMARY KEY,           -- 例如 'full:contexta'
  owner_pid  INTEGER NOT NULL,
  owner_kind TEXT NOT NULL,              -- app | mcp
  heartbeat  INTEGER NOT NULL            -- unix 秒
);

-- ===== 节点 =====
CREATE TABLE node (
  id       INTEGER PRIMARY KEY,
  key      TEXT NOT NULL UNIQUE,
  kind     TEXT NOT NULL,                -- doc | file | dir | symbol | module
  repo_id  TEXT,                         -- doc（仓库层）/ file / dir / symbol 有值
  name     TEXT NOT NULL,                -- 显示名：文档标题 / 文件名 / 符号短名
  updated  TEXT                          -- 文档 updated 或文件 mtime
);
CREATE INDEX node_kind_repo ON node(kind, repo_id);
CREATE INDEX node_name ON node(name COLLATE NOCASE);

-- 文档附加属性（1:1）
CREATE TABLE doc (
  node_id    INTEGER PRIMARY KEY REFERENCES node(id) ON DELETE CASCADE,
  uri        TEXT NOT NULL UNIQUE,
  layer      TEXT NOT NULL,              -- foundation | project | repo
  scope_id   TEXT,                       -- project slug 或 repo id；基石层为 NULL
  path       TEXT NOT NULL,              -- 磁盘绝对路径
  title      TEXT NOT NULL,
  kind       TEXT NOT NULL,
  summary    TEXT,
  status     TEXT NOT NULL,
  generality TEXT NOT NULL,
  author     TEXT,
  created    TEXT,
  updated    TEXT,
  mtime_ns   INTEGER NOT NULL,
  size       INTEGER NOT NULL,
  hash       INTEGER NOT NULL            -- xxh3_64(原文)
);
CREATE INDEX doc_scope ON doc(layer, scope_id);

-- 文档中的术语（供知识墙和词典使用）
CREATE TABLE doc_term (
  doc_id INTEGER NOT NULL REFERENCES node(id) ON DELETE CASCADE,
  term   TEXT NOT NULL,                  -- 规范化：trim + 小写
  label  TEXT NOT NULL,                  -- 原始写法
  source TEXT NOT NULL,                  -- frontmatter | glossary | tech_stack
  PRIMARY KEY (doc_id, term, source)
);
CREATE INDEX doc_term_term ON doc_term(term);

-- 代码文件附加属性（1:1）
CREATE TABLE file (
  node_id      INTEGER PRIMARY KEY REFERENCES node(id) ON DELETE CASCADE,
  repo_id      TEXT NOT NULL,
  rel_path     TEXT NOT NULL,
  lang         TEXT NOT NULL,            -- c | cpp | java | ts | tsx | js | python | go | rust
  mtime_ns     INTEGER NOT NULL,
  size         INTEGER NOT NULL,
  hash         INTEGER NOT NULL,
  parse_status TEXT NOT NULL,            -- ok | partial | skipped | error
  parse_ms     INTEGER,
  package      TEXT,                     -- Go package / Java package / Python 模块路径 / Rust 模块路径
  UNIQUE (repo_id, rel_path)
);

-- 符号附加属性（1:1）
CREATE TABLE symbol (
  node_id     INTEGER PRIMARY KEY REFERENCES node(id) ON DELETE CASCADE,
  file_id     INTEGER NOT NULL REFERENCES node(id) ON DELETE CASCADE,
  parent_id   INTEGER REFERENCES node(id) ON DELETE CASCADE,  -- 外层符号（方法 → 类）
  kind        TEXT NOT NULL,             -- function | method | class | struct | interface | trait | enum | type | const | var | module | macro | field
  name        TEXT NOT NULL,             -- 短名：list
  qualname    TEXT NOT NULL,             -- 限定名：Store::list
  start_line  INTEGER NOT NULL,          -- 1 起
  end_line    INTEGER NOT NULL,
  signature   TEXT,                      -- 定义首行，最多 200 字符
  doc_comment TEXT,                      -- 紧邻的文档注释，最多 500 字符
  exported    INTEGER NOT NULL DEFAULT 0 -- pub / export / 首字母大写 / public
);
CREATE INDEX symbol_file ON symbol(file_id);
CREATE INDEX symbol_name ON symbol(name);
CREATE INDEX symbol_qualname ON symbol(qualname);

-- ===== 原始事实（解析产物，不依赖目标是否存在） =====

-- 代码中的引用：调用、类型引用、导入、继承……
CREATE TABLE code_ref (
  id          INTEGER PRIMARY KEY,
  file_id     INTEGER NOT NULL REFERENCES node(id) ON DELETE CASCADE,
  from_id     INTEGER REFERENCES node(id) ON DELETE CASCADE,  -- 所在的外层符号；顶层为 NULL（视为文件）
  rel         TEXT NOT NULL,             -- calls | references | imports | extends | implements
  name        TEXT NOT NULL,             -- 被引用的短名：list
  qual_hint   TEXT,                      -- 语法上可见的限定前缀：store::Store / self / this / pkg
  import_path TEXT,                      -- rel=imports 时的原始模块路径
  line        INTEGER NOT NULL
);
CREATE INDEX code_ref_file ON code_ref(file_id);
CREATE INDEX code_ref_name ON code_ref(name);

-- 文档中的提及：链接、代码路径、反引号符号、code_refs……
CREATE TABLE doc_mention (
  id       INTEGER PRIMARY KEY,
  doc_id   INTEGER NOT NULL REFERENCES node(id) ON DELETE CASCADE,
  rel      TEXT NOT NULL,                -- related | links_to | replaced_by | code_ref | mentions | describes
  target   TEXT NOT NULL,                -- 原始文本：URI / 路径 / 符号写法
  repo_hint TEXT,                        -- code_refs 中显式写出的 repo id
  line     INTEGER
);
CREATE INDEX doc_mention_doc ON doc_mention(doc_id);
CREATE INDEX doc_mention_target ON doc_mention(target);

-- ===== 派生关系 =====
CREATE TABLE edge (
  src        INTEGER NOT NULL REFERENCES node(id) ON DELETE CASCADE,
  dst        INTEGER NOT NULL REFERENCES node(id) ON DELETE CASCADE,
  rel        TEXT NOT NULL,
  origin     TEXT NOT NULL,              -- frontmatter | body | structure | syntax | resolver
  confidence REAL NOT NULL,              -- 0..1（§10.4）
  ref_id     INTEGER,                    -- 来源 code_ref.id 或 doc_mention.id（便于溯源）
  line       INTEGER,
  PRIMARY KEY (src, dst, rel)
) WITHOUT ROWID;
CREATE INDEX edge_dst ON edge(dst, rel);

-- ===== 全文检索 =====
-- 文档：仅用于匹配与 bm25 打分，不存原文（摘要片段由 Rust 从原文生成）
CREATE VIRTUAL TABLE doc_fts USING fts5(
  title, terms, summary, body,
  content='', contentless_delete=1,
  tokenize="unicode61 remove_diacritics 2 tokenchars '_'"
);
-- rowid = node.id

-- 符号名：trigram 支持标识符子串匹配
CREATE VIRTUAL TABLE symbol_fts USING fts5(
  name, qualname, words,
  content='', contentless_delete=1,
  tokenize='trigram case_sensitive 0'
);
-- rowid = node.id；words 为拆分后的标识符单词，如 "resolve ctx uri"
```

### 5.3 关系类型（`edge.rel`）一览

| rel | 方向 | 来源 | 说明 |
|---|---|---|---|
| `related` | doc → doc | frontmatter `related` | |
| `links_to` | doc → doc | 正文中的 `ctxa://` 链接 | |
| `replaced_by` | doc → doc | frontmatter `replaced_by`（§8.3） | 废弃文档指向替代文档 |
| `code_ref` | doc → file / symbol / dir | frontmatter `code_refs` | 作者显式声明，置信度最高 |
| `mentions` | doc → file / symbol / dir | 正文中的路径和反引号符号 | 启发式识别 |
| `describes` | doc → dir / file | `structure.md`（kind = structure）中的路径 | |
| `contains` | file → symbol、symbol → symbol、dir → file | 语法结构 | 由解析直接得出 |
| `imports` | file → file / dir / module | 导入语句 | |
| `calls` | symbol / file → symbol | 调用表达式 | |
| `references` | symbol / file → symbol | 类型标注、实例化、非调用的标识符引用 | |
| `extends` | symbol → symbol | 继承 | |
| `implements` | symbol → symbol | 实现接口 / trait | Rust `impl Trait for T` 也计入 |

> [!IMPORTANT]
> `contains` 边只写 file → 顶层符号、symbol → 直接子符号，dir → file 只写一层，不写传递闭包。需要传递关系时用递归 CTE 查询。

### 5.4 schema 版本
- `meta.schema_version` 与代码常量 `SCHEMA_VERSION: u32` 比较，同时写入 `PRAGMA user_version`。
- `meta.tokenizer_version` 与 `TOKENIZER_VERSION` 比较。分词逻辑或 jieba 版本变化时递增这个常量，触发重建 FTS（只重建 `doc_fts` / `symbol_fts`，不重新解析代码）。
- 处理方式见 §6.3。

---

## 6. 连接、并发与生命周期

### 6.1 打开连接（`index::db::open`）
```rust
pub struct IndexDb { conn: rusqlite::Connection, path: PathBuf }

impl IndexDb {
    pub fn open(home: &Home) -> Result<IndexDb>;          // 读写
    pub fn open_readonly(home: &Home) -> Result<IndexDb>; // 只读（schema 比代码新时使用）
}
```
每个连接打开后立即执行：
```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;      -- 派生数据，掉电丢最后几个事务可以接受
PRAGMA busy_timeout = 5000;       -- 与 DESIGN.md §4.5 的锁超时一致
PRAGMA foreign_keys = ON;
PRAGMA temp_store = MEMORY;
PRAGMA cache_size = -16000;       -- 约 16MB
PRAGMA mmap_size = 268435456;     -- 256MB
```
- 文件位置：`Home::index_db_path() = <home>/index.db`（在 `paths.rs` 中新增）。`index.db-wal`、`index.db-shm` 与之同目录。
- watcher 必须忽略 `index.db*`，否则每次写库都会触发界面刷新。在 `watcher.rs` 的排除规则里加上。
- `index.db` 永远放在 `~/.contexta/` 下，**不放在仓库里**，也就不会落在网络盘或同步盘上（SQLite WAL 在网络文件系统上不可靠）。

### 6.2 进程内连接管理
- `contexta-core` 提供 `IndexHandle`：内部一个写连接 `Mutex<IndexDb>`，以及一个按需创建的只读连接池（最多 4 个，`std::sync::Mutex<Vec<Connection>>` 实现即可，不引入 r2d2）。
- 桌面应用在 `AppState` 中持有一个 `Arc<IndexHandle>`。MCP stdio 进程在 `main` 中创建一个并传给 `mcp_tools`。
- 现有 `call_tool(home, name, args)` 签名改为接收 `&ToolCtx { home, index: Option<Arc<IndexHandle>> }`。为 `None` 时走降级路径（§14.1）。

### 6.3 启动与迁移流程

```mermaid
flowchart TD
  A["open(index.db)"] --> B{"文件存在?"}
  B -- 否 --> C["执行 schema.sql\n写 meta"] --> R["返回 Ready（空库）\n需要全量构建"]
  B -- 是 --> D{"PRAGMA quick_check 通过?"}
  D -- 否 --> E["改名为 index.db.corrupt-<时间戳>\n重新创建"] --> R
  D -- 是 --> F{"schema_version 比较"}
  F -- 相等 --> G{"tokenizer_version / dict_hash 一致?"}
  G -- 是 --> OK["Ready"]
  G -- 否 --> H["标记 fts_dirty，后台重建 FTS"] --> OK
  F -- "库版本 < 代码版本" --> I["BEGIN EXCLUSIVE（等待最多 5 秒）\n再次检查版本\n删除全部表并重建"] --> R
  F -- "库版本 > 代码版本" --> J["open_readonly + 降级\n日志 warn：'索引由更新版本创建'"]
```

- **不写增量迁移脚本**：索引是派生数据，版本不一致就直接重建，省掉迁移代码。
- `quick_check` 只在桌面应用启动时执行（耗时与库大小成正比）。MCP 进程跳过，遇到 `SQLITE_CORRUPT` 错误时降级，并写一个 `cache/index_corrupt` 标记文件，由桌面应用下次启动时处理。
- 库版本比代码新：通常是旧版 MCP 与新版桌面应用共存（例如 Agent 配置还指向旧路径）。旧进程只读，不能破坏新库。

### 6.4 写事务与租约
- **所有写操作**使用 `BEGIN IMMEDIATE`，一开始就拿写锁，避免读事务升级成写事务时出现 `SQLITE_BUSY`。
- **事务要短**：一个事务最多处理 200 个代码文件或 50 份文档，然后提交，让其他进程有机会写入。解析在事务外完成，事务内只做插入。
- **全量构建租约**：同一仓库的全量构建（首次索引、schema 重建后）同一时间只能由一个进程执行。
  ```rust
  pub fn try_acquire_lease(db: &IndexDb, name: &str, kind: &str) -> Result<Option<LeaseGuard>>;
  ```
  - 在 `BEGIN IMMEDIATE` 事务中：没有记录，或者 `heartbeat` 超过 30 秒未更新，或者 `owner_pid` 对应的进程已不存在 → 写入自己的 pid 并获取成功。
  - 持有者每处理一批（≤ 200 个文件）更新一次 `heartbeat`。`LeaseGuard` 被 drop 时删除记录。
  - 没拿到租约的进程不重复构建：查询时返回"索引构建中（由 pid X 执行）"，并使用已有的部分结果。
- **增量更新不需要租约**：单文件更新天然幂等（以文件哈希为准），多个进程同时更新同一文件，结果也一致。

### 6.5 WAL checkpoint
- SQLite 默认每 1000 页自动 checkpoint，保持默认。
- 桌面应用空闲时（全量构建结束、或每 10 分钟无写入）执行一次 `PRAGMA wal_checkpoint(TRUNCATE)`，避免 WAL 文件长期膨胀。
- 应用退出前执行 `PRAGMA optimize`。

---

## 7. 分词与全文检索（FTS5 + 自行分词）

### 7.1 为什么在 Rust 中分词
FTS5 自带的 `unicode61` 分词器把连续的中文字符当成一个 token，无法按词检索；`trigram` 分词器要求查询至少 3 个字符，常见的 2 字中文词搜不到。所以由 Rust 先把文本切成以空格分隔的词，再交给 `unicode61` 按空格切分：**分词逻辑完全由 Rust 控制，FTS5 只负责倒排索引和 bm25 打分。**

### 7.2 分词器（`index/tokenize.rs`）
```rust
pub struct Tokenizer { jieba: &'static Jieba }   // 全局 OnceLock，首次使用时初始化

impl Tokenizer {
    /// 用于建索引：返回空格分隔的 token 串
    pub fn index_text(&self, text: &str) -> String;
    /// 用于查询：返回去重后的 token 列表
    pub fn query_tokens(&self, query: &str) -> Vec<QueryToken>;
}
pub struct QueryToken { pub text: String, pub is_last_ascii: bool }
```

处理流程（建索引和查询用同一套规则，保证两边一致）：
1. **规范化**：Unicode NFKC 的简化版（全角 ASCII 转半角、全角空格转半角空格），统一转小写。不引入 `unicode-normalization` crate，手写全角到半角的映射即可（`U+FF01..U+FF5E` 减 `0xFEE0`）。
2. **按字符类别切段**：
   - CJK 段（`\u{3400}-\u{9FFF}`、`\u{F900}-\u{FAFF}`、`\u{20000}-\u{2FFFF}`，以及日文假名）→ 交给 jieba。
   - ASCII 字母数字段（含 `_`）→ 交给标识符拆分。
   - 其他字符 → 视为分隔符。
3. **中文**：`jieba.cut_for_search(seg, true)`（搜索引擎模式，开启 HMM），会同时输出长词和其中的短词，提高召回率。例如"关系索引技术方案"→ `关系 索引 技术 方案 关系索引 技术方案`。
4. **英文和标识符**：先输出整体（小写），再按 snake_case、camelCase、PascalCase、数字边界拆分，输出各个部分。例如 `resolveCtxUri` → `resolvectxuri resolve ctx uri`；`HTTPServer2` → `httpserver2 http server 2`。长度为 1 的 ASCII 片段丢弃（数字除外）。
5. **停用词**：中文去掉"的 了 和 是 在 与 及 或 也 就 都 而"等单字虚词（硬编码约 30 个），英文不去停用词（标识符里的 `is`、`get` 有意义）。

### 7.3 项目词典
- 启动时，以及 `doc_term` 变化后，把全部术语（frontmatter `terms`、`glossary.md` 三级标题、`tech-stack.md` 第一列）中包含 CJK 字符的条目，通过 `jieba.add_word(term, Some(freq), None)` 加入词典，`freq` 取 `jieba.suggest_freq(term)`，保证术语能被切成完整的一个词。
- 支持用户词典 `~/.contexta/dict.txt`（jieba 格式：`词 [词频] [词性]`，每行一个），存在时加载。
- 把"排序后的全部自定义词"的 xxh3 哈希写入 `meta.dict_hash`。哈希变化说明分词结果可能变了 → 后台重建 `doc_fts`。文档数量通常只有几百到几千篇，重建在 1 秒内可以完成。
- 因为 `Jieba` 需要可变访问才能 `add_word`，全局实例使用 `RwLock<Jieba>`：分词时加读锁，更新词典时加写锁。

### 7.4 文档 FTS 写入
```sql
-- rowid 为 node.id；contentless_delete=1 允许 INSERT OR REPLACE / DELETE
INSERT OR REPLACE INTO doc_fts(rowid, title, terms, summary, body) VALUES (?1, ?2, ?3, ?4, ?5);
```
- `terms` 列 = `terms` + `tags` 拼接后分词。
- `body` 去掉 frontmatter、代码块中的长内容（每个代码块最多保留前 20 行）和 HTML 注释后再分词。
- `deprecated` 文档也写入，查询时按需过滤（`doc.status`）。

### 7.5 文档查询（替代 `core::search::search_docs`）
1. `query_tokens(query)` 得到 token 列表。为空时直接返回空结果。
2. 构造 FTS5 查询串：每个 token 用双引号包起来（内部的 `"` 写成 `""`），最后一个 ASCII token 加前缀通配 `*`（实现输入时的前缀匹配）。
   - 第一轮：用 `AND` 连接，优先返回包含全部关键词的文档。
   - 第一轮结果少于 `limit` 时，第二轮用 `OR` 连接补足（排除已返回的文档）。
3. 打分与过滤：
   ```sql
   SELECT d.node_id, d.uri, d.title, d.summary, d.path,
          bm25(doc_fts, 5.0, 4.0, 3.0, 1.0) AS rank
   FROM doc_fts
   JOIN doc d ON d.node_id = doc_fts.rowid
   WHERE doc_fts MATCH ?1
     AND d.status != 'deprecated'
     AND (d.layer, d.scope_id) IN (/* 由 scopes + cwd 解析出的范围 */)
   ORDER BY rank            -- bm25 越小越相关
   LIMIT ?2;
   ```
   列权重 5 / 4 / 3 / 1 与 DESIGN.md §7.5.4 现有规则（title +5、terms +4、summary +3、body +1）保持一致。
4. **片段（snippet）**：contentless 表不能用 `snippet()`。由 Rust 读取原文件正文，找到第一个命中 token 的位置，前后各取 80 字（沿用 `search.rs` 现有的片段逻辑，抽成 `search::make_snippet`）。
5. **返回的 `score`**：`SearchHit.score` 为 `u32`。把 bm25 映射过去：`score = round(-rank * 100)`，下限为 0，保持接口不变。

### 7.6 符号 FTS
- 写入：`name` = 短名，`qualname` = 限定名，`words` = 标识符拆分后的单词用空格连接。
- 查询：
  - 查询词 ≥ 3 个字符：`symbol_fts MATCH '"<词>"'`（trigram 支持子串匹配），结合 `bm25(symbol_fts, 10.0, 5.0, 1.0)`。
  - 查询词 < 3 个字符：退化为 `SELECT ... FROM symbol WHERE name LIKE ?1 || '%' COLLATE NOCASE`。
  - 加权排序：完全匹配短名 > 前缀匹配 > 子串匹配；`exported = 1` 的符号额外加权。

---

## 8. 文档索引

### 8.1 入口
```rust
pub fn on_doc_changed(idx: &IndexHandle, home: &Home, reg: &Registry, uris: &[Uri]) -> Result<()>;
pub fn reindex_all_docs(idx: &IndexHandle, home: &Home, reg: &Registry) -> Result<DocIndexStats>;
```
对每个 URI：
1. `uri.to_path()` 得到路径。文件不存在 → 删除该 doc 节点（级联删除 FTS 以外的所有关联数据；FTS 行需要手动 `DELETE FROM doc_fts WHERE rowid = ?`），结束。
2. 读取 `mtime`、`size`。与 `doc` 表中的值相同 → 跳过。否则读原文、计算 `xxh3_64`，哈希相同 → 只更新 mtime，跳过。
3. `Doc::parse` 解析，然后抽取（§8.2）。
4. 一个事务内完成：upsert `node` + `doc`、替换 `doc_term`、替换 `doc_mention`、`INSERT OR REPLACE doc_fts`，然后对这份文档执行关系解析（§10.2）。
5. 同时检查有没有**其他**文档的 `doc_mention.target` 等于这个 URI 但尚未解析（例如 A 先链接了 B，B 后创建），有的话一并解析。

### 8.2 抽取规则（`index/docs.rs`）

| 抽取项 | 规则 | 写入 |
|---|---|---|
| `related` | frontmatter 数组，逐项去空格 | `doc_mention(rel='related')` |
| 正文链接 | 匹配 `ctxa://` 开头、直到空白或 `)` `]` `>` `"` `'` 反引号为止的子串，覆盖 Markdown 链接和裸 URI | `doc_mention(rel='links_to')` |
| `replaced_by` | frontmatter `replaced_by` 字段（§8.3） | `doc_mention(rel='replaced_by')` |
| `code_refs` | frontmatter 数组（§8.3） | `doc_mention(rel='code_ref')` |
| 正文代码路径 | 见 §8.4 | `doc_mention(rel='mentions')` |
| 反引号符号 | 见 §8.4 | `doc_mention(rel='mentions')` |
| structure 路径 | `kind = structure` 的文档：代码块中的目录树行，以及表格第一列中的路径 | `doc_mention(rel='describes')` |
| 术语 | frontmatter `terms`；`kind = glossary` 文档的三级标题；`kind = tech-stack` 文档表格第一列 | `doc_term` |

抽取时记录行号（`doc_mention.line`），方便以后在界面上定位。

### 8.3 frontmatter 新增字段
在 DESIGN.md §5.2 中新增两个**可选**字段（未知字段原样保留的规则不变）：

```yaml
code_refs:
  - crates/contexta-core/src/store.rs            # 文件
  - crates/contexta-core/src/index/              # 目录（以 / 结尾）
  - crates/contexta-core/src/store.rs#Store::write   # 符号
  - contexta-site:src/pages/index.tsx            # 跨仓库：<repo-id>:<路径>
replaced_by: ctxa://repo/contexta/knowledge/new-approach.md
```
- `code_refs` 中的路径相对于**文档所属仓库**的 git 根目录。项目层文档必须使用 `<repo-id>:` 前缀；基石层文档一般不写 `code_refs`。
- `deprecate_doc` 改为同时写入 frontmatter `replaced_by`（目前只写在正文提示里）。正文提示保留。
- `DocMeta` 增加 `code_refs: Vec<String>`、`replaced_by: Option<String>`，`Doc::parse` / `to_string_formatted` 相应处理，前端 `types.ts` 同步。

### 8.4 正文中代码提及的识别
只扫描**行内代码**（单个反引号）和**代码块外的链接文本**，不扫描普通正文，以降低误判。

1. **路径形态**：行内代码匹配 `^[\w.\-/]+\.(rs|ts|tsx|js|jsx|mjs|cjs|py|pyi|go|java|c|h|cc|cpp|cxx|hpp|hh|hxx)$`，或者包含 `/` 且以 `/` 结尾（目录）。可以带 `:行号` 后缀，解析时去掉。
2. **符号形态**：行内代码匹配以下任一模式，并且不含空格：
   - `A::b`、`A.b`、`A#b`（限定名，至少两段）
   - `foo()`、`Foo::bar()`（去掉末尾的 `()`）
   - PascalCase 或 camelCase 的单个标识符，长度 ≥ 4（例如 `IndexHandle`、`searchDocs`）
   - snake_case 单个标识符，必须含 `_`，长度 ≥ 5（例如 `on_doc_changed`）
3. 其他行内代码（命令行、配置值等）忽略。
4. 识别结果只存入 `doc_mention`，能不能解析到具体节点由 §10.2 决定。解析不到的保留在表中，等代码索引更新后再试。

### 8.5 代码解析范围
文档中提及的代码在哪些仓库里查找：

| 文档所在层 | 查找范围 |
|---|---|
| 仓库层 `ctxa://repo/<id>/...` | 仓库 `<id>`；显式 `repo-id:` 前缀可以指向其他仓库 |
| 项目层 `ctxa://project/<slug>/...` | 该项目包含的所有仓库 |
| 基石层 | 不解析启发式提及；只解析带 `repo-id:` 前缀的 `code_refs` |

---

## 9. 代码索引（tree-sitter 符号级）

### 9.1 模块结构
```
crates/contexta-core/src/index/code/
├── mod.rs          # 对外入口：index_repo / on_code_changed
├── discover.rs     # 文件发现与语言识别
├── lang.rs         # Language 枚举、语法加载、每种语言的规则表
├── parse.rs        # tree-sitter 解析 → ParsedFile
├── qualify.rs      # 限定名计算
├── imports.rs      # 各语言导入路径解析
└── queries/
    ├── rust.scm   ├── typescript.scm  ├── tsx.scm   ├── javascript.scm
    ├── python.scm ├── go.scm          ├── java.scm  ├── c.scm   └── cpp.scm
```

### 9.2 文件发现（`discover.rs`）
- 使用现有依赖 `ignore::WalkBuilder`：遵守 `.gitignore`、`.ignore`、全局 git 忽略规则，不跟随符号链接，跳过隐藏目录。
- 额外的硬编码排除目录：`node_modules`、`target`、`dist`、`build`、`out`、`vendor`、`third_party`、`.venv`、`venv`、`__pycache__`、`.next`、`.nuxt`、`coverage`。
- 支持仓库根目录下的 `.contextaignore`（gitignore 语法，通过 `WalkBuilder::add_custom_ignore_filename` 加入），让用户排除生成代码。
- 跳过：大于 1MB 的文件；前 8KB 中含 `\0` 的文件（二进制）；`*.min.js`、`*.bundle.js`、`*.d.ts`（只索引 `.d.ts` 会引入大量重复声明，P1 再考虑）、`*_pb2.py`、`*.pb.go`、`*.generated.*`。
- 每个仓库最多索引 50,000 个文件，超出时记录 warn，并在 `repo_state.error` 中说明。

**扩展名 → 语言**：

| 语言 `lang` | 扩展名 | 语法 |
|---|---|---|
| `rust` | `.rs` | `tree_sitter_rust::LANGUAGE` |
| `ts` | `.ts` `.mts` `.cts` | `tree_sitter_typescript::LANGUAGE_TYPESCRIPT` |
| `tsx` | `.tsx` | `tree_sitter_typescript::LANGUAGE_TSX` |
| `js` | `.js` `.mjs` `.cjs` `.jsx` | `tree_sitter_javascript::LANGUAGE`（该语法支持 JSX） |
| `python` | `.py` `.pyi` | `tree_sitter_python::LANGUAGE` |
| `go` | `.go` | `tree_sitter_go::LANGUAGE` |
| `java` | `.java` | `tree_sitter_java::LANGUAGE` |
| `c` | `.c` | `tree_sitter_c::LANGUAGE` |
| `cpp` | `.cc` `.cpp` `.cxx` `.c++` `.hpp` `.hh` `.hxx` `.h` `.ipp` `.inl` | `tree_sitter_cpp::LANGUAGE` |

> [!NOTE]
> `.h` 统一用 C++ 语法解析：C++ 语法基本兼容 C 头文件，而用 C 语法解析 C++ 头文件会产生大量错误节点。

### 9.3 变更检测
对每个文件：
1. 读取 `(mtime_ns, size)`，与 `file` 表一致 → 跳过。
2. 读内容，计算 `xxh3_64`，与 `file.hash` 一致 → 只更新 `mtime_ns`，跳过（`git checkout` 后经常出现 mtime 变了、内容没变的情况）。
3. 否则重新解析。
4. 对账时，`file` 表中存在但磁盘上已不存在的文件 → 删除节点（级联删除符号、引用和边）。

### 9.4 解析与抽取（`parse.rs`）
每种语言一个 `.scm` 查询文件，遵循 tree-sitter **tags 查询约定**（参考各语法仓库自带的 `queries/tags.scm`，在其基础上扩展），使用以下捕获名：

| 捕获名 | 含义 |
|---|---|
| `@definition.function` / `.method` / `.class` / `.struct` / `.interface` / `.trait` / `.enum` / `.type` / `.const` / `.var` / `.module` / `.macro` / `.field` | 定义节点（整个定义的范围） |
| `@name` | 定义或引用中的名字节点 |
| `@reference.call` | 调用 |
| `@reference.type` | 类型引用 / 实例化 |
| `@reference.import` | 导入语句（整个语句） |
| `@import.path` | 导入的模块路径字符串 |
| `@import.name` | 导入的具体名字（`use a::{b, c}` 中的 b、c；`from x import y` 中的 y） |
| `@reference.extends` / `@reference.implements` | 继承 / 实现的父类型名 |
| `@scope` | 影响限定名但本身不是符号的节点（Rust `impl` 块、C++ `namespace`） |
| `@doc` | 文档注释 |

示例（`queries/rust.scm` 片段）：
```scheme
(function_item name: (identifier) @name) @definition.function
(struct_item name: (type_identifier) @name) @definition.struct
(enum_item name: (type_identifier) @name) @definition.enum
(trait_item name: (type_identifier) @name) @definition.trait
(mod_item name: (identifier) @name) @definition.module
(macro_definition name: (identifier) @name) @definition.macro
(impl_item type: (_) @name) @scope
(impl_item trait: (_) @reference.implements type: (_))

(call_expression function: (identifier) @name) @reference.call
(call_expression function: (field_expression field: (field_identifier) @name)) @reference.call
(call_expression function: (scoped_identifier name: (identifier) @name)) @reference.call
(macro_invocation macro: (identifier) @name) @reference.call
(type_identifier) @name @reference.type

(use_declaration argument: (_) @import.path) @reference.import
```

解析产物：
```rust
pub struct ParsedFile {
    pub lang: Lang,
    pub package: Option<String>,          // §9.5
    pub symbols: Vec<ParsedSymbol>,       // 按出现顺序，含 parent 下标
    pub refs: Vec<ParsedRef>,
    pub status: ParseStatus,              // root.has_error() 时为 Partial（仍然保存结果）
}
pub struct ParsedSymbol {
    pub kind: SymbolKind, pub name: String, pub qualname: String,
    pub parent: Option<usize>, pub start_line: u32, pub end_line: u32,
    pub signature: Option<String>, pub doc_comment: Option<String>, pub exported: bool,
}
pub struct ParsedRef {
    pub rel: RefRel, pub name: String, pub qual_hint: Option<String>,
    pub import_path: Option<String>, pub from_symbol: Option<usize>, pub line: u32,
}
```
- **外层符号**：对每个引用，找出包含其所在行、范围最小的已定义符号作为 `from_symbol`。符号按起始位置排序后用栈扫描，复杂度 O(n)。
- **`qual_hint`**：引用节点在语法上的限定前缀，例如 `a.b.c()` 中 `c` 的前缀 `a.b`，`Foo::bar()` 中的 `Foo`，`self.x()` 中的 `self`。
- **签名**：定义节点首行，去掉首尾空白，截断到 200 字符。
- **文档注释**：定义节点前紧邻的注释节点（Rust `///`、Java/TS/C++ `/** */`、Go `//`），或 Python 函数体的第一个字符串字面量。去掉注释符号，截断到 500 字符。
- **是否导出**：

| 语言 | exported = 1 的条件 |
|---|---|
| Rust | 有 `visibility_modifier`（`pub` / `pub(crate)` 等） |
| TS / JS | 位于 `export_statement` 内 |
| Python | 名字不以 `_` 开头 |
| Go | 名字首字母大写 |
| Java | 有 `public` 修饰符 |
| C / C++ | 非 `static` 的顶层定义，或声明位于头文件中 |

- **解析器复用**：每个工作线程为每种语言缓存一个 `Parser`（`thread_local!`），`Query` 对象编译一次后全局共享（`OnceLock<Query>`，`Query` 是 `Send + Sync`）。
- **超时保护**：单个文件解析超过 2 秒时中止（`parser.set_timeout_micros` 在新版本中已被移除时，改用 progress callback 实现），记为 `parse_status = 'error'`。

### 9.5 限定名规则（`qualify.rs`）
限定名 = **模块前缀** + 外层作用域链（类、impl、namespace）+ 符号名。分隔符按语言惯例：

| 语言 | 模块前缀来源 | 分隔符 | 示例 |
|---|---|---|---|
| Rust | 由文件路径推导：`src/lib.rs` / `src/main.rs` → `crate`；`src/a/b.rs` 或 `src/a/b/mod.rs` → `crate::a::b`；工作区内其他 crate 以 crate 名开头 | `::` | `crate::store::Store::list` |
| Python | 从仓库根或 `src/` 起的路径，去掉 `.py` 和 `__init__` | `.` | `contexta.index.db.open` |
| Go | 文件中的 `package` 子句 + 目录路径（存入 `file.package` 的是目录路径） | `.` | `index.Handle.Open` |
| Java | `package` 声明 | `.` | `com.example.store.Store.list` |
| TS / JS | 不带扩展名的文件相对路径 | `#` 连接模块与符号，内部用 `.` | `src/lib/api#listDocs`、`src/lib/api#Client.get` |
| C / C++ | `namespace` 链；无命名空间时为空 | `::` | `contexta::Index::open` |

- Rust 的 `impl Foo` / `impl Trait for Foo` 中的方法挂在 `Foo` 下（`Store::list`），并额外生成一条 `Foo implements Trait` 的引用。
- 节点 key 中只使用**去掉模块前缀**的作用域链（例如 `#Store::list`），因为文件路径已经包含模块信息。`symbol.qualname` 存完整限定名，供检索和展示使用。

### 9.6 导入解析（`imports.rs`）
把 `ParsedRef(rel=imports)` 的 `import_path` 解析成仓库内的文件 / 目录，或外部模块：

| 语言 | 仓库内解析 | 外部模块 |
|---|---|---|
| Rust | `crate::a::b` / `super::` / `self::` → 按 §9.5 的模块路径映射回文件；`mod x;` → `x.rs` 或 `x/mod.rs`；以工作区内其他 crate 名开头 → 读取各 `Cargo.toml` 的 `[package] name`（注意 `-` 转 `_`）后映射 | 其他开头 → `ext://rust/<第一段>` |
| TS / JS | `./`、`../` 开头 → 依次尝试 `<p>`、`<p>.ts/.tsx/.js/.jsx/.mjs/.cjs`、`<p>/index.*`；P1：`tsconfig.json` 的 `paths` / `baseUrl` | 其他 → `ext://ts/<包名>`（`@scope/name` 保留两段） |
| Python | 相对导入 `.x` / `..x` → 基于当前包目录；绝对导入 → 依次在仓库根、`src/`、含 `__init__.py` 的顶层包中查找 `a/b.py` 或 `a/b/__init__.py` | 找不到 → `ext://python/<第一段>` |
| Go | 读取 `go.mod` 的 `module` 路径；以它开头的导入 → 去掉前缀得到目录，边指向 **dir 节点**（Go 以包为单位） | 其他 → `ext://go/<完整路径>` |
| Java | `import a.b.C` → 在所有 `src/main/java`、`src/test/java` 及仓库根下查找 `a/b/C.java`；`a.b.*` → 指向目录 | 找不到 → `ext://java/<前两段>` |
| C / C++ | `#include "x.h"` → 先相对当前文件目录，再在仓库中按文件名查找（唯一匹配才接受，多个匹配时取路径最近的一个，置信度降为 0.5） | `#include <x>` → `ext://c/<x>` |

导入解析得到的"名字 → 目标文件"映射，同时作为 §10.3 调用解析的输入。

### 9.7 构建流程

```mermaid
sequenceDiagram
  participant T as 调用方（app worker / MCP）
  participant D as discover
  participant P as 解析线程池（N = CPU 数 - 1，最少 1，最多 8）
  participant W as 写入线程（单个）
  participant DB as index.db

  T->>DB: try_acquire_lease("full:<repo>")（仅全量构建）
  T->>D: 遍历文件，与 file 表比较 mtime/size
  D->>P: 需要解析的文件列表
  P->>P: 读文件、哈希、tree-sitter 解析、抽取
  P->>W: ParsedFile（通过有界 channel，容量 256）
  loop 每 200 个文件
    W->>DB: BEGIN IMMEDIATE
    W->>DB: upsert node/file/symbol，替换 code_ref，写 symbol_fts
    W->>DB: COMMIT，更新租约心跳，发出进度
  end
  W->>DB: 对本批涉及的名字执行关系解析（§10.3）
  W->>DB: 更新 repo_state，释放租约
```
- 线程池用 `std::thread::scope` 加 `std::sync::mpsc::sync_channel` 实现，不引入 rayon。
- 符号 upsert 规则：按 key upsert，**保持已有 node.id 不变**；本次解析中不存在的旧符号（同一个 `file_id` 下）删除。
- 进度回调：`FnMut(IndexProgress { repo_id, done, total, phase })`。桌面应用把它转成 `index://progress` 事件；MCP 忽略。

### 9.8 谁来建索引
| 场景 | 行为 |
|---|---|
| 桌面应用运行中 | 仓库注册后、应用启动对账时，由**独立的索引 worker 线程**做全量或增量构建（不复用小模型的串行 job 队列，避免互相阻塞）。watcher 监听仓库工作区的代码变化，防抖 1 秒后增量更新 |
| 只有 MCP 运行 | 首次在某仓库调用依赖代码索引的工具（`get_related`、`find_symbol`、`get_context` 的相关代码部分）时：`code_status = none` → 尝试获取租约并同步构建，**时间预算 8 秒**，超时则把剩余部分交给后台线程继续，本次返回已有结果，并附上"代码索引构建中（x / y）"提示 |
| 查询时的新鲜度检查 | 只对**本次查询涉及的文件**做 stat 比较（最多 50 个），过期的就地重新解析（预算 500ms）。不对整个仓库做 stat |

watcher 扩展（`src-tauri/src/watcher.rs`）：
- 对每个已注册仓库的根目录增加一个递归监听。事件路径先经过 `ignore` 的 gitignore 匹配器（缓存在内存中，`.gitignore` 变化时重建）和扩展名过滤，命中的才进入代码更新队列。
- 仓库超过 50,000 个文件时，不监听工作区，改为每 5 分钟对账一次（只比较 mtime / size）。

---

## 10. 关系解析

### 10.1 原则
- 边全部由 `doc_mention` 和 `code_ref` 推导，**可以随时删除重算**。
- 解析是按需和增量的：只解析"本次变化涉及的来源"以及"名字与本次变化的符号相关的引用"。

### 10.2 文档提及的解析
对每条 `doc_mention`：

| rel | 解析方式 | 置信度 |
|---|---|---|
| `related` / `links_to` / `replaced_by` | `Uri::parse` 后在 `doc` 表中按 uri 查找 | 1.0 |
| `code_ref` | 解析成 `(repo_id, 路径, 符号?)`：路径以 `/` 结尾 → dir；有 `#` → 先按文件找，再在该文件的符号中按 key 匹配，失败时按 `name` 匹配 | 1.0（按 name 退化匹配时为 0.8） |
| `describes` | 在仓库中查找 dir 或 file 节点 | 0.9 |
| `mentions`（路径） | 精确路径 → 1 个结果；只有文件名 → 在查找范围内按文件名搜索，唯一匹配才接受 | 0.9 / 0.6 |
| `mentions`（符号） | 先按 `qualname` 后缀匹配（`Store::list` 能匹配到 `crate::store::Store::list`），再按 `name` 精确匹配；匹配结果 ≤ 3 个时全部建边，多于 3 个时放弃 | 唯一：0.8；2–3 个：0.4 |

- 目录节点 `dir` 在第一次被引用时按需创建（`kind = dir`），同时补上 dir → 直接子文件的 `contains` 边。
- 解析失败的 mention 保持未解析状态，不建边。

### 10.3 代码引用的解析
对每条 `code_ref(rel in calls/references/extends/implements)`，按以下顺序查找目标，**命中第一个层级就停止**：

| 优先级 | 查找范围 | 置信度 |
|---|---|---|
| 1 | `qual_hint` 为 `self` / `this` / `Self`：外层类型的方法 | 0.95 |
| 2 | 同一文件中定义的同名符号 | 0.9 |
| 3 | 本文件显式导入的名字（`import_name` 或被导入模块中的导出符号） | 0.85 |
| 4 | `qual_hint` 与某个符号的限定名后缀匹配（如 `store::Store` + `list`） | 0.8 |
| 5 | 同一包 / 目录内的符号（Go 同包、Java 同包、Python 同目录、Rust 同 crate） | 0.6 |
| 6 | 全仓库唯一的同名**导出**符号 | 0.4 |
| 7 | 全仓库 2–3 个同名导出符号：每个都建边 | 0.2 |
| — | 超过 3 个候选，或没有候选 | 不建边 |

- `imports` 边由 §9.6 直接确定：仓库内文件 0.95，按文件名猜测 0.5，外部模块 1.0。
- 同一 `(src, dst, rel)` 有多条引用时只保留一条边，置信度取最大值，`line` 取最小值。
- 为避免噪声，以下名字不参与第 5–7 级查找：长度 ≤ 2 的名字、各语言常见的方法名（`new`、`get`、`set`、`init`、`len`、`map`、`push`、`to_string`、`toString`、`clone` 等，按语言硬编码，约 40 个）。

### 10.4 增量重解析
文件 F 重新解析后：
1. 删除 `src` 属于 F 的文件节点或其符号的全部派生边（`calls`、`references`、`imports`、`extends`、`implements`）。
2. 对 F 的全部 `code_ref` 重新执行 §10.3。
3. 设 `N = F 中新增和删除的符号名集合`。在**同一仓库**内找出 `code_ref.name ∈ N` 的其他引用，删除它们的派生边后重新解析（名字之前解析到别处、现在可能指向 F，反之亦然）。
4. 对 `doc_mention` 中 target 可能与 F 的路径或 `N` 相关的条目（target 包含文件名，或以 `N` 中的某个名字结尾）重新执行 §10.2。
5. 符号被删除时，指向它的边已经通过外键级联删除，第 3、4 步会尝试把这些引用重新解析到新位置（例如函数被移到了另一个文件）。

### 10.5 全量重建
`index::rebuild_relations(repo_id)`：删除该仓库全部派生边 → 按文件批量执行 §10.3 → 对相关文档执行 §10.2。全量代码构建结束时调用一次，比逐文件增量解析更快。

---

## 11. 查询 API 与图遍历

### 11.1 Rust API（`index/query.rs`、`index/graph.rs`）
```rust
pub enum Target {
    Doc(Uri),
    Code { repo_id: String, path: String, symbol: Option<String> },   // 路径可以是目录
    Key(String),                                                        // 节点 key
}

pub struct NeighborQuery {
    pub target: Target,
    pub direction: Direction,          // Out | In | Both
    pub rels: Option<Vec<String>>,     // None = 全部
    pub depth: u8,                     // 1..=3
    pub min_confidence: f32,           // 默认 0.4
    pub limit: usize,                  // 默认 50，最大 200
}

pub struct RelatedNode {
    pub key: String, pub kind: String, pub name: String,
    pub repo_id: Option<String>,
    pub uri: Option<String>,           // 文档
    pub path: Option<String>,          // 代码：仓库相对路径
    pub line: Option<u32>,
    pub summary: Option<String>,       // 文档 summary 或符号 signature
    pub via: Vec<String>,              // 从起点到这里经过的关系，如 ["mentions", "calls"]
    pub depth: u8,
    pub score: f32,                    // §11.3
}

impl IndexHandle {
    pub fn search_docs(&self, q: &str, scope: &SearchScope, limit: usize) -> Result<Vec<SearchHit>>;
    pub fn find_symbols(&self, q: &str, repos: &[String], kinds: Option<&[String]>, limit: usize) -> Result<Vec<SymbolHit>>;
    pub fn neighbors(&self, q: &NeighborQuery) -> Result<Vec<RelatedNode>>;
    pub fn docs_for_code(&self, target: &Target, limit: usize) -> Result<Vec<RelatedNode>>;   // 入边：code_ref/mentions/describes，并向上看所属文件和目录
    pub fn code_for_doc(&self, uri: &Uri, limit: usize) -> Result<Vec<RelatedNode>>;
    pub fn callers(&self, target: &Target, depth: u8, limit: usize) -> Result<Vec<RelatedNode>>;  // 影响分析
    pub fn status(&self) -> Result<IndexStatus>;
}
```

### 11.2 k 层邻居（递归 CTE）
```sql
WITH RECURSIVE walk(id, depth, path, via, conf) AS (
  SELECT ?1, 0, ',' || ?1 || ',', '', 1.0
  UNION ALL
  SELECT e.dst, w.depth + 1,
         w.path || e.dst || ',',
         w.via || e.rel || '>',
         w.conf * e.confidence
  FROM walk w
  JOIN edge e ON e.src = w.id
  WHERE w.depth < ?2
    AND e.confidence >= ?3
    AND (?4 IS NULL OR e.rel IN (SELECT value FROM json_each(?4)))
    AND instr(w.path, ',' || e.dst || ',') = 0         -- 防止环路
)
SELECT n.key, n.kind, n.name, w.depth, w.via, MAX(w.conf) AS conf
FROM walk w JOIN node n ON n.id = w.id
WHERE w.depth > 0
GROUP BY w.id
ORDER BY w.depth, conf DESC
LIMIT ?5;
```
- `Direction::In` 时把 `e.src`、`e.dst` 互换；`Both` 时两个方向各查一次后合并（UNION ALL 两个递归分支）。
- 每层最多展开 200 个节点：在 Rust 中按层迭代执行（每层一条 SQL，`IN (...)` 传入上一层的 id），比单条递归 CTE 更容易控制扇出。**实现时优先使用按层迭代**，上面的 CTE 作为 depth ≤ 2 且扇出小的快速路径。
- 符号会自动"向上归并"：查询某个文件时，起点集合 = 文件节点 + 它包含的全部符号节点（`contains` 闭包）。这样查询文件 `store.rs` 的相关文档时，也能找到提及 `Store::write` 的文档。

### 11.3 排序分数
```
score = 路径置信度乘积 × 关系权重 × 1/(1 + depth) × 节点加成
```
- 关系权重：`code_ref` 1.0、`related` / `links_to` 0.9、`describes` 0.8、`mentions` 0.7、`calls` 0.7、`imports` 0.5、`references` 0.5、`contains` 0.4、`extends` / `implements` 0.8。
- 节点加成：文档 `status = active` ×1.0、`draft` ×0.8、`deprecated` ×0.3；`kind = decision / pitfall` 的文档 ×1.2（对 Agent 最有价值）；`usage.json` 中读取次数 > 0 的文档 ×1.1。
- 同一节点经多条路径到达时，取最高分。

---

## 12. MCP 工具变更

工具定义集中在 `core::mcp_tools`（stdio 进程和桌面应用的内嵌 HTTP MCP 共用），`crates/contexta-mcp/src/tools.rs` 同步修改。返回格式沿用 DESIGN.md §7.4：Markdown 说明 + 可选的 ```json 代码块。

### 12.1 `search`（修改）
- 输入不变，新增可选参数：
  ```json
  "kinds": { "type": "array", "items": { "type": "string", "enum": ["doc", "symbol"] }, "default": ["doc"] }
  ```
- `doc` 结果改由 FTS 提供（§7.5），返回字段不变。
- `symbol` 结果：`[{ key, name, qualname, kind, repo_id, path, line, signature }]`，查找范围与 `scopes` 对应的仓库一致。
- 索引不可用时退回现有的线性扫描，并在文本开头注明"（索引不可用，已使用慢速检索）"。

### 12.2 `get_related`（新增）
```json
{
  "type": "object",
  "properties": {
    "target": { "type": "string", "description": "文档 URI（ctxa://...）、代码路径（相对仓库根，可带 #符号，目录以 / 结尾）、或节点 key（code://...）" },
    "cwd": { "type": "string", "description": "target 为代码路径时用于确定仓库" },
    "direction": { "type": "string", "enum": ["out", "in", "both"], "default": "both" },
    "relations": { "type": "array", "items": { "type": "string" }, "description": "限定关系类型，见文档；不填为全部" },
    "depth": { "type": "integer", "default": 1, "minimum": 1, "maximum": 3 },
    "limit": { "type": "integer", "default": 30, "maximum": 100 }
  },
  "required": ["target"]
}
```
返回文本按类别分组：
```markdown
# 与 `crates/contexta-core/src/store.rs` 相关的内容

## 相关文档（4）
| URI | 标题 | 关系 | 摘要 |
| ctxa://repo/contexta/knowledge/write-conflict.md | 写入冲突检测 | code_ref | ... |

## 调用方（6）
| 符号 | 位置 | 置信度 |
| `mcp_tools::call_tool` | crates/contexta-core/src/mcp_tools.rs:212 | 0.85 |

## 依赖（被它调用 / 导入，8）
...

> 提示：用 read_doc 阅读文档；需要更多层级时把 depth 调到 2。
```
后面附 ```json 代码块，内容为 `RelatedNode[]`。

### 12.3 `find_symbol`（新增）
```json
{
  "type": "object",
  "properties": {
    "query": { "type": "string", "description": "符号名或其片段，可带限定前缀，如 Store::write" },
    "cwd": { "type": "string" },
    "repo": { "type": "string", "description": "repo id；不填则根据 cwd 推断，再不行就搜索全部仓库" },
    "kinds": { "type": "array", "items": { "type": "string" } },
    "limit": { "type": "integer", "default": 20, "maximum": 50 }
  },
  "required": ["query"]
}
```
返回每个符号的限定名、类型、位置、签名、文档注释摘要，以及**提及它的文档数量**（提示 Agent 可以接着调用 `get_related`）。

### 12.4 `get_context`（增强）
- 传入 `task` 时，在现有第 4 节"文档索引"之后插入新的一节：
  ```markdown
  ## 4.5 与本次任务可能相关的内容
  ### 文档
  - [标题](ctxa://...) — summary（命中：FTS / 关联自 xxx）
  ### 代码
  - `Store::write`（crates/contexta-core/src/store.rs:120）— 被 2 份文档提及
  ```
  生成方式：用 `task` 做 FTS 检索，取前 5 篇文档和前 5 个符号，再对它们做 1 层 `neighbors` 扩展（`min_confidence = 0.6`），合并去重后取前 10 条。
- 这一节属于截断优先级最低的内容（在第 4 节之后、第 5 节之前），超出 `max_chars` 时最先截掉。
- `task` 为空或索引不可用时，不输出这一节。

### 12.5 `write_doc`（修改）
- 新增可选参数 `code_refs: string[]`（语义见 §8.3），写入 frontmatter。未提供时保留原值。
- 写入成功后调用 `on_doc_changed`（这是"读文件 → 写库"的触发点，不是直接写库）。

### 12.6 `deprecate_doc`（修改）
- `replaced_by` 同时写入 frontmatter 字段（§8.3）。

### 12.7 Agent 行为规则补充（DESIGN.md §7.3）
在规则第 3 条后追加：
```markdown
   - 写文档时，如果内容针对具体代码，在 `code_refs` 中列出相关的文件、目录或符号（如 `src/store.rs#Store::write`），方便以后按代码找到这份知识。
6. **修改代码前**：可以调用 `get_related` 查看这个文件或符号关联的决策和踩坑记录，以及它的调用方。
```

---

## 13. 桌面端变更

### 13.1 Tauri 命令（`src-tauri/src/commands/index.rs`，前端 `api.ts` 同名封装）
```ts
indexStatus(): Promise<IndexStatus>
rebuildIndex(repoId?: string): Promise<void>        // 不传 = 删除 index.db 后全部重建
getRelated(target: string, opts?: { direction?: 'out'|'in'|'both'; depth?: number; limit?: number }): Promise<RelatedNode[]>

interface IndexStatus {
  dbPath: string; dbSizeBytes: number; schemaVersion: number; available: boolean; message?: string;
  repos: { repoId: string; codeStatus: 'none'|'building'|'ready'|'error'; files: number; symbols: number; codeIndexed?: string; error?: string }[];
  docs: number; edges: number;
}
```

### 13.2 事件
| 事件 | 载荷 | 前端动作 |
|---|---|---|
| `index://progress` | `{ repoId, phase: 'discover'|'parse'|'resolve', done, total }` | 仓库标签上显示"索引中 x%"；设置页刷新 |
| `index://ready` | `{ repoId }` | 刷新相关面板 |

### 13.3 界面
- **设置页新增"索引"标签页**：数据库路径与大小、每个仓库的状态、文件数和符号数、"重建"按钮、"打开 `.contextaignore`"按钮。
- **文档抽屉（P1）**：底部新增"关联"面板，列出 `code_for_doc` 结果（点击后在资源管理器中定位文件）和反向链接的文档（"被哪些文档引用"）。
- **知识墙（P1）**：DESIGN.md §10.3 的文档砖权重中，"被其他文档引用的次数"改为直接查询 `edge` 入度，不再每次遍历全部文档。

---

## 14. 降级、容错与性能指标

### 14.1 降级矩阵
| 情况 | 行为 |
|---|---|
| `index.db` 打不开、损坏、库版本比代码新 | `ToolCtx.index = None` 或只读：`search` 退回 `core::search::search_docs`（保留现有实现作为备用，不要删除）；`get_related` / `find_symbol` 返回 `INTERNAL: 索引不可用：<原因>`，提示用户在桌面应用中重建 |
| 写库时 `SQLITE_BUSY`（超过 `busy_timeout`） | 本次索引更新放弃并记 warn，**不影响 `write_doc` 等主操作的返回**；下次对账时补上 |
| 文件解析失败 | 记为 `parse_status = 'error'`，跳过，不影响其他文件 |
| 部分语法错误 | `parse_status = 'partial'`，正常保存能抽取到的结果 |
| 仓库路径不存在（移动或删除） | `repo_state.code_status = 'error'`，保留旧数据，不清空 |
| `code-index` feature 未启用 | 代码相关的查询返回"未启用代码索引" |

> [!IMPORTANT]
> 任何索引错误都不能让 `write_doc`、`register_repo` 等写操作失败。索引更新失败只记日志，由对账机制补齐。

### 14.2 性能目标（Windows、普通 SSD、8 核）
| 指标 | 目标 |
|---|---|
| 1,000 份文档的全量文档索引 | < 2 秒 |
| 单文档增量更新（`write_doc` 后） | < 30ms（不包括 jieba 首次加载） |
| 10,000 个源文件的仓库首次代码索引 | < 60 秒 |
| 单个源文件增量更新（含关系重解析） | < 100ms |
| `search`（doc，FTS） | p95 < 20ms |
| `get_related` depth = 1 | p95 < 30ms；depth = 2 时 < 150ms |
| 10,000 文件仓库的 `index.db` 大小 | < 150MB |
| MCP 进程启动（不触发构建） | 增加 < 50ms |

---

## 15. 里程碑与验收标准

```mermaid
flowchart LR
  I0["I0 基础设施"] --> I1["I1 文档索引 + FTS"]
  I1 --> I2["I2 代码解析（6 类语言）"]
  I2 --> I3["I3 关系解析"]
  I3 --> I4["I4 MCP 工具"]
  I3 --> I5["I5 桌面端集成"]
```

| 里程碑 | 内容 | 验收标准 |
|---|---|---|
| **I0** 基础设施 | 依赖、`Home::index_db_path`、`index::db`（打开、PRAGMA、schema、版本检查、损坏处理）、租约、`IndexHandle`、`ToolCtx` 改造；watcher 忽略 `index.db*` | §16 中第 1–3 条测试通过；两个进程同时循环写入 1,000 次不出错 |
| **I1** 文档索引 + FTS | `tokenize`、项目词典、`docs.rs` 抽取、`on_doc_changed`、`reindex_all_docs`、FTS 查询替换 `search`；`DocMeta` 增加 `code_refs` / `replaced_by`；`Store`、`inbox` 写入后调用索引钩子 | §16 中第 4–7 条通过；现有 `search` 相关测试全部通过；2 字中文词能检索到 |
| **I2** 代码解析 | `discover`、`lang`、9 个查询文件、`parse`、`qualify`、`imports`、构建流程、增量与对账 | 用 `tests/fixtures/code/<lang>/` 中的小样例仓库验证：每种语言的符号、限定名、导入解析符合预期；对本仓库（contexta）首次索引 < 10 秒 |
| **I3** 关系解析 | §10 全部规则、增量重解析、`neighbors` / `callers` / `docs_for_code` / `code_for_doc` | §16 中第 8–10 条通过；在本仓库中，`get_related("crates/contexta-core/src/store.rs")` 能列出调用方 `mcp_tools.rs` 和提及它的文档 |
| **I4** MCP 工具 | §12 的全部变更；Agent 规则片段更新 | 用 MCP Inspector 调用 `search`（doc / symbol）、`get_related`、`find_symbol`、`get_context(task)`，结果符合 §12；索引文件被删除后各工具仍能降级工作 |
| **I5** 桌面端集成 | 索引 worker、watcher 监听仓库工作区、Tauri 命令、事件、设置页"索引"标签 | 在外部编辑器修改一个 `.rs` 文件，2 秒内 `get_related` 结果更新；删除 `index.db` 后点击"重建"能完整恢复；关闭应用后再用 MCP 单独查询，结果正常 |

**交给其他模型实现时**：每次只给一个里程碑，同时附上本文档和 DESIGN.md。不得修改已完成里程碑的公共接口（§5.2 表结构、§11.1 API、§12 工具 schema）。确实需要修改时，先改本文档，再改代码。

---

## 16. 测试要求

测试统一使用 `tempfile::TempDir` 作为 `CONTEXTA_HOME`（与 DESIGN.md §12.6 一致）。必须覆盖：

1. **打开与迁移**：新建库；schema 版本低 → 重建；schema 版本高 → 只读降级；文件损坏 → 改名后重建。
2. **并发**：两个线程（各用独立连接，模拟两个进程）同时写入不同文档 1,000 次，无错误、数据完整；一个连接持有写事务 3 秒时，另一个连接的写入会等待并最终成功。
3. **租约**：持有者存活时其他调用方获取失败；心跳超时后可以抢占；持有者 pid 不存在时可以抢占。
4. **分词**：中文 2 字词、术语词典生效（加入"知识墙"后不再被切成"知识 墙"）、camelCase / snake_case 拆分、全角转半角、建索引与查询的分词结果一致。
5. **FTS 检索**：标题命中排在正文命中之前；`AND` 无结果时 `OR` 补足；ASCII 前缀匹配；`deprecated` 文档被过滤；包含 `"` 和 FTS 运算符（`AND`、`NEAR`、`*`、`:`）的查询不报错。
6. **文档抽取**：`related`、`ctxa://` 链接、`code_refs`（文件 / 目录 / 符号 / 跨仓库）、行内代码中的路径和符号、structure 目录树、术语。
7. **文档增量**：修改后 FTS 与 `doc_mention` 更新；删除后节点、边、FTS 行全部清除；A 先链接不存在的 B，B 创建后边自动出现；foundation `accept` 移动文档后，引用它的边指向新 URI。
8. **代码抽取**：每种语言一组样例，断言符号的 kind、qualname、范围、exported，以及 `code_ref` 列表。样例放在 `crates/contexta-core/tests/fixtures/code/<lang>/`。
9. **关系解析**：§10.3 每个优先级至少一个用例；常见方法名不参与模糊匹配；函数从文件 A 移到文件 B 后，调用边和文档的 `mentions` 边都指向新位置，且符号节点 id 在原文件内保持稳定。
10. **图查询**：depth 1 / 2 / 3；环路不死循环；`min_confidence` 过滤；文件起点会归并其中的符号。
11. **降级**：`ToolCtx.index = None` 时，`search` 结果与旧实现一致。

---

## 17. 需要同步修改的 DESIGN.md 章节

本方案落地时，需要同步修改 DESIGN.md 的以下内容，保持两份文档一致：

| 章节 | 修改 |
|---|---|
| §1.4 MVP 范围 | 不做项中的"知识图谱视图（预留接口）"保留；补充"关系索引见 RELATION_INDEX.md" |
| §3 关键设计决策 1 | 改为"文件即真相；`index.db` 是可随时重建的派生索引，不保存任何无法从文件推导出的数据" |
| §4.2 目录结构 | 增加 `index.db`（及 `-wal` / `-shm`）、`dict.txt`（可选） |
| §5.2 Frontmatter | 增加 `code_refs`、`replaced_by` |
| §7.3 Agent 规则 | 按 §12.7 补充 |
| §7.5 工具清单 | `search` 增加 `kinds`；新增 `get_related`、`find_symbol`；`get_context` 增加 4.5 节；`write_doc` 增加 `code_refs` |
| §7.5.4 search 算法 | P1 的 tantivy 改为"FTS5 + jieba 分词（已实现）" |
| §11.5 / §11.6 | 增加索引相关命令、事件，以及 watcher 对仓库工作区的监听 |
| §12.2 Rust 依赖 | 增加 §4.1 中的 crate |

---

## 18. 风险与后续演进

### 18.1 风险
| 风险 | 影响 | 应对 |
|---|---|---|
| 名字推断的调用边存在误判 | Agent 可能被误导 | 每条边都有置信度，默认过滤 < 0.4；工具输出中展示置信度；常见方法名不参与模糊匹配 |
| 大仓库（> 50k 文件、monorepo）首次索引慢、watcher 开销大 | 首次体验差 | 文件数上限、`.contextaignore`、超大仓库改为定时对账、MCP 侧有时间预算 |
| 语法包升级导致节点类型名变化 | 查询文件失效 | 固定语法包版本；每种语言都有样例测试，升级时跑一遍 |
| 安装包体积增加 | 下载变慢 | `code-index` feature 可以关闭；以后可以考虑把语法包改为按需下载的动态库（P2） |
| 新旧版本进程共存 | 旧进程写坏新库 | §6.3 版本检查：库版本更新时旧进程只读 |
| jieba 默认词典对技术术语切分不好 | 召回率下降 | 项目术语自动加入词典 + 用户词典 + 搜索引擎模式 |

### 18.2 后续演进
- **P1**：TS `tsconfig.json` paths、`.d.ts` 索引；文档抽屉"关联"面板；知识墙权重使用 `edge` 入度；`get_context` 根据关系自动挑选文档（配合小模型压缩）。
- **P1**：新增语言（C#、Kotlin、PHP、Ruby、Swift），只需要增加语法包、查询文件和 §9.5 / §9.6 的规则。
- **P2**：向量检索。增加 `sqlite-vec` 扩展和 `embedding` 表，与 FTS 结果做混合排序（RRF）。
- **P2**：精确调用图。可选接入 SCIP 索引文件（由各语言的 scip 工具生成），作为 `origin = 'scip'`、置信度 1.0 的边导入，与 tree-sitter 结果合并。
- **P2**：知识图谱视图（DESIGN.md §10.6 的 `graph` 渲染器），直接使用 `neighbors` API。
