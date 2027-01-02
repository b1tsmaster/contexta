import { useState } from 'react';
import clsx from 'clsx';
import { ArrowPathIcon, ArrowUpCircleIcon } from '@heroicons/react/24/outline';
import { api } from '../lib/api';
import { t } from '../lib/i18n';
import { useUiStore } from '../store/ui';
import { useUpdaterStore } from '../store/updater';

export function UpdateButton() {
  const info = useUpdaterStore((s) => s.info);
  const config = useUiStore((s) => s.config);
  const tr = t(config?.ui.language);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (info.state !== 'ready' || (info.kind !== 'major' && info.kind !== 'minor')) {
    return null;
  }

  const isMajor = info.kind === 'major';
  const version = info.newVersion ?? '';
  const title = error
    ? `${tr.updateFailed}: ${error}`
    : (isMajor ? tr.updateMajorTitle : tr.updateMinorTitle).replace('{version}', version);

  const handleClick = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.applyUpdateAndRestart();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      console.error('Failed to apply update and restart:', err);
      setError(msg);
      setBusy(false);
    }
  };

  return (
    <button
      type="button"
      disabled={busy}
      onClick={() => void handleClick()}
      title={title}
      aria-label={title}
      className={clsx(
        'flex h-8 shrink-0 items-center gap-1.5 rounded-full border px-3 text-xs font-bold transition-colors active:scale-95 disabled:opacity-50',
        isMajor
          ? 'border-amber-300 bg-amber-50 text-amber-700 hover:bg-amber-100 dark:border-amber-800 dark:bg-amber-950/60 dark:text-amber-300 dark:hover:bg-amber-900/60'
          : 'border-blue-200 bg-blue-50 text-blue-700 hover:bg-blue-100 dark:border-blue-800 dark:bg-blue-950/60 dark:text-blue-300 dark:hover:bg-blue-900/60',
      )}
    >
      {busy ? (
        <ArrowPathIcon className="h-4 w-4 shrink-0 animate-spin" strokeWidth={1.8} aria-hidden="true" />
      ) : (
        <ArrowUpCircleIcon className="h-4 w-4 shrink-0" strokeWidth={1.8} aria-hidden="true" />
      )}
      <span>{busy ? tr.updateRestarting : tr.updateNow}</span>
    </button>
  );
}
