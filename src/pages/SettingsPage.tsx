import { useEffect, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import clsx from 'clsx';
import { api } from '../lib/api';
import type { AppInfo, Config, McpServerStatus, McpSnippets } from '../lib/types';
import { useLlmStore } from '../store/llm';

function formatMb(bytes: number): string {
  return `${(bytes / 1024 / 1024).toFixed(0)} MB`;
}

export function SettingsPage() {
  const [tab, setTab] = useState<'general' | 'llm' | 'mcp'>('llm');
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [cfg, setCfg] = useState<Config | null>(null);
  const [snippets, setSnippets] = useState<McpSnippets | null>(null);
  const [mcpStatus, setMcpStatus] = useState<McpServerStatus | null>(null);
  const [saved, setSaved] = useState(false);
  const [showAdvancedPaths, setShowAdvancedPaths] = useState(false);
  const [testPrompt, setTestPrompt] = useState('你好，请用一句话介绍你自己');
  const [testReply, setTestReply] = useState('');
  const [testBusy, setTestBusy] = useState(false);
  const [dlBusy, setDlBusy] = useState(false);
  const [llmErr, setLlmErr] = useState<string | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const { status: llmStatus, assets, download, refresh: refreshLlm, refreshAssets, setDownload } =
    useLlmStore();

  useEffect(() => {
    void api.getAppInfo().then(setInfo);
    void api.getConfig().then((c) => {
      // Clear stale legacy default paths under ~/.contexta that are not actively used
      const cleanLlama = c.llm.llama_server_path.includes('.contexta\\bin\\llama')
        ? ''
        : c.llm.llama_server_path;
      const cleanModel = c.llm.model_path.includes('.contexta\\models\\')
        ? ''
        : c.llm.model_path;
      setCfg({
        ...c,
        llm: { ...c.llm, llama_server_path: cleanLlama, model_path: cleanModel },
      });
    });
    void api.getMcpSnippets().then(setSnippets);
    void api.mcpServerStatus().then(setMcpStatus);
    void refreshLlm();
    void refreshAssets();

    let unlistenMcp: (() => void) | undefined;
    void listen<McpServerStatus>('mcp://status', (e) => {
      setMcpStatus(e.payload);
    }).then((fn) => {
      unlistenMcp = fn;
    });
    return () => {
      unlistenMcp?.();
    };
  }, [refreshLlm, refreshAssets]);

  const handleSave = async () => {
    if (!cfg) return;
    await api.saveConfig(cfg);
    applyTheme(cfg.ui.theme);
    await refreshAssets();
    setSaved(true);
    setTimeout(() => setSaved(false), 1500);
  };

  const pickFile = async (title: string, filters?: { name: string; extensions: string[] }[]) => {
    const res = await open({ multiple: false, directory: false, title, filters });
    return typeof res === 'string' ? res : null;
  };

  const copy = (key: string, text: string) => {
    void navigator.clipboard.writeText(text);
    setCopiedKey(key);
    setTimeout(() => setCopiedKey(null), 1200);
  };

  const isDownloading =
    download?.status === 'downloading' || download?.status === 'extracting';

  const tabBtn = (id: 'general' | 'llm' | 'mcp', label: string) => (
    <button
      onClick={() => setTab(id)}
      className={clsx(
        'border-b-2 px-4 py-2 text-sm font-medium transition-colors',
        tab === id
          ? 'border-blue-600 text-blue-600 dark:text-blue-400'
          : 'border-transparent text-slate-500 hover:text-slate-700 dark:text-slate-400',
      )}
    >
      {label}
    </button>
  );

  return (
    <div className="flex h-full flex-col">
      <header className="border-b border-slate-200 bg-white px-6 pt-4 dark:border-slate-800 dark:bg-slate-900">
        <div className="flex items-center justify-between pb-3">
          <h1 className="text-lg font-semibold">设置</h1>
          {cfg && (
            <button
              onClick={() => void handleSave()}
              className="rounded-md bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700"
            >
              {saved ? '已保存 ✓' : '保存设置'}
            </button>
          )}
        </div>
        <div className="flex gap-2">
          {tabBtn('general', '通用')}
          {tabBtn('llm', '本地模型')}
          {tabBtn('mcp', 'MCP 接入')}
        </div>
      </header>

      <main className="flex-1 overflow-y-auto p-6">
        <div className="mx-auto max-w-3xl space-y-5">
          {tab === 'general' && cfg && info && (
            <div className="space-y-4 rounded-lg border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
              <div className="flex items-center justify-between text-sm">
                <div>
                  <div className="font-medium">知识库数据目录</div>
                  <div className="font-mono text-xs text-slate-400">{info.home}</div>
                </div>
                <button
                  onClick={() => void api.revealPath(info.home)}
                  className="rounded border border-slate-300 px-3 py-1 text-xs hover:bg-slate-100 dark:border-slate-700"
                >
                  打开
                </button>
              </div>

              {assets && (
                <div className="flex items-center justify-between text-sm">
                  <div>
                    <div className="font-medium">程序安装目录（模型与运行时下载位置）</div>
                    <div className="font-mono text-xs text-slate-400">{assets.installDir}</div>
                  </div>
                  <button
                    onClick={() => void api.revealPath(assets.installDir)}
                    className="rounded border border-slate-300 px-3 py-1 text-xs hover:bg-slate-100 dark:border-slate-700"
                  >
                    打开
                  </button>
                </div>
              )}

              <div className="text-sm">
                <label className="font-medium">新仓库默认存储位置</label>
                <select
                  value={cfg.repo_defaults.new_repo_storage}
                  onChange={(e) =>
                    setCfg({
                      ...cfg,
                      repo_defaults: { ...cfg.repo_defaults, new_repo_storage: e.target.value },
                    })
                  }
                  className="mt-1.5 block w-full rounded border border-slate-300 bg-transparent px-3 py-1.5 text-sm dark:border-slate-700 dark:bg-slate-900"
                >
                  <option value="local">本地目录（~/.contexta/repos/）</option>
                  <option value="in_repo">仓库内（.contexta/）</option>
                </select>
              </div>

              <div className="text-sm">
                <label className="font-medium">外观主题</label>
                <select
                  value={cfg.ui.theme}
                  onChange={(e) => {
                    const next = e.target.value;
                    setCfg({ ...cfg, ui: { ...cfg.ui, theme: next } });
                    applyTheme(next);
                  }}
                  className="mt-1.5 block w-full rounded border border-slate-300 bg-transparent px-3 py-1.5 text-sm dark:border-slate-700 dark:bg-slate-900"
                >
                  <option value="system">跟随系统</option>
                  <option value="light">浅色</option>
                  <option value="dark">深色</option>
                </select>
              </div>
            </div>
          )}

          {tab === 'llm' && cfg && (
            <div className="space-y-4">
              {assets && (
                <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
                  <div className="flex items-start justify-between gap-4">
                    <div className="space-y-1.5 text-xs">
                      <div className="text-sm font-semibold">组件安装状态</div>
                      <div className="flex flex-wrap gap-2">
                        <span
                          className={clsx(
                            'rounded px-2 py-0.5 font-medium',
                            assets.llamaInstalled
                              ? 'bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300'
                              : 'bg-amber-100 text-amber-800 dark:bg-amber-950 dark:text-amber-300',
                          )}
                        >
                          {assets.recommendedLlamaLabel || 'llama.cpp'}：{assets.llamaInstalled ? '已安装' : '未安装'}
                        </span>
                        <span
                          className={clsx(
                            'rounded px-2 py-0.5 font-medium',
                            assets.modelInstalled
                              ? 'bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300'
                              : 'bg-amber-100 text-amber-800 dark:bg-amber-950 dark:text-amber-300',
                          )}
                        >
                          MiniCPM5-2B：{assets.modelInstalled ? '已安装' : '未安装'}
                        </span>
                      </div>
                      <div className="font-mono text-[11px] text-slate-400">
                        安装目录：{assets.installDir}
                      </div>
                    </div>

                    {!assets.ready && (
                      <div className="flex shrink-0 gap-2">
                        {isDownloading ? (
                          <button
                            onClick={() => void api.cancelDownload()}
                            className="rounded border border-slate-300 px-3 py-1.5 text-xs hover:bg-slate-100 dark:border-slate-700"
                          >
                            取消下载
                          </button>
                        ) : (
                          <>
                            {assets.modelFoundElsewhere && !assets.modelInstalled && (
                              <button
                                disabled={dlBusy}
                                onClick={async () => {
                                  setLlmErr(null);
                                  await api.importModelFile(assets.modelFoundElsewhere!);
                                  await refreshAssets();
                                }}
                                className="rounded border border-emerald-400 px-3 py-1.5 text-xs font-medium text-emerald-700 hover:bg-emerald-50 dark:border-emerald-700 dark:text-emerald-300"
                              >
                                导入已有模型
                              </button>
                            )}
                            <button
                              disabled={dlBusy}
                              onClick={async () => {
                                setLlmErr(null);
                                setDlBusy(true);
                                try {
                                  await api.downloadLocalAssets();
                                  await refreshAssets();
                                  setDownload(null);
                                } catch (e) {
                                  setLlmErr(
                                    typeof e === 'object' && e && 'message' in e
                                      ? String((e as { message: string }).message)
                                      : String(e),
                                  );
                                } finally {
                                  setDlBusy(false);
                                }
                              }}
                              className="rounded bg-blue-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700 disabled:opacity-50"
                            >
                              一键下载并启动
                            </button>
                          </>
                        )}
                      </div>
                    )}
                  </div>

                  {isDownloading && download && (
                    <div className="space-y-1 pt-1 text-xs">
                      <div className="flex justify-between">
                        <span>{download.label}</span>
                        <span className="font-mono text-slate-400">
                          {download.status === 'extracting'
                            ? '解压中...'
                            : download.total > 0
                              ? `${formatMb(download.received)} / ${formatMb(download.total)} (${download.percent}%)`
                              : formatMb(download.received)}
                        </span>
                      </div>
                      <div className="h-2 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-slate-800">
                        <div
                          className="h-full bg-blue-600 transition-all duration-200"
                          style={{
                            width: `${download.status === 'extracting' ? 100 : download.percent}%`,
                          }}
                        />
                      </div>
                    </div>
                  )}
                </div>
              )}

              <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
                <div className="flex items-center justify-between">
                  <div>
                    <div className="text-sm font-semibold">
                      运行状态：
                      <span className="ml-1 font-normal">{llmStatus.state}</span>
                    </div>
                    {llmStatus.version && (
                      <div className="text-xs text-slate-400">版本：{llmStatus.version}</div>
                    )}
                    {llmStatus.baseUrl && (
                      <div className="font-mono text-xs text-slate-400">{llmStatus.baseUrl}</div>
                    )}
                    {(llmStatus.message || llmErr) && (
                      <div className="mt-1 text-xs text-red-600 dark:text-red-400">
                        {llmErr || llmStatus.message}
                      </div>
                    )}
                  </div>
                  <div className="flex gap-2">
                    <button
                      onClick={async () => {
                        setLlmErr(null);
                        try {
                          await api.saveConfig(cfg);
                          await api.llmStart();
                        } catch (e) {
                          setLlmErr(
                            typeof e === 'object' && e && 'message' in e
                              ? String((e as { message: string }).message)
                              : String(e),
                          );
                        }
                      }}
                      className="rounded bg-emerald-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-emerald-700"
                    >
                      启动
                    </button>
                    <button
                      onClick={() => void api.llmStop()}
                      className="rounded border border-slate-300 px-3 py-1.5 text-xs hover:bg-slate-100 dark:border-slate-700"
                    >
                      停止
                    </button>
                  </div>
                </div>

                <div className="grid grid-cols-2 gap-3 text-xs pt-2">
                  <label className="flex items-center gap-2">
                    <input
                      type="checkbox"
                      checked={cfg.llm.enabled}
                      onChange={(e) => setCfg({ ...cfg, llm: { ...cfg.llm, enabled: e.target.checked } })}
                    />
                    <span>启用本地小模型</span>
                  </label>
                  <label className="flex items-center gap-2">
                    <input
                      type="checkbox"
                      checked={cfg.llm.auto_start}
                      onChange={(e) => setCfg({ ...cfg, llm: { ...cfg.llm, auto_start: e.target.checked } })}
                    />
                    <span>随应用自动启动</span>
                  </label>
                </div>

                <div className="grid grid-cols-4 gap-3 text-xs">
                  <label className="space-y-1">
                    <span className="text-slate-500">端口 (0=自动)</span>
                    <input
                      type="number"
                      value={cfg.llm.port}
                      onChange={(e) => setCfg({ ...cfg, llm: { ...cfg.llm, port: Number(e.target.value) } })}
                      className="w-full rounded border border-slate-300 bg-transparent px-2 py-1 dark:border-slate-700"
                    />
                  </label>
                  <label className="space-y-1">
                    <span className="text-slate-500">上下文 ctx_size</span>
                    <input
                      type="number"
                      value={cfg.llm.ctx_size}
                      onChange={(e) => setCfg({ ...cfg, llm: { ...cfg.llm, ctx_size: Number(e.target.value) } })}
                      className="w-full rounded border border-slate-300 bg-transparent px-2 py-1 dark:border-slate-700"
                    />
                  </label>
                  <label className="space-y-1">
                    <span className="text-slate-500">GPU 层数 -ngl</span>
                    <input
                      type="number"
                      value={cfg.llm.gpu_layers}
                      onChange={(e) => setCfg({ ...cfg, llm: { ...cfg.llm, gpu_layers: Number(e.target.value) } })}
                      className="w-full rounded border border-slate-300 bg-transparent px-2 py-1 dark:border-slate-700"
                    />
                  </label>
                  <label className="space-y-1">
                    <span className="text-slate-500">线程数 (0=自动)</span>
                    <input
                      type="number"
                      value={cfg.llm.threads}
                      onChange={(e) => setCfg({ ...cfg, llm: { ...cfg.llm, threads: Number(e.target.value) } })}
                      className="w-full rounded border border-slate-300 bg-transparent px-2 py-1 dark:border-slate-700"
                    />
                  </label>
                </div>

                <div className="pt-2 border-t border-slate-200 dark:border-slate-800">
                  <button
                    onClick={() => setShowAdvancedPaths((v) => !v)}
                    className="text-xs text-slate-500 hover:text-slate-700 dark:text-slate-400"
                  >
                    {showAdvancedPaths ? '▼ 收起自定义路径' : '▶ 高级：自定义路径（留空使用安装目录）'}
                  </button>
                  {showAdvancedPaths && (
                    <div className="mt-3 space-y-3 text-xs">
                      <p className="text-[11px] text-slate-400">
                        留空时会自动使用程序安装目录下的默认组件；只有你想改用其他位置的文件时才需要填写。
                      </p>
                      <div className="space-y-1">
                        <label className="font-medium">自定义 llama-server.exe 路径</label>
                        <div className="flex gap-2">
                          <input
                            value={cfg.llm.llama_server_path}
                            placeholder={
                              assets ? `留空使用默认：${assets.llamaPath}` : '留空使用安装目录默认路径'
                            }
                            onChange={(e) =>
                              setCfg({ ...cfg, llm: { ...cfg.llm, llama_server_path: e.target.value } })
                            }
                            className="flex-1 rounded border border-slate-300 bg-transparent px-2.5 py-1.5 font-mono dark:border-slate-700"
                          />
                          {cfg.llm.llama_server_path && (
                            <button
                              onClick={() =>
                                setCfg({ ...cfg, llm: { ...cfg.llm, llama_server_path: '' } })
                              }
                              className="rounded border border-slate-300 px-2.5 py-1.5 hover:bg-slate-100 dark:border-slate-700"
                            >
                              清除
                            </button>
                          )}
                          <button
                            onClick={async () => {
                              const p = await pickFile('选择 llama-server.exe', [
                                { name: 'Executable', extensions: ['exe'] },
                              ]);
                              if (p) setCfg({ ...cfg, llm: { ...cfg.llm, llama_server_path: p } });
                            }}
                            className="rounded border border-slate-300 px-3 py-1.5 hover:bg-slate-100 dark:border-slate-700"
                          >
                            浏览…
                          </button>
                        </div>
                      </div>
                      <div className="space-y-1">
                        <label className="font-medium">自定义模型（.gguf）路径</label>
                        <div className="flex gap-2">
                          <input
                            value={cfg.llm.model_path}
                            placeholder={
                              assets ? `留空使用默认：${assets.modelPath}` : '留空使用安装目录默认路径'
                            }
                            onChange={(e) =>
                              setCfg({ ...cfg, llm: { ...cfg.llm, model_path: e.target.value } })
                            }
                            className="flex-1 rounded border border-slate-300 bg-transparent px-2.5 py-1.5 font-mono dark:border-slate-700"
                          />
                          {cfg.llm.model_path && (
                            <button
                              onClick={() => setCfg({ ...cfg, llm: { ...cfg.llm, model_path: '' } })}
                              className="rounded border border-slate-300 px-2.5 py-1.5 hover:bg-slate-100 dark:border-slate-700"
                            >
                              清除
                            </button>
                          )}
                          <button
                            onClick={async () => {
                              const p = await pickFile('选择 GGUF 模型', [
                                { name: 'GGUF Model', extensions: ['gguf'] },
                              ]);
                              if (p) setCfg({ ...cfg, llm: { ...cfg.llm, model_path: p } });
                            }}
                            className="rounded border border-slate-300 px-3 py-1.5 hover:bg-slate-100 dark:border-slate-700"
                          >
                            浏览…
                          </button>
                        </div>
                      </div>
                    </div>
                  )}
                </div>
              </div>

              <div className="space-y-3 rounded-lg border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
                <h2 className="text-sm font-semibold">接口测试</h2>
                <div className="flex gap-2">
                  <input
                    value={testPrompt}
                    onChange={(e) => setTestPrompt(e.target.value)}
                    className="flex-1 rounded border border-slate-300 bg-transparent px-3 py-1.5 text-xs dark:border-slate-700"
                  />
                  <button
                    disabled={testBusy}
                    onClick={async () => {
                      setTestBusy(true);
                      setTestReply('');
                      setLlmErr(null);
                      try {
                        const r = await api.llmTest(testPrompt);
                        setTestReply(r);
                      } catch (e) {
                        setLlmErr(
                          typeof e === 'object' && e && 'message' in e
                            ? String((e as { message: string }).message)
                            : String(e),
                        );
                      } finally {
                        setTestBusy(false);
                      }
                    }}
                    className="rounded bg-blue-600 px-3 py-1.5 text-xs text-white hover:bg-blue-700 disabled:opacity-50"
                  >
                    {testBusy ? '请求中…' : '发送测试'}
                  </button>
                </div>
                {testReply && (
                  <div className="rounded bg-slate-50 p-3 text-xs whitespace-pre-wrap dark:bg-slate-800">
                    {testReply}
                  </div>
                )}
              </div>
            </div>
          )}

          {tab === 'mcp' && snippets && info && (
            <div className="space-y-4">
              <div className="rounded-lg border border-slate-200 bg-white p-4 space-y-2 text-xs dark:border-slate-800 dark:bg-slate-900">
                <div className="flex items-center gap-2">
                  <span
                    className={clsx(
                      'inline-block h-2 w-2 rounded-full',
                      mcpStatus?.running ? 'bg-emerald-500' : 'bg-red-500',
                    )}
                  />
                  <span className="font-semibold">
                    内置 HTTP MCP 服务：{mcpStatus?.running ? '运行中（随 App 自动启动）' : '未运行'}
                  </span>
                </div>
                {mcpStatus?.url && (
                  <div className="font-mono text-slate-500">{mcpStatus.url}</div>
                )}
                {mcpStatus?.message && (
                  <div className="text-red-600 dark:text-red-400">{mcpStatus.message}</div>
                )}
                <div className="pt-1 text-slate-400">
                  stdio 独立进程路径：<span className="font-mono break-all">{info.mcpPath}</span>
                </div>
              </div>
              <SnippetBox title="HTTP MCP 端点（App 运行时可用）" code={snippets.httpUrl} copied={copiedKey === 'http'} onCopy={() => copy('http', snippets.httpUrl)} />
              <SnippetBox title="Claude Code (stdio)" code={snippets.claudeCode} copied={copiedKey === 'cc'} onCopy={() => copy('cc', snippets.claudeCode)} />
              <SnippetBox title="Codex (~/.codex/config.toml)" code={snippets.codex} copied={copiedKey === 'cx'} onCopy={() => copy('cx', snippets.codex)} />
              <SnippetBox title="Cursor / Antigravity / JSON 配置" code={snippets.json} copied={copiedKey === 'json'} onCopy={() => copy('json', snippets.json)} />
              <SnippetBox title="Agent 行为规则（粘贴到 AGENTS.md / CLAUDE.md）" code={snippets.agentRules} copied={copiedKey === 'rules'} onCopy={() => copy('rules', snippets.agentRules)} />
            </div>
          )}
        </div>
      </main>
    </div>
  );
}

function SnippetBox({ title, code, copied, onCopy }: { title: string; code: string; copied: boolean; onCopy: () => void }) {
  return (
    <div className="rounded-lg border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
      <div className="mb-2 flex items-center justify-between">
        <span className="text-xs font-semibold">{title}</span>
        <button
          onClick={onCopy}
          className="rounded border border-slate-300 px-2.5 py-0.5 text-[11px] hover:bg-slate-100 dark:border-slate-700"
        >
          {copied ? '已复制!' : '复制'}
        </button>
      </div>
      <pre className="overflow-x-auto rounded bg-slate-950 p-3 font-mono text-[11px] text-slate-200 whitespace-pre-wrap">
        {code}
      </pre>
    </div>
  );
}

export function applyTheme(theme: string) {
  const root = document.documentElement;
  if (theme === 'dark') {
    root.classList.add('dark');
  } else if (theme === 'light') {
    root.classList.remove('dark');
  } else {
    const prefersDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
    root.classList.toggle('dark', prefersDark);
  }
}
