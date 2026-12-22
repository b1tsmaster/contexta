import { useState } from 'react';
import { api } from '../lib/api';
import { useLlmStore } from '../store/llm';

function formatMb(bytes: number): string {
  return `${(bytes / 1024 / 1024).toFixed(0)} MB`;
}

export function LocalModelBanner() {
  const { assets, download, refreshAssets, setDownload } = useLlmStore();
  const [dismissed, setDismissed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  if (!assets || assets.ready || dismissed) return null;

  const isDownloading =
    download?.status === 'downloading' || download?.status === 'extracting';

  const missingLabels: string[] = [];
  if (!assets.llamaInstalled) missingLabels.push(assets.recommendedLlamaLabel || 'llama.cpp');
  if (!assets.modelInstalled) missingLabels.push('MiniCPM5-2B 模型');

  const handleDownload = async () => {
    setErr(null);
    setBusy(true);
    try {
      await api.downloadLocalAssets();
      await refreshAssets();
      setDownload(null);
    } catch (e) {
      setErr(typeof e === 'object' && e && 'message' in e ? String((e as { message: string }).message) : String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleImport = async () => {
    if (!assets.modelFoundElsewhere) return;
    setErr(null);
    setBusy(true);
    try {
      await api.importModelFile(assets.modelFoundElsewhere);
      await refreshAssets();
    } catch (e) {
      setErr(typeof e === 'object' && e && 'message' in e ? String((e as { message: string }).message) : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="border-b border-blue-200 bg-blue-50 px-5 py-2.5 text-xs text-blue-950 dark:border-blue-900/60 dark:bg-blue-950/50 dark:text-blue-100">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 flex-1">
          {isDownloading && download ? (
            <div className="space-y-1">
              <div className="flex items-center justify-between gap-2">
                <span className="font-medium">{download.label}</span>
                <span className="font-mono text-[11px] opacity-80">
                  {download.status === 'extracting'
                    ? '解压中...'
                    : download.total > 0
                      ? `${formatMb(download.received)} / ${formatMb(download.total)} (${download.percent}%)`
                      : formatMb(download.received)}
                </span>
              </div>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-blue-200 dark:bg-blue-900">
                <div
                  className="h-full bg-blue-600 transition-all duration-200 dark:bg-blue-400"
                  style={{ width: `${download.status === 'extracting' ? 100 : download.percent}%` }}
                />
              </div>
            </div>
          ) : (
            <div className="space-y-0.5">
              <div>
                <span className="font-semibold">检测到本地小模型组件尚未安装：</span>
                <span>{missingLabels.join('、')}</span>
              </div>
              <div className="text-[11px] opacity-75">
                将下载至安装目录：<code className="font-mono">{assets.installDir}</code>
              </div>
              {(err || download?.status === 'error') && (
                <div className="text-[11px] text-red-600 dark:text-red-400">
                  {err || download?.message}
                </div>
              )}
            </div>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-2">
          {isDownloading ? (
            <button
              onClick={() => void api.cancelDownload()}
              className="rounded border border-blue-300 px-2.5 py-1 hover:bg-blue-100 dark:border-blue-700 dark:hover:bg-blue-900"
            >
              取消
            </button>
          ) : (
            <>
              {assets.modelFoundElsewhere && !assets.modelInstalled && (
                <button
                  disabled={busy}
                  onClick={() => void handleImport()}
                  className="rounded border border-emerald-400 bg-white px-2.5 py-1 font-medium text-emerald-700 hover:bg-emerald-50 disabled:opacity-50 dark:border-emerald-700 dark:bg-slate-900 dark:text-emerald-300"
                >
                  导入已下载模型
                </button>
              )}
              <button
                disabled={busy}
                onClick={() => void handleDownload()}
                className="rounded bg-blue-600 px-3 py-1 font-medium text-white hover:bg-blue-700 disabled:opacity-50"
              >
                一键下载并启动
              </button>
              <button
                onClick={() => setDismissed(true)}
                className="rounded px-2 py-1 opacity-70 hover:opacity-100"
                title="稍后在设置中下载"
              >
                稍后
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
