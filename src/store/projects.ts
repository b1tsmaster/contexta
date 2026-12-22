import { create } from 'zustand';
import { api } from '../lib/api';
import type { ProjectView, RepoView } from '../lib/types';

interface ProjectsState {
  projects: ProjectView[];
  ungrouped: RepoView[];
  loaded: boolean;
  initializingRepos: Record<string, string>;
  refresh: () => Promise<void>;
  setRepoProgress: (repoId: string, stage: string, message: string) => void;
}

export const useProjectsStore = create<ProjectsState>((set) => ({
  projects: [],
  ungrouped: [],
  loaded: false,
  initializingRepos: {},
  refresh: async () => {
    const res = await api.listProjects();
    set({ projects: res.projects, ungrouped: res.ungrouped, loaded: true });
  },
  setRepoProgress: (repoId, stage, message) =>
    set((s) => {
      const next = { ...s.initializingRepos };
      if (stage === 'done' || stage === 'error') {
        delete next[repoId];
      } else {
        next[repoId] = message;
      }
      return { initializingRepos: next };
    }),
}));
