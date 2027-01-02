import { create } from 'zustand';
import { api } from '../lib/api';
import type { UpdateInfo } from '../lib/types';

interface UpdaterState {
  info: UpdateInfo;
  setInfo: (info: UpdateInfo) => void;
  refresh: () => Promise<void>;
}

const DEFAULT_INFO: UpdateInfo = {
  state: 'idle',
  kind: 'none',
  currentVersion: '',
};

export const useUpdaterStore = create<UpdaterState>((set) => ({
  info: DEFAULT_INFO,
  setInfo: (info) => set({ info }),
  refresh: async () => {
    try {
      const info = await api.updaterStatus();
      set({ info });
    } catch {
      // Ignore updater status errors during startup
    }
  },
}));
