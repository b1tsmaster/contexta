import { useCallback, useEffect, useRef, useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router';
import { openUrl } from '@tauri-apps/plugin-opener';
import clsx from 'clsx';
import { api } from '../lib/api';
import { t } from '../lib/i18n';
import {
  htmlToMarkdown,
  joinFrontmatter,
  markdownToHtml,
  splitFrontmatter,
} from '../lib/markdownCodec';
import type { ReadDocResponse } from '../lib/types';
import { useUiStore } from '../store/ui';
import { CircleCloseBtn } from '../components/ui/CircleCloseBtn';
import { TitleBar } from '../components/TitleBar';

export function DocPage() {
  const [params] = useSearchParams();
  const uri = params.get('uri') ?? '';
  const navigate = useNavigate();
  const config = useUiStore((s) => s.config);
  const tr = t(config?.ui.language);

  const editorRef = useRef<HTMLDivElement>(null);
  const frontmatterRef = useRef<string>('');
  const dirtyRef = useRef(false);
  const uriRef = useRef(uri);

  const [doc, setDoc] = useState<ReadDocResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saveState, setSaveState] = useState<'synced' | 'modified' | 'saving' | 'error'>(
    'synced',
  );

  uriRef.current = uri;

  const persistIfDirty = useCallback(async () => {
    if (!dirtyRef.current || !editorRef.current || !uriRef.current) return;
    setSaveState('saving');
    try {
      const nextBody = htmlToMarkdown(editorRef.current);
      const nextRaw = joinFrontmatter(frontmatterRef.current, nextBody);
      await api.writeDocRaw(uriRef.current, nextRaw);
      dirtyRef.current = false;
      setSaveState('synced');
    } catch (e) {
      console.error('Failed to save document on close:', e);
      setSaveState('error');
    }
  }, []);

  // Load document
  useEffect(() => {
    if (!uri) {
      setError('未指定文档 URI');
      return;
    }
    let cancelled = false;
    setError(null);
    dirtyRef.current = false;
    setSaveState('synced');

    void api
      .readDoc(uri)
      .then((res) => {
        if (cancelled) return;
        const { prefix, body } = splitFrontmatter(res.raw);
        frontmatterRef.current = prefix;
        setDoc(res);
        if (editorRef.current) {
          editorRef.current.innerHTML = markdownToHtml(body);
        }
      })
      .catch((e) => {
        if (cancelled) return;
        setError(
          typeof e === 'object' && e && 'message' in e
            ? String((e as { message: string }).message)
            : String(e),
        );
      });

    return () => {
      cancelled = true;
    };
  }, [uri]);

  // Populate editor once doc loads
  useEffect(() => {
    if (!doc || !editorRef.current) return;
    const { body } = splitFrontmatter(doc.raw);
    editorRef.current.innerHTML = markdownToHtml(body);
  }, [doc]);

  // Flush dirty content if user closes the tab/unmounts
  useEffect(() => {
    return () => {
      if (dirtyRef.current && editorRef.current && uriRef.current) {
        const nextBody = htmlToMarkdown(editorRef.current);
        const nextRaw = joinFrontmatter(frontmatterRef.current, nextBody);
        void api.writeDocRaw(uriRef.current, nextRaw);
      }
    };
  }, []);

  const handleClose = useCallback(async () => {
    await persistIfDirty();
    navigate('/');
  }, [persistIfDirty, navigate]);

  const handleJumpDoc = useCallback(
    async (targetUri: string) => {
      await persistIfDirty();
      navigate(`/doc?uri=${encodeURIComponent(targetUri)}`);
    },
    [persistIfDirty, navigate],
  );

  // Escape closes and saves
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        void handleClose();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [handleClose]);

  // Click links inside WYSIWYG editor
  const handleEditorClick = (e: React.MouseEvent<HTMLDivElement>) => {
    const target = e.target as HTMLElement | null;
    const link = target?.closest('a');
    if (!link) return;
    const href = link.getAttribute('data-ctx') || link.getAttribute('href') || '';
    if (!href) return;
    if (href.startsWith('ctx://')) {
      e.preventDefault();
      void handleJumpDoc(href);
    } else if (e.metaKey || e.ctrlKey || href.startsWith('http')) {
      e.preventDefault();
      void openUrl(href);
    }
  };

  const handleInput = () => {
    if (!dirtyRef.current) {
      dirtyRef.current = true;
      setSaveState('modified');
    }
  };

  const statusDot =
    saveState === 'modified'
      ? 'bg-amber-400'
      : saveState === 'saving'
        ? 'bg-blue-500 animate-pulse'
        : saveState === 'error'
          ? 'bg-red-500'
          : 'bg-emerald-500';

  const statusText =
    saveState === 'modified'
      ? tr.saveModified
      : saveState === 'saving'
        ? tr.saveSaving
        : saveState === 'error'
          ? tr.saveError
          : tr.saveSynced;

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-white text-zinc-900 dark:bg-[#161920] dark:text-slate-100">
      <TitleBar
        borderBottom={false}
        left={
          <div className="flex items-center gap-2 text-xs text-slate-400 dark:text-slate-500">
            <span className={clsx('inline-block h-1.5 w-1.5 rounded-full', statusDot)} />
            <span>{statusText}</span>
          </div>
        }
        right={
          <CircleCloseBtn
            onClick={() => void handleClose()}
            title={tr.close}
            className="h-[34px] w-[34px]"
          />
        }
      />

      <main className="flex-1 overflow-y-auto px-10 pb-20 pt-6">
        <div className="mx-auto w-full max-w-[740px]">
          {error ? (
            <div className="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700 dark:border-red-900 dark:bg-red-950/40 dark:text-red-300">
              {error}
            </div>
          ) : (
            <>
              {doc && (
                <div className="mb-4 flex flex-wrap items-center gap-2 text-xs text-slate-400 dark:text-slate-500">
                  <span className="rounded-[5px] bg-[#F1F3F6] px-2 py-0.5 text-[11px] text-zinc-600 dark:bg-slate-800 dark:text-slate-300">
                    {doc.meta.kind}
                  </span>
                  {doc.meta.author && (
                    <>
                      <span className="text-slate-300 dark:text-slate-600">·</span>
                      <span>{doc.meta.author}</span>
                    </>
                  )}
                  {doc.meta.updated && (
                    <>
                      <span className="text-slate-300 dark:text-slate-600">·</span>
                      <span>{doc.meta.updated.slice(0, 16).replace('T', ' ')}</span>
                    </>
                  )}
                </div>
              )}

              <div
                ref={editorRef}
                contentEditable={!error && Boolean(doc)}
                suppressContentEditableWarning
                onInput={handleInput}
                onClick={handleEditorClick}
                spellCheck={false}
                className="wysiwyg-editor"
              />

              {doc && doc.meta.related && doc.meta.related.length > 0 && (
                <footer className="mt-10 border-t border-[#EEF0F4] pt-5 dark:border-slate-800">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-xs text-slate-400">{tr.relatedDocs}</span>
                    {doc.meta.related.map((rel) => {
                      const isFoundation = rel.startsWith('ctx://foundation/');
                      const shortName = rel.split('/').pop() ?? rel;
                      return (
                        <button
                          key={rel}
                          type="button"
                          onClick={() => void handleJumpDoc(rel)}
                          title={rel}
                          className={clsx(
                            'rounded-full px-2.5 py-1 text-xs transition-colors',
                            isFoundation
                              ? 'border border-[#FDE68A] bg-[#FFFBEB] text-[#92400E] hover:bg-amber-100 dark:border-amber-800 dark:bg-amber-950/40 dark:text-amber-300'
                              : 'bg-[#F4F6F9] text-zinc-700 hover:bg-slate-200 dark:bg-slate-800 dark:text-slate-300 dark:hover:bg-slate-700',
                          )}
                        >
                          {isFoundation ? `${tr.foundation} · ${shortName}` : shortName}
                        </button>
                      );
                    })}
                  </div>
                </footer>
              )}
            </>
          )}
        </div>
      </main>
    </div>
  );
}
