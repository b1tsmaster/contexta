import { create } from 'zustand';
import { api } from '../lib/api';
import { applyUiPreferences } from '../lib/theme';
import type { Config } from '../lib/types';

export const FOUNDATION_KEY = '__foundation__';

interface UiState {
  activeProject: string; // FOUNDATION_KEY or project slug
  config: Config | null;
  paletteOpen: boolean;
  setActiveProject: (key: string) => void;
  setPaletteOpen: (open: boolean) => void;
  togglePalette: () => void;
  loadConfig: () => Promise<Config>;
  updateConfig: (next: Config) => Promise<void>;
}

export const useUiStore = create<UiState>((set) => ({
  activeProject: FOUNDATION_KEY,
  config: null,
  paletteOpen: false,
  setActiveProject: (key) => set({ activeProject: key }),
  setPaletteOpen: (open) => set({ paletteOpen: open }),
  togglePalette: () => set((s) => ({ paletteOpen: !s.paletteOpen })),
  loadConfig: async () => {
    const cfg = await api.getConfig();
    applyUiPreferences(cfg.ui);
    set({ config: cfg });
    return cfg;
  },
  updateConfig: async (next) => {
    applyUiPreferences(next.ui);
    set({ config: next });
    await api.saveConfig(next);
  },
}));
