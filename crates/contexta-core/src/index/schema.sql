-- Contexta Relation Index Schema (see docs/RELATION_INDEX.md §5.2)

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
  id        INTEGER PRIMARY KEY,
  doc_id    INTEGER NOT NULL REFERENCES node(id) ON DELETE CASCADE,
  rel       TEXT NOT NULL,                -- related | links_to | replaced_by | code_ref | mentions | describes
  target    TEXT NOT NULL,                -- 原始文本：URI / 路径 / 符号写法
  repo_hint TEXT,                        -- code_refs 中显式写出的 repo id
  line      INTEGER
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
