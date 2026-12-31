import { useRef, useState } from 'react';
import {
  Menu,
  MenuButton,
  MenuItem,
  MenuItems,
  MenuSeparator,
} from '@headlessui/react';
import clsx from 'clsx';
import {
  CheckIcon,
  ChevronDownIcon,
  PlusIcon,
} from '@heroicons/react/20/solid';
import { Square3Stack3DIcon } from '@heroicons/react/24/outline';
import { api } from '../lib/api';
import { t } from '../lib/i18n';
import { useProjectsStore } from '../store/projects';
import { FOUNDATION_KEY, useUiStore } from '../store/ui';
import { OutsidePointerDismiss } from './ui/OutsidePointerDismiss';

export function ProjectSwitcher() {
  const { projects, refresh } = useProjectsStore();
  const { activeProject, setActiveProject, config } = useUiStore();
  const tr = t(config?.ui.language);

  const [creating, setCreating] = useState(false);
  const [newName, setNewName] = useState('');
  const buttonRef = useRef<HTMLButtonElement>(null);
  const itemsRef = useRef<HTMLDivElement>(null);

  const isFoundation =
    activeProject === FOUNDATION_KEY ||
    !projects.some((p) => p.slug === activeProject);
  const currentProject = isFoundation
    ? null
    : projects.find((p) => p.slug === activeProject) ?? null;

  const handleCreate = async (close: () => void) => {
    const trimmed = newName.trim();
    if (!trimmed) return;
    const p = await api.createProject(trimmed);
    setNewName('');
    setCreating(false);
    await refresh();
    setActiveProject(p.slug);
    close();
  };

  return (
    <Menu as="div" className="relative">
      {({ open, close }) => (
        <>
          <OutsidePointerDismiss
            open={open}
            refs={[buttonRef, itemsRef]}
            onDismiss={(shouldClose) => {
              setCreating(false);
              if (shouldClose) close();
            }}
          />

          <MenuButton
            ref={buttonRef}
            className={clsx(
              'flex items-center gap-2 rounded-lg border px-2.5 py-1.5 text-sm font-bold text-zinc-900 transition-colors focus:outline-none dark:text-slate-100',
              open
                ? 'border-[#E4E7EC] bg-white shadow-[0_1px_3px_rgba(15,23,42,0.05)] dark:border-slate-700 dark:bg-slate-800'
                : 'border-transparent hover:bg-black/[0.05] dark:hover:bg-white/[0.08]',
            )}
          >
            {isFoundation ? (
              <Square3Stack3DIcon
                className="h-4 w-4 shrink-0 text-[#D97706]"
                strokeWidth={1.8}
                aria-hidden="true"
              />
            ) : (
              <span className="inline-block h-2 w-2 rounded-full bg-blue-600" />
            )}

            <span className="max-w-56 truncate">
              {isFoundation ? tr.foundation : currentProject?.name}
            </span>

            <ChevronDownIcon
              className={clsx(
                'h-4 w-4 transition-transform duration-150',
                open ? 'rotate-180 text-blue-600' : 'text-zinc-500',
              )}
              aria-hidden="true"
            />
          </MenuButton>

          <MenuItems
            ref={itemsRef}
            modal={false}
            transition
            className="absolute left-0 top-[calc(100%+8px)] z-40 w-[280px] origin-top-left rounded-[12px] border border-[#E4E7EC] bg-white p-2 shadow-[0_12px_28px_rgba(15,23,42,0.10),0_2px_6px_rgba(15,23,42,0.04)] transition duration-100 ease-out focus:outline-none data-closed:scale-95 data-closed:opacity-0 dark:border-slate-700 dark:bg-slate-900"
          >
            {/* Foundation peer item */}
            <MenuItem>
              <button
                type="button"
                onClick={() => setActiveProject(FOUNDATION_KEY)}
                className={clsx(
                  'flex w-full items-center justify-between rounded-lg px-2.5 py-2 text-left transition-colors',
                  isFoundation
                    ? 'bg-[#FFFBEB] data-focus:bg-[#FEF3C7]/70 dark:bg-amber-950/40 dark:data-focus:bg-amber-950/60'
                    : 'hover:bg-slate-50 data-focus:bg-slate-50 dark:hover:bg-slate-800 dark:data-focus:bg-slate-800',
                )}
              >
                <div className="flex min-w-0 items-center gap-2.5">
                  <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-[7px] bg-[#FEF3C7] dark:bg-amber-900/50">
                    <Square3Stack3DIcon
                      className="h-4 w-4 text-[#D97706]"
                      strokeWidth={1.8}
                      aria-hidden="true"
                    />
                  </div>
                  <div className="min-w-0">
                    <div className="text-[13px] font-bold leading-tight text-zinc-900 dark:text-slate-100">
                      {tr.foundation}
                    </div>
                    <div className="mt-0.5 truncate text-[11px] leading-tight text-[#8B929E] dark:text-slate-400">
                      {tr.foundationSub}
                    </div>
                  </div>
                </div>
                {isFoundation && (
                  <CheckIcon className="h-4 w-4 shrink-0 text-blue-600" aria-hidden="true" />
                )}
              </button>
            </MenuItem>

            {projects.length > 0 && (
              <MenuSeparator className="my-1.5 h-px bg-[#ECEEF2] dark:bg-slate-800" />
            )}

            {/* Regular projects */}
            <div className="space-y-0.5">
              {projects.map((p) => {
                const selected = !isFoundation && p.slug === activeProject;
                return (
                  <MenuItem key={p.slug}>
                    <button
                      type="button"
                      onClick={() => setActiveProject(p.slug)}
                      className={clsx(
                        'flex w-full items-center justify-between rounded-lg px-3.5 py-2 text-left text-[13px] transition-colors',
                        selected
                          ? 'bg-blue-50 font-semibold text-blue-700 data-focus:bg-blue-100/70 dark:bg-blue-950/50 dark:text-blue-300 dark:data-focus:bg-blue-950/70'
                          : 'text-zinc-900 hover:bg-slate-50 data-focus:bg-slate-50 dark:text-slate-200 dark:hover:bg-slate-800 dark:data-focus:bg-slate-800',
                      )}
                    >
                      <div className="flex min-w-0 items-center gap-2.5">
                        <span
                          className={clsx(
                            'inline-block h-2 w-2 shrink-0 rounded-full',
                            selected ? 'bg-blue-600' : 'bg-slate-500',
                          )}
                        />
                        <span className="truncate">{p.name}</span>
                      </div>
                      <div className="ml-2 flex shrink-0 items-center gap-2">
                        {p.pendingTodos > 0 && (
                          <span className="rounded-full bg-[#FEF3C7] px-1.5 py-0.5 text-[11px] font-bold leading-none text-[#B45309] dark:bg-amber-900/60 dark:text-amber-200">
                            {p.pendingTodos}
                          </span>
                        )}
                        {selected && (
                          <CheckIcon className="h-4 w-4 shrink-0 text-blue-600" aria-hidden="true" />
                        )}
                      </div>
                    </button>
                  </MenuItem>
                );
              })}
            </div>

            <MenuSeparator className="my-1.5 h-px bg-[#ECEEF2] dark:bg-slate-800" />

            {/* New project inline action */}
            {creating ? (
              <div
                className="space-y-2 p-1.5"
                onKeyDown={(e) => e.stopPropagation()}
                onKeyUp={(e) => e.stopPropagation()}
              >
                <input
                  autoFocus
                  value={newName}
                  onChange={(e) => setNewName(e.target.value)}
                  onKeyDown={(e) => {
                    e.stopPropagation();
                    if (e.key === 'Enter') void handleCreate(close);
                    if (e.key === 'Escape') setCreating(false);
                  }}
                  placeholder={tr.newProjectPlaceholder}
                  className="w-full rounded-lg border border-slate-300 bg-transparent px-2.5 py-1.5 text-xs outline-none focus:border-blue-600 dark:border-slate-600"
                />
                <div className="flex justify-end gap-1.5">
                  <button
                    type="button"
                    onClick={() => setCreating(false)}
                    className="rounded-md px-2.5 py-1 text-xs text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-800"
                  >
                    {tr.cancel}
                  </button>
                  <button
                    type="button"
                    onClick={() => void handleCreate(close)}
                    className="rounded-md bg-blue-600 px-2.5 py-1 text-xs font-medium text-white hover:bg-blue-700"
                  >
                    {tr.create}
                  </button>
                </div>
              </div>
            ) : (
              <button
                type="button"
                onClick={() => setCreating(true)}
                className="flex w-full items-center gap-2.5 rounded-lg px-3.5 py-2 text-left text-[13px] text-zinc-600 transition-colors hover:bg-slate-50 hover:text-zinc-900 dark:text-slate-400 dark:hover:bg-slate-800 dark:hover:text-slate-200"
              >
                <PlusIcon className="h-4 w-4 shrink-0" aria-hidden="true" />
                <span>{tr.newProject}</span>
              </button>
            )}
          </MenuItems>
        </>
      )}
    </Menu>
  );
}
