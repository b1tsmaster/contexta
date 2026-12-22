# Contexta

Contexta 是一个**以 AI 为主要读写者**的跨项目知识库桌面应用：大模型通过 MCP 读写项目知识，本地小模型（`llama.cpp` + `MiniCPM5-2B`）在后台辅助整理，人类通过「待办 + 知识墙」了解 AI 在项目里用了什么知识、做了什么决定。

完整设计见 [docs/DESIGN.md](docs/DESIGN.md)。

## 技术栈

- **桌面壳**：Tauri 2 + Rust（共享核心库 `contexta-core` + 独立 stdio MCP 服务 `contexta-mcp`）
- **前端**：React 19 + TypeScript + Vite + Tailwind CSS 4 + Zustand + React Router
- **本地小模型**：`llama-server`（OpenAI 兼容 HTTP 接口，Windows + NVIDIA CUDA）+ `MiniCPM5-2B` GGUF

## 目录结构

- `crates/contexta-core/`：核心存储、注册表、检索、上下文包、待办、知识墙、仓库扫描、LLM 客户端
- `crates/contexta-mcp/`：独立 stdio MCP 服务器可执行文件
- `src-tauri/`：Tauri 桌面后端（命令、文件监听、`llama-server` 子进程管理、后台任务队列）
- `src/`：React 前端界面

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
