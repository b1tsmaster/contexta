import {
  Listbox,
  ListboxButton,
  ListboxOption,
  ListboxOptions,
} from '@headlessui/react';
import { CheckIcon, ChevronUpDownIcon } from '@heroicons/react/20/solid';
import clsx from 'clsx';

export interface SelectOption<T extends string = string> {
  value: T;
  label: string;
}

interface AppSelectProps<T extends string = string> {
  value: T;
  options: Array<SelectOption<T>>;
  onChange: (value: T) => void;
  ariaLabel?: string;
  className?: string;
  optionsClassName?: string;
}

export function AppSelect<T extends string = string>({
  value,
  options,
  onChange,
  ariaLabel,
  className,
  optionsClassName,
}: AppSelectProps<T>) {
  const current = options.find((o) => o.value === value);

  return (
    <Listbox value={value} onChange={onChange}>
      <ListboxButton
        aria-label={ariaLabel}
        className={clsx(
          'inline-flex items-center justify-between gap-2 rounded-lg border border-slate-200 bg-slate-50 px-3 py-1.5 text-left text-xs text-zinc-800 transition-colors hover:border-slate-300 focus:border-blue-500 focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100 dark:hover:border-slate-600',
          className,
        )}
      >
        <span className="truncate">{current?.label ?? value}</span>
        <ChevronUpDownIcon
          className="h-3.5 w-3.5 shrink-0 text-zinc-400 dark:text-slate-400"
          aria-hidden="true"
        />
      </ListboxButton>

      <ListboxOptions
        anchor={{ to: 'bottom end', gap: 6 }}
        transition
        className={clsx(
          'z-50 min-w-(--button-width) max-h-64 overflow-y-auto rounded-xl border border-slate-200 bg-white p-1 shadow-xl transition duration-100 ease-out focus:outline-none data-closed:scale-95 data-closed:opacity-0 dark:border-slate-700 dark:bg-slate-900',
          optionsClassName,
        )}
      >
        {options.map((opt) => (
          <ListboxOption
            key={opt.value}
            value={opt.value}
            className="flex cursor-pointer items-center justify-between gap-3 rounded-lg px-2.5 py-1.5 text-xs text-zinc-800 select-none data-focus:bg-slate-100 data-selected:font-semibold data-selected:text-blue-700 dark:text-slate-200 dark:data-focus:bg-slate-800 dark:data-selected:text-blue-300"
          >
            <span className="truncate">{opt.label}</span>
            <CheckIcon
              className="invisible h-3.5 w-3.5 shrink-0 text-blue-600 in-data-selected:visible dark:text-blue-400"
              aria-hidden="true"
            />
          </ListboxOption>
        ))}
      </ListboxOptions>
    </Listbox>
  );
}
