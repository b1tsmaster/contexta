import { create } from 'zustand';
import { api } from '../lib/api';
import type { DownloadProgress, LlmStatus, LocalAssetsStatus } from '../lib/types';

interface LlmState {
  status: LlmStatus;
  assets: LocalAssetsStatus | null;
  download: DownloadProgress | null;
  setStatus: (s: LlmStatus) => void;
  setDownload: (p: DownloadProgress | null) => void;
  refresh: () => Promise<void>;
  refreshAssets: () => Promise<void>;
}

export const useLlmStore = create<LlmState>((set) => ({
  status: { state: 'stopped' },
  assets: null,
  download: null,
  setStatus: (status) => set({ status }),
  setDownload: (download) => set({ download }),
  refresh: async () => {
    const status = await api.llmStatus();
    set({ status });
  },
  refreshAssets: async () => {
    const assets = await api.checkLocalAssets();
    set({ assets });
  },
}));
