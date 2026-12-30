import { useCallback, useEffect, useState } from 'react';
import { useNavigate } from 'react-router';
import { listen } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import clsx from 'clsx';
import { api } from '../lib/api';
import { t } from '../lib/i18n';
import { applyUiPreferences, FONT_OPTIONS } from '../lib/theme';
import type {
  AppInfo,
  Config,
  IndexProgress,
  IndexStatus,
  McpServerStatus,
  McpSnippets,
} from '../lib/types';
import { useLlmStore } from '../store/llm';
import { useUiStore } from '../store/ui';
import { ArrowLeftIcon, EyeIcon, EyeSlashIcon } from '@heroicons/react/24/outline';
import { ToggleSwitch } from '../components/ui/ToggleSwitch';
import { TitleBar } from '../components/TitleBar';

export { applyUiPreferences as applyTheme };

function formatMb(bytes: number): string {
  return `${(bytes / 1024 / 1024).toFixed(0)} MB`;
}

export function SettingsPage() {
  const navigate = useNavigate();
  const { config: storeConfig, updateConfig } = useUiStore();
  const {
    status: llmStatus,
    assets,
    download,
    refresh: refreshLlm,
    refreshAssets,
    setDownload,
  } = useLlmStore();

  const [info, setInfo] = useState<AppInfo | null>(null);
  const [cfg, setCfg] = useState<Config | null>(storeConfig);
  const [snippets, setSnippets] = useState<McpSnippets | null>(null);
  const [mcpStatus, setMcpStatus] = useState<McpServerStatus | null>(null);
  const [indexStatus, setIndexStatus] = useState<IndexStatus | null>(null);
  const [indexProgress, setIndexProgress] = useState<Record<string, IndexProgress>>({});
  const [indexBusy, setIndexBusy] = useState(false);
  const [mcpPortInput, setMcpPortInput] = useState('47315');
  const [llmPortInput, setLlmPortInput] = useState('0');
  const [remoteBaseUrlInput, setRemoteBaseUrlInput] = useState('');
  const [remoteApiKeyInput, setRemoteApiKeyInput] = useState('');
  const [remoteModelInput, setRemoteModelInput] = useState('');
  const [visionBaseUrlInput, setVisionBaseUrlInput] = useState('');
  const [visionApiKeyInput, setVisionApiKeyInput] = useState('');
  const [visionModelInput, setVisionModelInput] = useState('');
  const [mmprojPathInput, setMmprojPathInput] = useState('');
  const [blenderPathInput, setBlenderPathInput] = useState('');
  const [showApiKey, setShowApiKey] = useState(false);
  const [mcpBusy, setMcpBusy] = useState(false);
  const [dlBusy, setDlBusy] = useState(false);
  const [testBusy, setTestBusy] = useState(false);
  const [testReply, setTestReply] = useState('');
  const [llmErr, setLlmErr] = useState<string | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const tr = t(cfg?.ui.language);

  useEffect(() => {
    void api.getAppInfo().then(setInfo);
    void api.getConfig().then((c) => {
      const cleanLlama = c.llm.llama_server_path.includes('.contexta\\bin\\llama')
        ? ''
        : c.llm.llama_server_path;
      const cleanModel = c.llm.model_path.includes('.contexta\\models\\')
        ? ''
        : c.llm.model_path;
      const normalized: Config = {
        ...c,
        mcp: c.mcp ?? { http_port: 47315 },
        ui: {
          ...c.ui,
          window_color: c.ui.window_color ?? '',
          font_family: c.ui.font_family ?? 'Microsoft YaHei UI',
          font_size: c.ui.font_size ?? 15,
        },
        llm: {
          ...c.llm,
          provider: c.llm.provider === 'cloud' ? 'cloud' : 'local',
          llama_server_path: cleanLlama,
          model_path: cleanModel,
          remote_base_url: c.llm.remote_base_url ?? '',
          remote_api_key: c.llm.remote_api_key ?? '',
          remote_model: c.llm.remote_model ?? '',
        },
      };
      setCfg(normalized);
      setMcpPortInput(String(normalized.mcp?.http_port ?? 47315));
      setLlmPortInput(String(normalized.llm.port ?? 0));
      setRemoteBaseUrlInput(normalized.llm.remote_base_url ?? '');
      setRemoteApiKeyInput(normalized.llm.remote_api_key ?? '');
      setRemoteModelInput(normalized.llm.remote_model ?? '');
      setVisionBaseUrlInput(normalized.llm.vision_base_url ?? '');
      setVisionApiKeyInput(normalized.llm.vision_api_key ?? '');
      setVisionModelInput(normalized.llm.vision_model ?? '');
      setMmprojPathInput(normalized.llm.mmproj_path ?? '');
      setBlenderPathInput(normalized.llm.blender_path ?? '');
      applyUiPreferences(normalized.ui);
    });
    void api.getMcpSnippets().then(setSnippets);
    void api.mcpServerStatus().then(setMcpStatus);
    void api.indexStatus().then(setIndexStatus);
    void refreshLlm();
    void refreshAssets();

    let unlistenMcp: (() => void) | undefined;
    let unlistenIdxProg: (() => void) | undefined;
    let unlistenIdxReady: (() => void) | undefined;
    void listen<McpServerStatus>('mcp://status', (e) => {
      setMcpStatus(e.payload);
    }).then((fn) => {
      unlistenMcp = fn;
    });
    void listen<IndexProgress>('index://progress', (e) => {
      setIndexProgress((prev) => ({ ...prev, [e.payload.repoId]: e.payload }));
    }).then((fn) => {
      unlistenIdxProg = fn;
    });
    void listen<{ repoId: string }>('index://ready', (e) => {
      setIndexProgress((prev) => {
        const next = { ...prev };
        delete next[e.payload.repoId];
        return next;
      });
      void api.indexStatus().then(setIndexStatus);
      setIndexBusy(false);
    }).then((fn) => {
      unlistenIdxReady = fn;
    });
    return () => {
      unlistenMcp?.();
      unlistenIdxProg?.();
      unlistenIdxReady?.();
    };
  }, [refreshLlm, refreshAssets]);

  const commitConfig = useCallback(
    async (next: Config) => {
      setCfg(next);
      await updateConfig(next);
    },
    [updateConfig],
  );

  // Escape returns home cleanly
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') navigate('/');
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [navigate]);

  const copy = (key: string, text: string) => {
    void navigator.clipboard.writeText(text);
    setCopiedKey(key);
    setTimeout(() => setCopiedKey(null), 1200);
  };

  const handleToggleMcp = async () => {
    if (mcpBusy || !cfg) return;
    setMcpBusy(true);
    try {
      if (mcpStatus?.running) {
        await api.mcpServerStop();
      } else {
        const parsed = Math.max(1024, Math.min(65535, Number(mcpPortInput) || 47315));
        const next: Config = { ...cfg, mcp: { http_port: parsed } };
        await commitConfig(next);
        await api.mcpServerStart();
        setSnippets(await api.getMcpSnippets());
      }
    } finally {
      setMcpBusy(false);
    }
  };

  const handleMcpPortBlur = async () => {
    if (!cfg) return;
    const parsed = Math.max(1024, Math.min(65535, Number(mcpPortInput) || 47315));
    setMcpPortInput(String(parsed));
    if (parsed === (cfg.mcp?.http_port ?? 47315)) return;
    const next: Config = { ...cfg, mcp: { http_port: parsed } };
    await commitConfig(next);
    if (mcpStatus?.running) {
      setMcpBusy(true);
      try {
        await api.mcpServerStop();
        await api.mcpServerStart();
      } finally {
        setMcpBusy(false);
      }
    }
    setSnippets(await api.getMcpSnippets());
  };

  const handleLlmPortBlur = async () => {
    if (!cfg) return;
    const raw = Number(llmPortInput);
    const parsed = Number.isFinite(raw) && raw >= 0 && raw <= 65535 ? Math.floor(raw) : 0;
    setLlmPortInput(String(parsed));
    if (parsed === cfg.llm.port) return;
    await commitConfig({ ...cfg, llm: { ...cfg.llm, port: parsed } });
  };

  const commitCloudFields = async (overrides?: Partial<Config['llm']>) => {
    if (!cfg) return cfg;
    const base = remoteBaseUrlInput.trim();
    const key = remoteApiKeyInput.trim();
    const model = remoteModelInput.trim();
    const next: Config = {
      ...cfg,
      llm: {
        ...cfg.llm,
        remote_base_url: base,
        remote_api_key: key,
        remote_model: model,
        ...overrides,
      },
    };
    const changed =
      base !== (cfg.llm.remote_base_url ?? '') ||
      key !== (cfg.llm.remote_api_key ?? '') ||
      model !== (cfg.llm.remote_model ?? '') ||
      Boolean(overrides);
    if (changed) {
      await commitConfig(next);
    }
    return next;
  };

  const commitExploreFields = async (overrides?: Partial<Config['llm']>) => {
    if (!cfg) return;
    const next: Config = {
      ...cfg,
      llm: {
        ...cfg.llm,
        vision_base_url: visionBaseUrlInput.trim(),
        vision_api_key: visionApiKeyInput.trim(),
        vision_model: visionModelInput.trim(),
        mmproj_path: mmprojPathInput.trim(),
        blender_path: blenderPathInput.trim(),
        ...overrides,
      },
    };
    await commitConfig(next);
  };

  const handlePickBlenderExe = async () => {
    const picked = await open({
      multiple: false,
      directory: false,
      title: 'blender.exe',
      filters: [{ name: 'Blender', extensions: ['exe'] }],
    });
    if (typeof picked !== 'string') return;
    setBlenderPathInput(picked);
    await commitExploreFields({ blender_path: picked });
  };

  const handlePickMmproj = async () => {
    const picked = await open({
      multiple: false,
      directory: false,
      title: 'mmproj GGUF',
      filters: [{ name: 'GGUF', extensions: ['gguf'] }],
    });
    if (typeof picked !== 'string') return;
    setMmprojPathInput(picked);
    await commitExploreFields({ mmproj_path: picked });
  };

  const handleSwitchLlmProvider = async (provider: 'local' | 'cloud') => {
    if (!cfg || (cfg.llm.provider ?? 'local') === provider) return;
    setLlmErr(null);
    setTestReply('');
    await commitCloudFields({ provider });
    await refreshLlm();
  };

  const handleToggleCloudLlm = async () => {
    if (!cfg) return;
    setLlmErr(null);
    const nextEnabled = !cfg.llm.enabled;
    await commitCloudFields({ provider: 'cloud', enabled: nextEnabled });
    await refreshLlm();
  };

  const handleDownloadAssets = async () => {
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
  };

  const handlePickLocalModel = async () => {
    if (!cfg) return;
    const picked = await open({
      multiple: false,
      directory: false,
      title: '选择 GGUF 模型文件',
      filters: [{ name: 'GGUF Model', extensions: ['gguf'] }],
    });
    if (typeof picked !== 'string') return;
    await commitConfig({ ...cfg, llm: { ...cfg.llm, model_path: picked } });
    await refreshAssets();
  };

  const handleToggleLlm = async () => {
    setLlmErr(null);
    try {
      if (llmStatus.state === 'ready' || llmStatus.state === 'starting') {
        await api.llmStop();
      } else {
        await api.llmStart();
      }
    } catch (e) {
      setLlmErr(
        typeof e === 'object' && e && 'message' in e
          ? String((e as { message: string }).message)
          : String(e),
      );
    }
  };

  const handleTestLlm = async () => {
    setTestBusy(true);
    setTestReply('');
    setLlmErr(null);
    try {
      if (cfg?.llm.provider === 'cloud') {
        await commitCloudFields();
      }
      const reply = await api.llmTest('你好，请用一句话介绍你自己');
      setTestReply(reply);
    } catch (e) {
      setLlmErr(
        typeof e === 'object' && e && 'message' in e
          ? String((e as { message: string }).message)
          : String(e),
      );
    } finally {
      setTestBusy(false);
    }
  };

  const isDownloading =
    download?.status === 'downloading' || download?.status === 'extracting';
  const downloadingLlama = isDownloading && download?.component === 'llama';
  const downloadingModel =
    isDownloading && (download?.component === 'model' || download?.component !== 'llama');

  const isWarmPreset =
    cfg?.ui.theme === 'light' &&
    (cfg?.ui.window_color ?? '').toUpperCase() === '#F6F3EE';
  const isLightPreset =
    cfg?.ui.theme === 'light' && !(cfg?.ui.window_color ?? '').trim();
  const isDarkPreset = cfg?.ui.theme === 'dark';

  const currentPort = cfg?.mcp?.http_port ?? 47315;
  const httpUrl = snippets?.httpUrl ?? `http://127.0.0.1:${currentPort}/mcp`;

  return (
    <div className="ctx-window-surface flex h-screen w-screen flex-col overflow-hidden text-zinc-900 dark:text-slate-100">
      <TitleBar
        left={
          <button
            type="button"
            onClick={() => navigate('/')}
            className="flex items-center gap-1.5 rounded-full border border-[#E4E7EC] bg-white px-3 py-1.5 text-xs font-medium text-zinc-700 shadow-[0_1px_2px_rgba(15,23,42,0.04)] transition-colors hover:border-slate-300 hover:bg-slate-50 active:scale-95 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
          >
            <ArrowLeftIcon className="h-3.5 w-3.5" strokeWidth={2} aria-hidden="true" />
            <span>{tr.backHome}</span>
          </button>
        }
      />

      <main className="flex-1 overflow-y-auto px-10 pb-6 pt-5">
        {cfg && (
          <div className="mx-auto w-full max-w-[740px] space-y-4">
            {/* Group 1: Appearance & Language */}
            <section className="space-y-1.5">
              <div className="px-1 text-xs font-bold text-[#8B929E] dark:text-slate-400">
                {tr.groupAppearance}
              </div>
              <div className="divide-y divide-[#F0F2F5] overflow-hidden rounded-[12px] border border-[#E4E7EC] bg-white shadow-[0_2px_6px_rgba(15,23,42,0.025)] dark:divide-slate-800 dark:border-slate-700 dark:bg-slate-900">
                {/* Theme & window color */}
                <div className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
                  <span className="text-[13px] font-medium">{tr.windowColorTheme}</span>
                  <div className="flex flex-wrap items-center gap-2">
                    <button
                      type="button"
                      onClick={() =>
                        void commitConfig({
                          ...cfg,
                          ui: { ...cfg.ui, theme: 'light', window_color: '' },
                        })
                      }
                      className={clsx(
                        'flex items-center gap-1.5 rounded-full border py-1 pl-1.5 pr-3 text-xs transition-colors',
                        isLightPreset
                          ? 'border-[#BFDBFE] bg-[#EFF6FF] font-bold text-zinc-900'
                          : 'border-transparent bg-[#F4F6F9] text-zinc-600 hover:bg-slate-200 dark:bg-slate-800 dark:text-slate-300',
                      )}
                    >
                      <span
                        className={clsx(
                          'h-4 w-4 rounded-full bg-[#F8F9FB]',
                          isLightPreset ? 'ring-2 ring-blue-600' : 'border border-slate-300',
                        )}
                      />
                      {tr.themeLight}
                    </button>

                    <button
                      type="button"
                      onClick={() =>
                        void commitConfig({
                          ...cfg,
                          ui: { ...cfg.ui, theme: 'dark', window_color: '' },
                        })
                      }
                      className={clsx(
                        'flex items-center gap-1.5 rounded-full border py-1 pl-1.5 pr-3 text-xs transition-colors',
                        isDarkPreset
                          ? 'border-[#BFDBFE] bg-[#EFF6FF] font-bold text-zinc-900 dark:border-blue-800 dark:bg-blue-950/60 dark:text-slate-100'
                          : 'border-transparent bg-[#F4F6F9] text-zinc-600 hover:bg-slate-200 dark:bg-slate-800 dark:text-slate-300',
                      )}
                    >
                      <span
                        className={clsx(
                          'h-4 w-4 rounded-full bg-[#1E222A]',
                          isDarkPreset ? 'ring-2 ring-blue-600' : 'border border-slate-500',
                        )}
                      />
                      {tr.themeDark}
                    </button>

                    <button
                      type="button"
                      onClick={() =>
                        void commitConfig({
                          ...cfg,
                          ui: { ...cfg.ui, theme: 'light', window_color: '#F6F3EE' },
                        })
                      }
                      className={clsx(
                        'flex items-center gap-1.5 rounded-full border py-1 pl-1.5 pr-3 text-xs transition-colors',
                        isWarmPreset
                          ? 'border-[#BFDBFE] bg-[#EFF6FF] font-bold text-zinc-900'
                          : 'border-transparent bg-[#F4F6F9] text-zinc-600 hover:bg-slate-200 dark:bg-slate-800 dark:text-slate-300',
                      )}
                    >
                      <span
                        className={clsx(
                          'h-4 w-4 rounded-full bg-[#F3EFE6]',
                          isWarmPreset ? 'ring-2 ring-blue-600' : 'border border-[#D6CFC2]',
                        )}
                      />
                      {tr.themeWarm}
                    </button>

                    <label className="flex cursor-pointer items-center gap-1.5 rounded-full bg-[#F4F6F9] px-2.5 py-1 text-xs text-zinc-600 hover:bg-slate-200 dark:bg-slate-800 dark:text-slate-300">
                      <input
                        type="color"
                        value={cfg.ui.window_color || '#F8F9FB'}
                        onChange={(e) =>
                          void commitConfig({
                            ...cfg,
                            ui: {
                              ...cfg.ui,
                              theme: 'light',
                              window_color: e.target.value,
                            },
                          })
                        }
                        className="h-3.5 w-3.5 cursor-pointer rounded-full border-0 bg-transparent p-0"
                      />
                      <span>{tr.themeCustom}</span>
                    </label>
                  </div>
                </div>

                {/* Font & Size */}
                <div className="flex items-center justify-between gap-3 px-5 py-3">
                  <span className="text-[13px] font-medium">{tr.fontLabel}</span>
                  <div className="flex items-center gap-2">
                    <select
                      value={cfg.ui.font_family ?? 'Microsoft YaHei UI'}
                      onChange={(e) =>
                        void commitConfig({
                          ...cfg,
                          ui: { ...cfg.ui, font_family: e.target.value },
                        })
                      }
                      className="rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-3 py-1.5 text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                    >
                      {FONT_OPTIONS.map((f) => (
                        <option key={f} value={f}>
                          {f}
                        </option>
                      ))}
                    </select>

                    <div className="flex items-center rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] font-mono text-xs dark:border-slate-700 dark:bg-slate-800">
                      <button
                        type="button"
                        onClick={() =>
                          void commitConfig({
                            ...cfg,
                            ui: {
                              ...cfg.ui,
                              font_size: Math.max(12, (cfg.ui.font_size ?? 15) - 1),
                            },
                          })
                        }
                        className="px-2.5 py-1.5 hover:bg-slate-200/70 dark:hover:bg-slate-700"
                      >
                        −
                      </button>
                      <span className="min-w-10 text-center">
                        {cfg.ui.font_size ?? 15}px
                      </span>
                      <button
                        type="button"
                        onClick={() =>
                          void commitConfig({
                            ...cfg,
                            ui: {
                              ...cfg.ui,
                              font_size: Math.min(22, (cfg.ui.font_size ?? 15) + 1),
                            },
                          })
                        }
                        className="px-2.5 py-1.5 hover:bg-slate-200/70 dark:hover:bg-slate-700"
                      >
                        +
                      </button>
                    </div>
                  </div>
                </div>

                {/* Language */}
                <div className="flex items-center justify-between gap-3 px-5 py-3">
                  <span className="text-[13px] font-medium">{tr.languageLabel}</span>
                  <select
                    value={cfg.ui.language}
                    onChange={(e) =>
                      void commitConfig({
                        ...cfg,
                        ui: { ...cfg.ui, language: e.target.value },
                      })
                    }
                    className="rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-3 py-1.5 text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                  >
                    <option value="zh-CN">简体中文</option>
                    <option value="en">English</option>
                  </select>
                </div>
              </div>
            </section>

            {/* Group 2: Services, Ports & Local Components (downloads fused inline!) */}
            <section className="space-y-1.5">
              <div className="px-1 text-xs font-bold text-[#8B929E] dark:text-slate-400">
                {tr.groupServices}
              </div>
              <div className="divide-y divide-[#F0F2F5] overflow-hidden rounded-[12px] border border-[#E4E7EC] bg-white shadow-[0_2px_6px_rgba(15,23,42,0.025)] dark:divide-slate-800 dark:border-slate-700 dark:bg-slate-900">
                {/* MCP HTTP Server */}
                <div className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
                  <div className="flex items-center gap-2.5">
                    <span
                      className={clsx(
                        'inline-block h-2 w-2 rounded-full',
                        mcpStatus?.running ? 'bg-emerald-500' : 'bg-slate-400',
                      )}
                    />
                    <div>
                      <div className="text-[13px] font-bold">{tr.mcpHttpService}</div>
                      <div className="text-[11px] text-[#8B929E] dark:text-slate-400">
                        {mcpStatus?.running ? tr.mcpRunning : mcpStatus?.message || tr.mcpStopped}
                      </div>
                    </div>
                  </div>
                  <div className="flex items-center gap-2.5">
                    <span className="text-xs text-slate-500">{tr.port}</span>
                    <input
                      value={mcpPortInput}
                      onChange={(e) => setMcpPortInput(e.target.value)}
                      onBlur={() => void handleMcpPortBlur()}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter') void handleMcpPortBlur();
                      }}
                      className="w-18 rounded-[7px] border border-[#D4D8DF] bg-[#F8F9FB] px-2.5 py-1 text-center font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                    />
                    <ToggleSwitch
                      checked={Boolean(mcpStatus?.running)}
                      disabled={mcpBusy}
                      onChange={() => void handleToggleMcp()}
                    />
                  </div>
                </div>

                {/* Model provider switcher: Local small model vs Cloud LLM */}
                <div className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
                  <div>
                    <div className="text-[13px] font-medium">{tr.llmProviderLabel}</div>
                    <div className="text-[11px] text-[#8B929E] dark:text-slate-400">
                      {tr.llmProviderHint}
                    </div>
                  </div>
                  <div className="inline-flex rounded-[8px] border border-[#E4E7EC] bg-[#F4F6F9] p-0.5 dark:border-slate-700 dark:bg-slate-800">
                    <button
                      type="button"
                      onClick={() => void handleSwitchLlmProvider('local')}
                      className={clsx(
                        'rounded-[6px] px-3 py-1 text-xs transition-colors',
                        (cfg.llm.provider ?? 'local') !== 'cloud'
                          ? 'bg-white font-semibold text-zinc-900 shadow-xs dark:bg-slate-700 dark:text-slate-100'
                          : 'text-zinc-600 hover:text-zinc-900 dark:text-slate-400 dark:hover:text-slate-200',
                      )}
                    >
                      {tr.llmProviderLocal}
                    </button>
                    <button
                      type="button"
                      onClick={() => void handleSwitchLlmProvider('cloud')}
                      className={clsx(
                        'rounded-[6px] px-3 py-1 text-xs transition-colors',
                        cfg.llm.provider === 'cloud'
                          ? 'bg-white font-semibold text-zinc-900 shadow-xs dark:bg-slate-700 dark:text-slate-100'
                          : 'text-zinc-600 hover:text-zinc-900 dark:text-slate-400 dark:hover:text-slate-200',
                      )}
                    >
                      {tr.llmProviderCloud}
                    </button>
                  </div>
                </div>

                {cfg.llm.provider === 'cloud' ? (
                  <div className="space-y-3 px-5 py-3.5">
                    <div className="flex flex-wrap items-center justify-between gap-3">
                      <div className="flex items-center gap-2.5">
                        <span
                          className={clsx(
                            'inline-block h-2 w-2 rounded-full',
                            cfg.llm.enabled && remoteBaseUrlInput.trim()
                              ? 'bg-emerald-500'
                              : llmStatus.state === 'error'
                                ? 'bg-red-500'
                                : 'bg-slate-400',
                          )}
                        />
                        <div>
                          <div className="text-[13px] font-bold">{tr.cloudLlmTitle}</div>
                          <div className="text-[11px] text-[#8B929E] dark:text-slate-400">
                            {!cfg.llm.enabled
                              ? tr.cloudLlmStopped
                              : remoteBaseUrlInput.trim()
                                ? `${tr.cloudLlmReady} · ${remoteBaseUrlInput.trim()}`
                                : tr.cloudLlmMissingUrl}
                          </div>
                        </div>
                      </div>

                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          disabled={testBusy || !remoteBaseUrlInput.trim()}
                          onClick={() => void handleTestLlm()}
                          className="rounded-[7px] border border-[#D4D8DF] bg-white px-3 py-1 text-xs text-zinc-800 hover:bg-slate-50 disabled:opacity-40 dark:border-slate-600 dark:bg-slate-800 dark:text-slate-200"
                        >
                          {testBusy ? '…' : tr.testConnection}
                        </button>
                        <ToggleSwitch
                          checked={cfg.llm.enabled}
                          onChange={() => void handleToggleCloudLlm()}
                        />
                      </div>
                    </div>

                    <div className="grid gap-2.5 sm:grid-cols-2">
                      <label className="space-y-1 sm:col-span-2">
                        <span className="block text-[11px] font-medium text-zinc-600 dark:text-slate-400">
                          {tr.cloudBaseUrl}
                        </span>
                        <input
                          type="text"
                          value={remoteBaseUrlInput}
                          onChange={(e) => setRemoteBaseUrlInput(e.target.value)}
                          onBlur={() => void commitCloudFields()}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter') void commitCloudFields();
                          }}
                          placeholder={tr.cloudBaseUrlPlaceholder}
                          className="w-full rounded-[7px] border border-[#D4D8DF] bg-[#F8F9FB] px-3 py-1.5 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                        />
                      </label>

                      <label className="space-y-1">
                        <span className="block text-[11px] font-medium text-zinc-600 dark:text-slate-400">
                          {tr.cloudApiKey}
                        </span>
                        <div className="relative">
                          <input
                            type={showApiKey ? 'text' : 'password'}
                            value={remoteApiKeyInput}
                            onChange={(e) => setRemoteApiKeyInput(e.target.value)}
                            onBlur={() => void commitCloudFields()}
                            onKeyDown={(e) => {
                              if (e.key === 'Enter') void commitCloudFields();
                            }}
                            placeholder={tr.cloudApiKeyPlaceholder}
                            className="w-full rounded-[7px] border border-[#D4D8DF] bg-[#F8F9FB] py-1.5 pl-3 pr-8 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                          />
                          <button
                            type="button"
                            onClick={() => setShowApiKey((v) => !v)}
                            title={showApiKey ? tr.hideSecret : tr.showSecret}
                            aria-label={showApiKey ? tr.hideSecret : tr.showSecret}
                            className="absolute right-2 top-1/2 -translate-y-1/2 text-slate-400 hover:text-zinc-700 dark:hover:text-slate-200"
                          >
                            {showApiKey ? (
                              <EyeSlashIcon className="h-3.5 w-3.5" />
                            ) : (
                              <EyeIcon className="h-3.5 w-3.5" />
                            )}
                          </button>
                        </div>
                      </label>

                      <label className="space-y-1">
                        <span className="block text-[11px] font-medium text-zinc-600 dark:text-slate-400">
                          {tr.cloudModel}
                        </span>
                        <input
                          type="text"
                          value={remoteModelInput}
                          onChange={(e) => setRemoteModelInput(e.target.value)}
                          onBlur={() => void commitCloudFields()}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter') void commitCloudFields();
                          }}
                          placeholder={tr.cloudModelPlaceholder}
                          className="w-full rounded-[7px] border border-[#D4D8DF] bg-[#F8F9FB] px-3 py-1.5 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                        />
                      </label>
                    </div>

                    {(llmErr || llmStatus.message) && (
                      <div className="rounded-lg bg-red-50 px-3 py-2 text-xs text-red-600 dark:bg-red-950/40 dark:text-red-300">
                        {llmErr || llmStatus.message}
                      </div>
                    )}
                    {testReply && (
                      <div className="rounded-lg bg-[#F4F6F9] px-3 py-2 text-xs text-zinc-700 dark:bg-slate-800 dark:text-slate-300">
                        {testReply}
                      </div>
                    )}
                  </div>
                ) : (
                  <>
                    {/* llama.cpp component row (fused download / progress / installed) */}
                {downloadingLlama && download ? (
                  <div className="space-y-2 bg-[#F0F7FF] px-5 py-3.5 dark:bg-blue-950/40">
                    <div className="flex items-center justify-between gap-3 text-xs">
                      <div className="flex items-center gap-2.5">
                        <span className="inline-block h-2 w-2 animate-pulse rounded-full bg-blue-600" />
                        <span className="font-bold text-[#1E3A8A] dark:text-blue-200">
                          {download.label} ·{' '}
                          {download.status === 'extracting'
                            ? tr.modelExtracting
                            : `${tr.modelDownloading} ${download.percent}%`}
                        </span>
                      </div>
                      <div className="flex items-center gap-3">
                        <span className="font-mono text-[11px] text-blue-600 dark:text-blue-300">
                          {download.total > 0
                            ? `${formatMb(download.received)} / ${formatMb(download.total)}`
                            : formatMb(download.received)}
                        </span>
                        <button
                          type="button"
                          onClick={() => void api.cancelDownload()}
                          className="text-xs text-slate-600 hover:text-zinc-900 dark:text-slate-300"
                        >
                          {tr.cancel}
                        </button>
                      </div>
                    </div>
                    <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#DBEAFE] dark:bg-blue-900">
                      <div
                        className="h-full rounded-full bg-blue-600 transition-all duration-200"
                        style={{
                          width: `${download.status === 'extracting' ? 100 : download.percent}%`,
                        }}
                      />
                    </div>
                  </div>
                ) : (
                  <div className="flex flex-wrap items-center justify-between gap-3 px-5 py-3.5">
                    <div className="flex items-center gap-2.5">
                      <span
                        className={clsx(
                          'inline-block h-2 w-2 rounded-full',
                          assets?.llamaInstalled ? 'bg-emerald-500' : 'bg-slate-400',
                        )}
                      />
                      <div>
                        <div className="text-[13px] font-bold">
                          {assets?.recommendedLlamaLabel || 'llama.cpp'}
                        </div>
                        <div className="text-[11px] text-[#8B929E] dark:text-slate-400">
                          {assets?.llamaInstalled
                            ? llmStatus.version || tr.modelInstalled
                            : tr.modelNotInstalled}
                        </div>
                      </div>
                    </div>

                    {assets?.llamaInstalled ? (
                      <span className="rounded-full bg-[#ECFDF5] px-2.5 py-1 text-[11px] font-bold text-[#047857] dark:bg-emerald-950/60 dark:text-emerald-300">
                        {tr.modelInstalled}
                      </span>
                    ) : (
                      <button
                        type="button"
                        disabled={dlBusy || isDownloading}
                        onClick={() => void handleDownloadAssets()}
                        className="rounded-[7px] bg-blue-600 px-3.5 py-1.5 text-xs font-bold text-white hover:bg-blue-700 disabled:opacity-50"
                      >
                        {tr.download}
                      </button>
                    )}
                  </div>
                )}

                {/* MiniCPM5-2B model row (fused download / progress / ready + test) */}
                {downloadingModel && download ? (
                  <div className="space-y-2 bg-[#F0F7FF] px-5 py-3.5 dark:bg-blue-950/40">
                    <div className="flex items-center justify-between gap-3 text-xs">
                      <div className="flex items-center gap-2.5">
                        <span className="inline-block h-2 w-2 animate-pulse rounded-full bg-blue-600" />
                        <span className="font-bold text-[#1E3A8A] dark:text-blue-200">
                          {download.label} ·{' '}
                          {download.status === 'extracting'
                            ? tr.modelExtracting
                            : `${tr.modelDownloading} ${download.percent}%`}
                        </span>
                      </div>
                      <div className="flex items-center gap-3">
                        <span className="font-mono text-[11px] text-blue-600 dark:text-blue-300">
                          {download.total > 0
                            ? `${formatMb(download.received)} / ${formatMb(download.total)}`
                            : formatMb(download.received)}
                        </span>
                        <button
                          type="button"
                          onClick={() => void api.cancelDownload()}
                          className="text-xs text-slate-600 hover:text-zinc-900 dark:text-slate-300"
                        >
                          {tr.cancel}
                        </button>
                      </div>
                    </div>
                    <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#DBEAFE] dark:bg-blue-900">
                      <div
                        className="h-full rounded-full bg-blue-600 transition-all duration-200"
                        style={{
                          width: `${download.status === 'extracting' ? 100 : download.percent}%`,
                        }}
                      />
                    </div>
                  </div>
                ) : (
                  <div className="space-y-2.5 px-5 py-3.5">
                    <div className="flex flex-wrap items-center justify-between gap-3">
                      <div className="flex items-center gap-2.5">
                        <span
                          className={clsx(
                            'inline-block h-2 w-2 rounded-full',
                            llmStatus.state === 'ready'
                              ? 'bg-emerald-500'
                              : llmStatus.state === 'starting'
                                ? 'animate-pulse bg-amber-400'
                                : llmStatus.state === 'error'
                                  ? 'bg-red-500'
                                  : assets?.modelInstalled
                                    ? 'bg-slate-400'
                                    : 'bg-slate-300',
                          )}
                        />
                        <div>
                          <div className="text-[13px] font-bold">
                            MiniCPM5-2B · {tr.port} {cfg.llm.port === 0 ? tr.portAuto : cfg.llm.port}
                          </div>
                          <div className="text-[11px] text-[#8B929E] dark:text-slate-400">
                            {assets?.modelInstalled
                              ? llmStatus.state === 'ready'
                                ? `${tr.modelRunning}${llmStatus.baseUrl ? ` · ${llmStatus.baseUrl}` : ''}`
                                : tr.modelStopped
                              : tr.modelNotInstalled}
                          </div>
                        </div>
                      </div>

                      <div className="flex items-center gap-2">
                        {!assets?.modelInstalled ? (
                          <>
                            <button
                              type="button"
                              onClick={() => void handlePickLocalModel()}
                              className="text-xs text-slate-600 hover:text-zinc-900 dark:text-slate-300"
                            >
                              {tr.selectLocalFile}
                            </button>
                            <button
                              type="button"
                              disabled={dlBusy || isDownloading}
                              onClick={() => void handleDownloadAssets()}
                              className="rounded-[7px] bg-blue-600 px-3.5 py-1.5 text-xs font-bold text-white hover:bg-blue-700 disabled:opacity-50"
                            >
                              {tr.downloadAndStart}
                            </button>
                          </>
                        ) : (
                          <>
                            <input
                              value={llmPortInput}
                              onChange={(e) => setLlmPortInput(e.target.value)}
                              onBlur={() => void handleLlmPortBlur()}
                              title={tr.portAuto}
                              className="w-16 rounded-[7px] border border-[#D4D8DF] bg-[#F8F9FB] px-2 py-1 text-center font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                            />
                            <button
                              type="button"
                              disabled={testBusy || llmStatus.state !== 'ready'}
                              onClick={() => void handleTestLlm()}
                              className="rounded-[7px] border border-[#D4D8DF] bg-white px-3 py-1 text-xs text-zinc-800 hover:bg-slate-50 disabled:opacity-40 dark:border-slate-600 dark:bg-slate-800 dark:text-slate-200"
                            >
                              {testBusy ? '…' : tr.testConnection}
                            </button>
                            <ToggleSwitch
                              checked={llmStatus.state === 'ready' || llmStatus.state === 'starting'}
                              disabled={llmStatus.state === 'stopping'}
                              onChange={() => void handleToggleLlm()}
                            />
                          </>
                        )}
                      </div>
                    </div>

                    {(llmErr || llmStatus.message) && (
                      <div className="rounded-lg bg-red-50 px-3 py-2 text-xs text-red-600 dark:bg-red-950/40 dark:text-red-300">
                        {llmErr || llmStatus.message}
                      </div>
                    )}
                    {testReply && (
                      <div className="rounded-lg bg-[#F4F6F9] px-3 py-2 text-xs text-zinc-700 dark:bg-slate-800 dark:text-slate-300">
                        {testReply}
                      </div>
                    )}
                  </div>
                )}
                  </>
                )}

                {/* Vision & 3D rendering settings for Explore Agent */}
                <div className="space-y-2.5 px-5 py-3.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="text-[13px] font-medium">{tr.exploreSettingsTitle}</span>
                    <select
                      value={cfg.llm.vision_mode ?? 'auto'}
                      onChange={(e) => void commitExploreFields({ vision_mode: e.target.value })}
                      className="rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-2.5 py-1 text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                    >
                      <option value="auto">{tr.visionModeAuto}</option>
                      <option value="dedicated">{tr.visionModeDedicated}</option>
                      <option value="disabled">{tr.visionModeDisabled}</option>
                    </select>
                  </div>

                  {(cfg.llm.vision_mode ?? 'auto') !== 'disabled' && (
                    <div className="grid gap-2 sm:grid-cols-3">
                      <input
                        type="text"
                        value={visionBaseUrlInput}
                        onChange={(e) => setVisionBaseUrlInput(e.target.value)}
                        onBlur={() => void commitExploreFields()}
                        placeholder={tr.visionBaseUrl}
                        className="rounded-[7px] border border-[#D4D8DF] bg-[#F8F9FB] px-2.5 py-1.5 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                      />
                      <input
                        type="password"
                        value={visionApiKeyInput}
                        onChange={(e) => setVisionApiKeyInput(e.target.value)}
                        onBlur={() => void commitExploreFields()}
                        placeholder={tr.visionApiKey}
                        className="rounded-[7px] border border-[#D4D8DF] bg-[#F8F9FB] px-2.5 py-1.5 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                      />
                      <input
                        type="text"
                        value={visionModelInput}
                        onChange={(e) => setVisionModelInput(e.target.value)}
                        onBlur={() => void commitExploreFields()}
                        placeholder={tr.visionModel}
                        className="rounded-[7px] border border-[#D4D8DF] bg-[#F8F9FB] px-2.5 py-1.5 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                      />
                    </div>
                  )}

                  <div className="grid gap-2 sm:grid-cols-2">
                    <div className="flex items-center gap-1.5">
                      <input
                        type="text"
                        value={mmprojPathInput}
                        onChange={(e) => setMmprojPathInput(e.target.value)}
                        onBlur={() => void commitExploreFields()}
                        placeholder={tr.mmprojPathPlaceholder}
                        title={tr.mmprojPathLabel}
                        className="min-w-0 flex-1 rounded-[7px] border border-[#D4D8DF] bg-[#F8F9FB] px-2.5 py-1.5 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                      />
                      <button
                        type="button"
                        onClick={() => void handlePickMmproj()}
                        className="shrink-0 rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-2.5 py-1.5 text-[11px] text-zinc-700 hover:bg-slate-200/70 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
                      >
                        {tr.browseFile}
                      </button>
                    </div>
                    <div className="flex items-center gap-1.5">
                      <input
                        type="text"
                        value={blenderPathInput}
                        onChange={(e) => setBlenderPathInput(e.target.value)}
                        onBlur={() => void commitExploreFields()}
                        placeholder={tr.blenderPathPlaceholder}
                        title={tr.blenderPathLabel}
                        className="min-w-0 flex-1 rounded-[7px] border border-[#D4D8DF] bg-[#F8F9FB] px-2.5 py-1.5 font-mono text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                      />
                      <button
                        type="button"
                        onClick={() => void handlePickBlenderExe()}
                        className="shrink-0 rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-2.5 py-1.5 text-[11px] text-zinc-700 hover:bg-slate-200/70 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
                      >
                        {tr.browseFile}
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            </section>

            {/* Group 3: MCP Setup & Storage */}
            <section className="space-y-1.5">
              <div className="px-1 text-xs font-bold text-[#8B929E] dark:text-slate-400">
                {tr.groupMcpStorage}
              </div>
              <div className="divide-y divide-[#F0F2F5] overflow-hidden rounded-[12px] border border-[#E4E7EC] bg-white shadow-[0_2px_6px_rgba(15,23,42,0.025)] dark:divide-slate-800 dark:border-slate-700 dark:bg-slate-900">
                <div className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
                  <div>
                    <div className="text-[13px] font-medium">{tr.httpEndpoint}</div>
                    <div className="font-mono text-[11px] text-[#8B929E] dark:text-slate-400">
                      {httpUrl}
                    </div>
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5">
                    <button
                      type="button"
                      onClick={() => copy('http', httpUrl)}
                      className="rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-2.5 py-1 text-[11px] text-zinc-700 hover:bg-slate-200/70 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
                    >
                      {copiedKey === 'http' ? tr.copied : tr.copyEndpoint}
                    </button>
                    <button
                      type="button"
                      disabled={!snippets}
                      onClick={() => snippets && copy('rules', snippets.agentRules)}
                      className="rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-2.5 py-1 text-[11px] text-zinc-700 hover:bg-slate-200/70 disabled:opacity-40 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
                    >
                      {copiedKey === 'rules' ? tr.copied : tr.copyRules}
                    </button>
                    <button
                      type="button"
                      disabled={!snippets}
                      onClick={() =>
                        snippets &&
                        copy('cli', `${snippets.claudeCode}\n\n${snippets.codex}\n\n${snippets.json}`)
                      }
                      className="rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-2.5 py-1 text-[11px] text-zinc-700 hover:bg-slate-200/70 disabled:opacity-40 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
                    >
                      {copiedKey === 'cli' ? tr.copied : tr.copyCliConfig}
                    </button>
                  </div>
                </div>

                {info && (
                  <div className="flex items-center justify-between gap-3 px-5 py-3">
                    <div className="min-w-0">
                      <div className="text-[13px] font-medium">{tr.dataDir}</div>
                      <div className="truncate font-mono text-[11px] text-[#8B929E] dark:text-slate-400">
                        {info.home}
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={() => void api.revealPath(info.home)}
                      className="shrink-0 rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-3 py-1 text-xs text-zinc-700 hover:bg-slate-200/70 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
                    >
                      {tr.openDir}
                    </button>
                  </div>
                )}

                <div className="flex items-center justify-between gap-3 px-5 py-3">
                  <span className="text-[13px] font-medium">{tr.newRepoStorage}</span>
                  <select
                    value={cfg.repo_defaults.new_repo_storage}
                    onChange={(e) =>
                      void commitConfig({
                        ...cfg,
                        repo_defaults: {
                          ...cfg.repo_defaults,
                          new_repo_storage: e.target.value,
                        },
                      })
                    }
                    className="rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-3 py-1.5 text-xs outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-800"
                  >
                    <option value="local">{tr.storageLocal}</option>
                    <option value="in_repo">{tr.storageInRepo}</option>
                  </select>
                </div>
              </div>
            </section>

            {/* Group 4: Relation Index */}
            <section className="space-y-1.5">
              <div className="px-1 text-xs font-bold text-[#8B929E] dark:text-slate-400">
                {tr.groupIndex}
              </div>
              <div className="divide-y divide-[#F0F2F5] overflow-hidden rounded-[12px] border border-[#E4E7EC] bg-white shadow-[0_2px_6px_rgba(15,23,42,0.025)] dark:divide-slate-800 dark:border-slate-700 dark:bg-slate-900">
                <div className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2 text-[13px] font-medium">
                      <span
                        className={clsx(
                          'inline-block h-2 w-2 rounded-full',
                          indexStatus?.available ? 'bg-emerald-500' : 'bg-amber-400',
                        )}
                      />
                      <span>{tr.indexDbLabel}</span>
                      {indexStatus && (
                        <span className="font-mono text-[11px] font-normal text-[#8B929E] dark:text-slate-400">
                          v{indexStatus.schemaVersion} ·{' '}
                          {indexStatus.dbSizeBytes >= 1024 * 1024
                            ? `${(indexStatus.dbSizeBytes / 1024 / 1024).toFixed(1)} MB`
                            : `${(indexStatus.dbSizeBytes / 1024).toFixed(0)} KB`}
                        </span>
                      )}
                    </div>
                    <div className="mt-0.5 truncate font-mono text-[11px] text-[#8B929E] dark:text-slate-400">
                      {indexStatus?.available
                        ? tr.indexStats
                            .replace('{docs}', String(indexStatus.docs))
                            .replace('{edges}', String(indexStatus.edges))
                        : indexStatus?.message || tr.indexUnavailable}
                    </div>
                  </div>
                  <button
                    type="button"
                    disabled={indexBusy}
                    onClick={() => {
                      setIndexBusy(true);
                      void api.rebuildIndex().catch(() => setIndexBusy(false));
                    }}
                    className="shrink-0 rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-3 py-1 text-xs text-zinc-700 hover:bg-slate-200/70 disabled:opacity-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
                  >
                    {tr.indexRebuildAll}
                  </button>
                </div>

                {indexStatus && indexStatus.repos.length > 0 ? (
                  indexStatus.repos.map((r) => {
                    const prog = indexProgress[r.repoId];
                    const statusLabel =
                      prog && prog.total > 0
                        ? `${tr.indexStatusBuilding} ${Math.round((prog.done / prog.total) * 100)}%`
                        : r.codeStatus === 'ready'
                          ? tr.indexStatusReady
                          : r.codeStatus === 'building'
                            ? tr.indexStatusBuilding
                            : r.codeStatus === 'error'
                              ? tr.indexStatusError
                              : tr.indexStatusNone;
                    return (
                      <div
                        key={r.repoId}
                        className="flex flex-wrap items-center justify-between gap-3 px-5 py-2.5"
                      >
                        <div className="min-w-0">
                          <div className="flex items-center gap-2 text-[13px] font-medium">
                            <span
                              className={clsx(
                                'inline-block h-1.5 w-1.5 rounded-full',
                                r.codeStatus === 'ready'
                                  ? 'bg-emerald-500'
                                  : r.codeStatus === 'building' || prog
                                    ? 'animate-pulse bg-blue-500'
                                    : r.codeStatus === 'error'
                                      ? 'bg-red-500'
                                      : 'bg-slate-300',
                              )}
                            />
                            <span className="font-mono text-xs">{r.repoId}</span>
                            <span className="text-[11px] font-normal text-[#8B929E] dark:text-slate-400">
                              {statusLabel}
                            </span>
                          </div>
                          <div className="mt-0.5 text-[11px] text-[#8B929E] dark:text-slate-400">
                            {r.error
                              ? r.error
                              : tr.indexRepoStats
                                  .replace('{files}', String(r.files))
                                  .replace('{symbols}', String(r.symbols))}
                          </div>
                        </div>
                        <div className="flex items-center gap-1.5">
                          <button
                            type="button"
                            onClick={() => void api.openContextaignore(r.repoId)}
                            className="rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-2.5 py-1 text-[11px] text-zinc-700 hover:bg-slate-200/70 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
                          >
                            {tr.indexIgnoreFile}
                          </button>
                          <button
                            type="button"
                            onClick={() => void api.rebuildIndex(r.repoId)}
                            className="rounded-[7px] border border-[#E4E7EC] bg-[#F8F9FB] px-2.5 py-1 text-[11px] text-zinc-700 hover:bg-slate-200/70 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
                          >
                            {tr.indexRebuildRepo}
                          </button>
                        </div>
                      </div>
                    );
                  })
                ) : (
                  <div className="px-5 py-3 text-xs text-[#8B929E] dark:text-slate-400">
                    {tr.indexNoRepos}
                  </div>
                )}
              </div>
            </section>
          </div>
        )}
      </main>
    </div>
  );
}
