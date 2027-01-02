import { useState } from 'react';
import {
  Dialog,
  DialogBackdrop,
  DialogPanel,
  DialogTitle,
} from '@headlessui/react';
import { api } from '../lib/api';
import { useUpdaterStore } from '../store/updater';

export function UpdateModal() {
  const info = useUpdaterStore((s) => s.info);
  const [dismissedVersion, setDismissedVersion] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const versionKey = info.newVersion ?? '__major__';
  const isOpen =
    info.state === 'ready' && info.kind === 'major' && dismissedVersion !== versionKey;

  const handleRestart = async () => {
    setBusy(true);
    try {
      await api.applyUpdateAndRestart();
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={isOpen}
      onClose={() => {}}
      role="alertdialog"
      className="relative z-100"
    >
      <DialogBackdrop
        transition
        className="fixed inset-0 bg-black/50 transition duration-150 ease-out data-closed:opacity-0"
      />

      <div className="fixed inset-0 flex items-center justify-center p-4">
        <DialogPanel
          transition
          className="w-full max-w-md rounded-xl border border-slate-200 bg-white p-6 shadow-2xl transition duration-150 ease-out data-closed:scale-95 data-closed:opacity-0 dark:border-slate-800 dark:bg-slate-900"
        >
          <div className="flex items-center gap-2">
            <span className="rounded bg-red-100 px-2 py-0.5 text-xs font-semibold text-red-700 dark:bg-red-950 dark:text-red-300">
              重大更新
            </span>
            <DialogTitle className="text-base font-semibold">
              v{info.currentVersion} → v{info.newVersion}
            </DialogTitle>
          </div>

          <p className="mt-3 text-sm text-slate-600 dark:text-slate-300">
            新版本包含重大变更，已后台下载完成。建议立即重启应用以完成升级，忽略后也可通过右上角按钮随时更新。
          </p>

          {info.body && (
            <pre className="mt-3 max-h-40 overflow-y-auto whitespace-pre-wrap rounded-md bg-slate-100 p-3 text-xs text-slate-700 dark:bg-slate-800 dark:text-slate-300">
              {info.body}
            </pre>
          )}

          <div className="mt-5 flex justify-end gap-2">
            <button
              type="button"
              disabled={busy}
              onClick={() => setDismissedVersion(versionKey)}
              className="rounded-md border border-slate-300 px-4 py-1.5 text-xs font-medium hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
            >
              忽略
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleRestart()}
              className="rounded-md bg-red-600 px-4 py-1.5 text-xs font-medium text-white hover:bg-red-700 disabled:opacity-50"
            >
              {busy ? '重启中…' : '立即重启'}
            </button>
          </div>
        </DialogPanel>
      </div>
    </Dialog>
  );
}
