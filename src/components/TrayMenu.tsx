import { useCallback, useEffect, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import clsx from 'clsx';
import { api } from '../lib/api';
import type { LlmStatus, McpServerStatus } from '../lib/types';
import { applyTheme } from '../pages/SettingsPage';
import '../App.css';

type LightColor = 'green' | 'yellow' | 'red';

function StatusDot({ color, pulse }: { color: LightColor; pulse?: boolean }) {
  return (
    <span
      className={clsx(
        'inline-block h-2.5 w-2.5 shrink-0 rounded-full',
        color === 'green' && 'bg-emerald-500 shadow-[0_0_0_3px_rgba(16,185,129,0.18)]',
        color === 'yellow' && 'bg-amber-400 shadow-[0_0_0_3px_rgba(245,158,11,0.2)]',
        color === 'red' && 'bg-red-500 shadow-[0_0_0_3px_rgba(239,68,68,0.18)]',
        pulse && 'animate-pulse',
      )}
    />
  );
}

function ToggleSwitch({
  on,
  busy,
}: {
  on: boolean;
  busy?: boolean;
}) {
  return (
    <span
      aria-hidden="true"
      className={clsx(
        'relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors duration-150',
        busy
          ? 'bg-amber-400'
          : on
            ? 'bg-emerald-500'
            : 'bg-slate-300 dark:bg-slate-600',
      )}
    >
      <span
        className={clsx(
          'inline-block h-3.5 w-3.5 rounded-full bg-white shadow transition-transform duration-150',
          on || busy ? 'translate-x-4.5' : 'translate-x-0.75',
        )}
      />
    </span>
  );
}

export function TrayMenu() {
  const [mcpStatus, setMcpStatus] = useState<McpServerStatus>({
    running: false,
  });
  const [mcpAction, setMcpAction] = useState<'starting' | 'stopping' | null>(null);
  const [llmStatus, setLlmStatus] = useState<LlmStatus>({ state: 'stopped' });

  const syncAll = useCallback(() => {
    void api.getConfig().then((cfg) => applyTheme(cfg.ui));
    void api.mcpServerStatus().then(setMcpStatus);
    void api.llmStatus().then(setLlmStatus);
  }, []);

  useEffect(() => {
    document.documentElement.classList.add('tray-window');
    document.body.classList.add('tray-window');
    syncAll();

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        void api.hideTrayWindow();
      }
    };
    window.addEventListener('keydown', onKeyDown);

    const unlisteners: (() => void)[] = [];
    void Promise.all([
      listen<McpServerStatus>('mcp://status', (e) => setMcpStatus(e.payload)),
      listen<LlmStatus>('llm://status', (e) => setLlmStatus(e.payload)),
      listen('tray://opened', () => syncAll()),
    ]).then((fns) => {
      unlisteners.push(...fns);
    });

    return () => {
      window.removeEventListener('keydown', onKeyDown);
      for (const u of unlisteners) u();
      document.documentElement.classList.remove('tray-window');
      document.body.classList.remove('tray-window');
    };
  }, [syncAll]);

  const toggleMcp = async () => {
    if (mcpAction) return;
    if (mcpStatus.running) {
      setMcpAction('stopping');
      try {
        await api.mcpServerStop();
      } finally {
        setMcpAction(null);
      }
    } else {
      setMcpAction('starting');
      try {
        await api.mcpServerStart();
      } catch (e) {
        console.warn('Start MCP failed:', e);
      } finally {
        setMcpAction(null);
      }
    }
  };

  const toggleLlm = async () => {
    if (llmStatus.state === 'stopping') return;
    if (llmStatus.state === 'ready' || llmStatus.state === 'starting') {
      await api.llmStop();
    } else {
      try {
        await api.llmStart();
      } catch (e) {
        console.warn('Start LLM failed:', e);
      }
    }
  };

  const mcpColor: LightColor = mcpAction
    ? 'yellow'
    : mcpStatus.running
      ? 'green'
      : 'red';
  const mcpSub =
    mcpAction === 'starting'
      ? '启动中…'
      : mcpAction === 'stopping'
        ? '停止中…'
        : mcpStatus.running
          ? '运行中 · :47315'
          : mcpStatus.message
            ? '启动失败'
            : '已停止';

  const llmBusy = llmStatus.state === 'starting' || llmStatus.state === 'stopping';
  const llmOn = llmStatus.state === 'ready';
  const isCloudLlm = llmStatus.provider === 'cloud';
  const llmColor: LightColor = llmBusy ? 'yellow' : llmOn ? 'green' : 'red';
  const llmSub =
    llmStatus.state === 'ready'
      ? isCloudLlm
        ? '已启用'
        : '运行中'
      : llmStatus.state === 'starting'
        ? '启动中…'
        : llmStatus.state === 'stopping'
          ? '停止中…'
          : llmStatus.state === 'error'
            ? '异常，已停止'
            : '已停止';

  return (
    <div
      onContextMenu={(e) => e.preventDefault()}
      className="flex h-screen w-screen flex-col justify-between rounded-xl border border-slate-200/90 bg-white/95 p-1.5 text-slate-900 select-none dark:border-slate-700/80 dark:bg-slate-900/95 dark:text-slate-100"
    >
      <div className="space-y-0.5">
        <button
          type="button"
          onClick={() => void toggleMcp()}
          disabled={Boolean(mcpAction)}
          title={mcpStatus.message ?? (mcpStatus.url ?? '点击切换 MCP HTTP 服务')}
          className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-2 text-left transition-colors hover:bg-slate-100 disabled:cursor-wait dark:hover:bg-slate-800/80"
        >
          <div className="flex min-w-0 items-center gap-2.5">
            <StatusDot color={mcpColor} pulse={Boolean(mcpAction)} />
            <div className="min-w-0">
              <div className="text-[13px] font-medium leading-tight">MCP 服务</div>
              <div className="mt-0.5 truncate text-[11px] leading-tight text-slate-500 dark:text-slate-400">
                {mcpSub}
              </div>
            </div>
          </div>
          <ToggleSwitch on={mcpStatus.running} busy={Boolean(mcpAction)} />
        </button>

        <button
          type="button"
          onClick={() => void toggleLlm()}
          disabled={llmStatus.state === 'stopping'}
          title={llmStatus.message ?? (isCloudLlm ? '点击切换云端大模型' : '点击切换本地小模型服务')}
          className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-2 text-left transition-colors hover:bg-slate-100 disabled:cursor-wait dark:hover:bg-slate-800/80"
        >
          <div className="flex min-w-0 items-center gap-2.5">
            <StatusDot color={llmColor} pulse={llmBusy} />
            <div className="min-w-0">
              <div className="text-[13px] font-medium leading-tight">
                {isCloudLlm ? '云端模型' : '本地模型'}
              </div>
              <div className="mt-0.5 truncate text-[11px] leading-tight text-slate-500 dark:text-slate-400">
                {llmSub}
              </div>
            </div>
          </div>
          <ToggleSwitch on={llmOn} busy={llmBusy} />
        </button>
      </div>

      <div className="my-1 border-t border-slate-200 dark:border-slate-800" />

      <button
        type="button"
        onClick={() => void api.showMainWindow()}
        className="w-full rounded-lg px-2.5 py-2 text-left text-[13px] font-medium transition-colors hover:bg-slate-100 dark:hover:bg-slate-800/80"
      >
        显示主窗口
      </button>

      <div className="my-1 border-t border-slate-200 dark:border-slate-800" />

      <button
        type="button"
        onClick={() => void api.exitApp()}
        className="w-full rounded-lg px-2.5 py-2 text-left text-[13px] font-medium text-red-600 transition-colors hover:bg-red-50 dark:text-red-400 dark:hover:bg-red-950/50"
      >
        退出
      </button>
    </div>
  );
}
