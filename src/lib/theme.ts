import type { UiConfig } from './types';

export const WINDOW_COLOR_PRESETS = [
  { id: 'light', labelKey: 'themeLight', bg: '#F8F9FB', theme: 'light' },
  { id: 'dark', labelKey: 'themeDark', bg: '#121418', theme: 'dark' },
  { id: 'warm', labelKey: 'themeWarm', bg: '#F6F3EE', theme: 'light' },
] as const;

export const FONT_OPTIONS = [
  'Microsoft YaHei UI',
  'Inter',
  'Segoe UI',
  'PingFang SC',
  'SimSun',
  'Consolas',
] as const;

export function applyUiPreferences(ui: Partial<UiConfig>) {
  const root = document.documentElement;
  const theme = ui.theme ?? 'light';
  const windowColor = (ui.window_color ?? '').trim();

  if (theme === 'dark') {
    root.classList.add('dark');
  } else if (theme === 'light') {
    root.classList.remove('dark');
  } else {
    const prefersDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
    root.classList.toggle('dark', prefersDark);
  }

  if (windowColor) {
    root.style.setProperty('--ctx-window-bg', windowColor);
  } else if (root.classList.contains('dark')) {
    root.style.setProperty('--ctx-window-bg', '#121418');
  } else {
    root.style.setProperty('--ctx-window-bg', '#F8F9FB');
  }

  const fontFamily = (ui.font_family ?? '').trim() || 'Microsoft YaHei UI';
  root.style.setProperty(
    '--ctx-font-family',
    `"${fontFamily}", "Microsoft YaHei UI", Inter, ui-sans-serif, system-ui, sans-serif`,
  );

  const fontSize = Math.min(22, Math.max(12, ui.font_size ?? 15));
  root.style.setProperty('--ctx-font-size', `${fontSize}px`);
}
