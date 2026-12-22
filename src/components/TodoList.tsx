import type { Todo } from '../lib/types';
import { TodoCard } from './TodoCard';

interface TodoListProps {
  todos: Todo[];
  onOpenUri: (uri: string) => void;
  onResolved: () => void;
  onSkipToWall?: () => void;
}

export function TodoList({ todos, onOpenUri, onResolved, onSkipToWall }: TodoListProps) {
  return (
    <div className="space-y-4">
      <div className="flex items-center justify-between">
        <p className="text-sm text-slate-600 dark:text-slate-400">
          还有 <strong className="text-slate-900 dark:text-slate-100">{todos.length}</strong> 件事需要你确认
        </p>
        {onSkipToWall && (
          <button
            onClick={onSkipToWall}
            className="rounded-md border border-slate-300 px-3 py-1 text-xs font-medium hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
          >
            直接看知识墙 →
          </button>
        )}
      </div>

      <div className="space-y-3">
        {todos.map((t) => (
          <TodoCard key={t.id} todo={t} onOpenUri={onOpenUri} onResolved={onResolved} />
        ))}
      </div>
    </div>
  );
}
