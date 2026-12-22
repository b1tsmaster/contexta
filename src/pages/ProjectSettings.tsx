import { useState } from 'react';
import { useNavigate, useParams } from 'react-router';
import { api } from '../lib/api';
import { useProjectsStore } from '../store/projects';

export function ProjectSettings() {
  const { slug = '' } = useParams();
  const navigate = useNavigate();
  const { projects, ungrouped, refresh } = useProjectsStore();
  const project = projects.find((p) => p.slug === slug);
  const [name, setName] = useState(project?.name ?? '');
  const [saved, setSaved] = useState(false);

  if (!project) {
    return <div className="p-8 text-sm text-slate-500">项目不存在。</div>;
  }

  const handleRename = async () => {
    if (!name.trim()) return;
    await api.renameProject(project.slug, name.trim());
    await refresh();
    setSaved(true);
    setTimeout(() => setSaved(false), 1500);
  };

  const handleDelete = async () => {
    await api.deleteProject(project.slug);
    await refresh();
    navigate('/foundation');
  };

  return (
    <div className="mx-auto max-w-2xl space-y-6 p-6">
      <div className="flex items-center justify-between">
        <h1 className="text-lg font-semibold">项目设置 · {project.name}</h1>
        <button
          onClick={() => navigate(`/project/${project.slug}`)}
          className="rounded border border-slate-300 px-3 py-1 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
        >
          返回项目
        </button>
      </div>

      <section className="space-y-3 rounded-lg border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
        <h2 className="text-sm font-medium">项目名称</h2>
        <div className="flex gap-2">
          <input
            value={name}
            onChange={(e) => setName(e.target.value)}
            className="flex-1 rounded border border-slate-300 bg-transparent px-3 py-1.5 text-sm outline-none focus:border-blue-500 dark:border-slate-700"
          />
          <button
            onClick={() => void handleRename()}
            className="rounded bg-blue-600 px-3 py-1.5 text-xs text-white hover:bg-blue-700"
          >
            {saved ? '已保存' : '保存'}
          </button>
        </div>
      </section>

      <section className="space-y-3 rounded-lg border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
        <h2 className="text-sm font-medium">已关联仓库</h2>
        {project.repos.length === 0 ? (
          <p className="text-xs text-slate-400">暂无关联仓库</p>
        ) : (
          <ul className="space-y-2">
            {project.repos.map((r) => (
              <li key={r.id} className="flex items-center justify-between rounded bg-slate-50 px-3 py-2 text-xs dark:bg-slate-800">
                <div>
                  <span className="font-medium">{r.name}</span>
                  <span className="ml-2 font-mono text-slate-400">{r.path}</span>
                </div>
                <button
                  onClick={() => void api.detachRepo(project.slug, r.id).then(refresh)}
                  className="text-red-600 hover:underline dark:text-red-400"
                >
                  移除
                </button>
              </li>
            ))}
          </ul>
        )}

        {ungrouped.length > 0 && (
          <div className="pt-2 border-t border-slate-200 dark:border-slate-800">
            <p className="mb-2 text-xs text-slate-500">添加未分组仓库：</p>
            <div className="flex flex-wrap gap-2">
              {ungrouped.map((r) => (
                <button
                  key={r.id}
                  onClick={() => void api.attachRepo(project.slug, r.id).then(refresh)}
                  className="rounded border border-slate-300 px-2.5 py-1 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
                >
                  + {r.name}
                </button>
              ))}
            </div>
          </div>
        )}
      </section>

      <section className="rounded-lg border border-red-200 bg-red-50/50 p-4 dark:border-red-900 dark:bg-red-950/20">
        <h2 className="text-sm font-medium text-red-700 dark:text-red-300">删除项目</h2>
        <p className="mt-1 text-xs text-slate-500">
          项目目录会移动到 <code>~/.contexta/trash/</code>，不会删除关联的 git 仓库。
        </p>
        <button
          onClick={() => void handleDelete()}
          className="mt-3 rounded bg-red-600 px-3 py-1.5 text-xs text-white hover:bg-red-700"
        >
          删除此项目
        </button>
      </section>
    </div>
  );
}
