import { useEffect, useState } from 'react';
import {
  Dialog,
  DialogBackdrop,
  DialogPanel,
  DialogTitle,
} from '@headlessui/react';
import { listen } from '@tauri-apps/api/event';
import { api } from '../lib/api';
import type { UpdateInfo } from '../lib/types';

export function UpdateModal() {
  const [readyUpdate, setReadyUpdate] = useState<UpdateInfo | null>(null);
  const [dismissedMinor, setDismissedMinor] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void listen<UpdateInfo>('updater://ready', (e) => {
      if (e.payload.kind === 'minor' || e.payload.kind === 'major') {
        setReadyUpdate(e.payload);
      }
    }).then((fn) => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, []);

  const isOpen =
    Boolean(readyUpdate) &&
    readyUpdate?.kind !== 'patch' &&
    !(readyUpdate?.kind === 'minor' && dismissedMinor === readyUpdate.newVersion);

  const isMajor = readyUpdate?.kind === 'major';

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
      onClose={() => {
        if (!isMajor && readyUpdate) {
          setDismissedMinor(readyUpdate.newVersion ?? null);
        }
      }}
      role={isMajor ? 'alertdialog' : 'dialog'}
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
            <span
              className={
                isMajor
                  ? 'rounded bg-red-100 px-2 py-0.5 text-xs font-semibold text-red-700 dark:bg-red-950 dark:text-red-300'
                  : 'rounded bg-blue-100 px-2 py-0.5 text-xs font-semibold text-blue-700 dark:bg-blue-950 dark:text-blue-300'
              }
            >
              {isMajor ? '重大更新' : '版本更新'}
            </span>
            <DialogTitle className="text-base font-semibold">
              v{readyUpdate?.currentVersion} → v{readyUpdate?.newVersion}
            </DialogTitle>
          </div>

          <p className="mt-3 text-sm text-slate-600 dark:text-slate-300">
            {isMajor
              ? '新版本包含重大变更，已后台下载完成。请立刻重启应用以完成升级，或直接关闭应用。'
              : '新版本已在后台下载完成，是否现在重新启动应用？'}
          </p>

          {readyUpdate?.body && (
            <pre className="mt-3 max-h-40 overflow-y-auto whitespace-pre-wrap rounded-md bg-slate-100 p-3 text-xs text-slate-700 dark:bg-slate-800 dark:text-slate-300">
              {readyUpdate.body}
            </pre>
          )}

          <div className="mt-5 flex justify-end gap-2">
            {isMajor ? (
              <button
                type="button"
                disabled={busy}
                onClick={() => void api.exitApp()}
                className="rounded-md border border-slate-300 px-4 py-1.5 text-xs font-medium hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
              >
                关闭应用
              </button>
            ) : (
              <button
                type="button"
                disabled={busy}
                onClick={() => setDismissedMinor(readyUpdate?.newVersion ?? null)}
                className="rounded-md border border-slate-300 px-4 py-1.5 text-xs font-medium hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
              >
                稍后重启
              </button>
            )}
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleRestart()}
              className={
                isMajor
                  ? 'rounded-md bg-red-600 px-4 py-1.5 text-xs font-medium text-white hover:bg-red-700 disabled:opacity-50'
                  : 'rounded-md bg-blue-600 px-4 py-1.5 text-xs font-medium text-white hover:bg-blue-700 disabled:opacity-50'
              }
            >
              {busy ? '重启中…' : '立即重启'}
            </button>
          </div>
        </DialogPanel>
      </div>
    </Dialog>
  );
}
