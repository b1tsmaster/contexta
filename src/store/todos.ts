import { create } from 'zustand';
import { api } from '../lib/api';
import type { Todo, TodoFilter } from '../lib/types';

interface TodosState {
  todos: Todo[];
  loading: boolean;
  lastFilter: TodoFilter | null;
  fetch: (filter: TodoFilter) => Promise<void>;
  refresh: () => Promise<void>;
}

export const useTodosStore = create<TodosState>((set, get) => ({
  todos: [],
  loading: false,
  lastFilter: null,
  fetch: async (filter) => {
    set({ loading: true, lastFilter: filter });
    try {
      const todos = await api.listTodos(filter);
      set({ todos, loading: false });
    } catch {
      set({ loading: false });
    }
  },
  refresh: async () => {
    const f = get().lastFilter;
    if (f) {
      const todos = await api.listTodos(f);
      set({ todos });
    }
  },
}));
