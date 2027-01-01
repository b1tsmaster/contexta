import { useState } from 'react';
import { Switch } from '@headlessui/react';
import clsx from 'clsx';

interface ToggleSwitchProps {
  checked: boolean;
  onChange: () => void;
  disabled?: boolean;
  title?: string;
}

export function ToggleSwitch({ checked, onChange, disabled, title }: ToggleSwitchProps) {
  // Only animate after the user clicks, so initial load / state hydration never plays a spurious flip.
  const [interacted, setInteracted] = useState(false);

  return (
    <Switch
      checked={checked}
      disabled={disabled}
      title={title}
      onChange={() => {
        setInteracted(true);
        onChange();
      }}
      className={clsx(
        'relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full p-0.5 focus:outline-none focus-visible:ring-2 focus-visible:ring-blue-500/40 disabled:cursor-wait disabled:opacity-60',
        interacted && 'transition-colors duration-150',
        checked ? 'bg-blue-600' : 'bg-slate-300 dark:bg-slate-600',
      )}
    >
      <span
        className={clsx(
          'inline-block h-4 w-4 rounded-full bg-white shadow-xs',
          interacted && 'transition-transform duration-150',
          checked ? 'translate-x-4' : 'translate-x-0',
        )}
      />
    </Switch>
  );
}
