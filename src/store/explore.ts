import { create } from 'zustand';
import { api } from '../lib/api';
import type { ExploreEvent, ExploreSession } from '../lib/types';

const MAX_EVENTS = 200;

interface ExploreState {
  sessions: Record<string, ExploreSession>;
  order: string[];
  loaded: boolean;
  loadSessions: () => Promise<void>;
  pushEvent: (ev: ExploreEvent) => void;
  ensurePlaceholder: (repoId: string, repoName: string) => void;
}

export const useExploreStore = create<ExploreState>((set) => ({
  sessions: {},
  order: [],
  loaded: false,

  loadSessions: async () => {
    try {
      const list = await api.getExploreSessions();
      const map: Record<string, ExploreSession> = {};
      const order: string[] = [];
      for (const s of list) {
        map[s.repoId] = s;
        order.push(s.repoId);
      }
      set({ sessions: map, order, loaded: true });
    } catch {
      set({ loaded: true });
    }
  },

  ensurePlaceholder: (repoId, repoName) =>
    set((state) => {
      if (state.sessions[repoId]) return state;
      const next: ExploreSession = {
        repoId,
        repoName,
        sourceKind: '',
        status: 'running',
        phase: 'profiling',
        startedAt: new Date().toISOString(),
        events: [],
        writtenUris: [],
      };
      return {
        sessions: { ...state.sessions, [repoId]: next },
        order: [repoId, ...state.order.filter((id) => id !== repoId)],
      };
    }),

  pushEvent: (ev) =>
    set((state) => {
      const existing = state.sessions[ev.repoId];
      const base: ExploreSession = existing ?? {
        repoId: ev.repoId,
        repoName: ev.repoId,
        sourceKind: '',
        status: 'running',
        phase: ev.phase,
        startedAt: ev.timestamp,
        events: [],
        writtenUris: [],
      };

      const isRestart =
        existing && existing.status !== 'running' && ev.phase === 'profiling' && ev.kind === 'stage';
      const prevEvents = isRestart ? [] : base.events;
      const events =
        prevEvents.length >= MAX_EVENTS
          ? [...prevEvents.slice(prevEvents.length - MAX_EVENTS + 1), ev]
          : [...prevEvents, ev];

      let status: ExploreSession['status'] = isRestart ? 'running' : base.status;
      let finishedAt = isRestart ? undefined : base.finishedAt;
      let writtenUris = isRestart ? [] : base.writtenUris;
      let error = isRestart ? undefined : base.error;

      if (ev.kind === 'done') {
        status = 'done';
        finishedAt = ev.timestamp;
        writtenUris = ev.detail
          .split('\n')
          .map((s) => s.trim())
          .filter(Boolean);
      } else if (ev.kind === 'error' && ev.phase === 'error') {
        status = 'error';
        finishedAt = ev.timestamp;
        error = ev.detail;
      }

      const nextSession: ExploreSession = {
        ...base,
        status,
        phase: ev.phase,
        step: ev.step ?? (isRestart ? undefined : base.step),
        maxSteps: ev.maxSteps ?? (isRestart ? undefined : base.maxSteps),
        startedAt: isRestart ? ev.timestamp : base.startedAt,
        finishedAt,
        events,
        writtenUris,
        error,
      };

      const order = [ev.repoId, ...state.order.filter((id) => id !== ev.repoId)];
      return {
        sessions: { ...state.sessions, [ev.repoId]: nextSession },
        order,
      };
    }),
}));
