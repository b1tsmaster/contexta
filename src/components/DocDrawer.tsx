import { useEffect, useState } from 'react';
import { api } from '../lib/api';
import type { ReadDocResponse } from '../lib/types';
import { Markdown } from './Markdown';

interface DocDrawerProps {
  uri: string | null;
  anchor?: string;
  onClose: () => void;
  onOpenUri: (uri: string) => void;
  dirtyHint?: boolean;
}

export function DocDrawer({ uri, anchor, onClose, onOpenUri, dirtyHint }: DocDrawerProps) {
  const [doc, setDoc] = useState<ReadDocResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState('');
  const [saving, setSaving] = useState(false);
  const [copied, setCopied] = useState(false);

  const load = async (target: string) => {
    setError(null);
    try {
      const res = await api.readDoc(target);
      setDoc(res);
      setDraft(res.raw);
      setEditing(false);
    } catch (e) {
      setError(typeof e === 'object' && e && 'message' in e ? String((e as { message: string }).message) : String(e));
      setDoc(null);
    }
  };

  useEffect(() => {
    if (!uri) {
      setDoc(null);
      return;
    }
    void load(uri);
  }, [uri]);

  useEffect(() => {
    if (!uri || !anchor || !doc || editing) return;
    const timer = setTimeout(() => {
      const el = document.getElementById(anchor);
      el?.scrollIntoView({ behavior: 'smooth', block: 'start' });
    }, 80);
    return () => clearTimeout(timer);
  }, [anchor, doc, editing, uri]);

  useEffect(() => {
    if (!uri) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [uri, onClose]);

  if (!uri) return null;

  const handleSave = async () => {
    setSaving(true);
    try {
      await api.writeDocRaw(uri, draft);
      await load(uri);
    } finally {
      setSaving(false);
    }
  };

  const copyUri = () => {
    void navigator.clipboard.writeText(uri);
    setCopied(true);
    setTimeout(() => setCopied(false), 1200);
  };

  return (
    <div className="fixed inset-0 z-50 flex justify-end bg-black/30" onClick={onClose}>
      <div
        className="flex h-full w-[60%] min-w-[460px] flex-col bg-white shadow-2xl dark:bg-slate-900"
        onClick={(e) => e.stopPropagation()}
      >
        <header className="flex items-start justify-between gap-4 border-b border-slate-200 px-6 py-4 dark:border-slate-800">
          <div className="min-w-0">
            <h2 className="truncate text-lg font-semibold">{doc?.meta.title ?? '加载中...'}</h2>
            <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-xs">
              {doc && (
                <>
                  <span className="rounded bg-slate-100 px-1.5 py-0.5 dark:bg-slate-800">{doc.meta.kind}</span>
                  <span className="rounded bg-slate-100 px-1.5 py-0.5 dark:bg-slate-800">{doc.meta.status}</span>
                  {doc.meta.author && (
                    <span className="rounded bg-blue-50 px-1.5 py-0.5 text-blue-700 dark:bg-blue-950 dark:text-blue-300">
                      {doc.meta.author}
                    </span>
                  )}
                  {doc.meta.updated && (
                    <span className="text-slate-400">{doc.meta.updated.slice(0, 19).replace('T', ' ')}</span>
                  )}
                </>
              )}
              <button
                onClick={copyUri}
                className="truncate max-w-[340px] rounded bg-slate-100 px-1.5 py-0.5 font-mono text-[11px] text-slate-600 hover:bg-slate-200 dark:bg-slate-800 dark:text-slate-300"
                title="点击复制 URI"
              >
                {copied ? '已复制!' : uri}
              </button>
            </div>
          </div>

          <div className="flex shrink-0 items-center gap-2">
            <button
              onClick={() => void api.revealDoc(uri)}
              className="rounded border border-slate-300 px-2.5 py-1 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
            >
              在文件夹中显示
            </button>
            {editing ? (
              <>
                <button
                  onClick={() => setEditing(false)}
                  className="rounded border border-slate-300 px-2.5 py-1 text-xs hover:bg-slate-100 dark:border-slate-700"
                >
                  取消
                </button>
                <button
                  onClick={() => void handleSave()}
                  disabled={saving}
                  className="rounded bg-blue-600 px-2.5 py-1 text-xs text-white hover:bg-blue-700 disabled:opacity-50"
                >
                  {saving ? '保存中...' : '保存'}
                </button>
              </>
            ) : (
              <button
                onClick={() => setEditing(true)}
                className="rounded bg-blue-600 px-2.5 py-1 text-xs text-white hover:bg-blue-700"
              >
                编辑
              </button>
            )}
            <button
              onClick={onClose}
              className="rounded px-2 py-1 text-sm text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-800"
            >
              ✕
            </button>
          </div>
        </header>

        {dirtyHint && (
          <div className="flex items-center justify-between bg-amber-50 px-6 py-2 text-xs text-amber-800 dark:bg-amber-950/60 dark:text-amber-200">
            <span>该文档已被外部修改</span>
            <button onClick={() => void load(uri)} className="font-medium underline">
              点击刷新
            </button>
          </div>
        )}

        <div className="flex-1 overflow-y-auto px-6 py-5">
          {error ? (
            <div className="rounded bg-red-50 p-4 text-sm text-red-700 dark:bg-red-950/40 dark:text-red-300">
              {error}
            </div>
          ) : editing ? (
            <textarea
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              className="h-full min-h-[400px] w-full resize-none rounded border border-slate-300 bg-slate-50 p-3 font-mono text-xs leading-relaxed outline-none focus:border-blue-500 dark:border-slate-700 dark:bg-slate-950"
            />
          ) : doc ? (
            <Markdown content={doc.body} onOpenCtx={onOpenUri} />
          ) : null}
        </div>
      </div>
    </div>
  );
}
