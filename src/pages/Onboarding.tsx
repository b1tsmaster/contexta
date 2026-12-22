import { useEffect, useState } from 'react';
import { useNavigate } from 'react-router';
import { open } from '@tauri-apps/plugin-dialog';
import { api } from '../lib/api';
import type { AppInfo, McpSnippets } from '../lib/types';
import { useProjectsStore } from '../store/projects';

export function Onboarding() {
  const navigate = useNavigate();
  const refresh = useProjectsStore((s) => s.refresh);
  const [step, setStep] = useState(0);
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [projName, setProjName] = useState('');
  const [createdSlug, setCreatedSlug] = useState<string | null>(null);
  const [snippets, setSnippets] = useState<McpSnippets | null>(null);

  useEffect(() => {
    void api.getAppInfo().then(setInfo);
    void api.getMcpSnippets().then(setSnippets);
  }, []);

  const createProjectAndNext = async () => {
    if (projName.trim() && !createdSlug) {
      const p = await api.createProject(projName.trim());
      setCreatedSlug(p.slug);
      await refresh();
    }
    setStep(2);
  };

  const addRepo = async () => {
    if (!createdSlug) return;
    const selected = await open({ directory: true, multiple: false, title: '选择 Git 仓库目录' });
    if (typeof selected === 'string') {
      await api.addRepo(selected, createdSlug);
      await refresh();
    }
  };

  return (
    <div className="flex h-screen items-center justify-center bg-slate-50 p-6 dark:bg-slate-950">
      <div className="w-full max-w-xl rounded-xl border border-slate-200 bg-white p-8 shadow-sm dark:border-slate-800 dark:bg-slate-900">
        {step === 0 && (
          <div className="space-y-4">
            <h1 className="text-2xl font-bold">欢迎使用 Contexta</h1>
            <p className="text-sm text-slate-600 dark:text-slate-400">
              面向 AI Agent 的跨项目知识库。大模型通过 MCP 读写知识，本地小模型在后台辅助整理，你通过待办和知识墙掌握全局。
            </p>
            {info && (
              <p className="rounded bg-slate-100 px-3 py-2 font-mono text-xs dark:bg-slate-800">
                数据目录：{info.home}
              </p>
            )}
            <button
              onClick={() => setStep(1)}
              className="rounded-md bg-blue-600 px-5 py-2 text-sm font-medium text-white hover:bg-blue-700"
            >
              开始配置 →
            </button>
          </div>
        )}

        {step === 1 && (
          <div className="space-y-4">
            <h2 className="text-lg font-semibold">创建第一个项目</h2>
            <input
              value={projName}
              onChange={(e) => setProjName(e.target.value)}
              placeholder="例如：Contexta 全家桶"
              className="w-full rounded border border-slate-300 bg-transparent px-3 py-2 text-sm outline-none focus:border-blue-500 dark:border-slate-700"
            />
            {createdSlug && (
              <button
                onClick={() => void addRepo()}
                className="rounded border border-slate-300 px-3 py-1.5 text-xs hover:bg-slate-100 dark:border-slate-700"
              >
                + 添加 Git 仓库
              </button>
            )}
            <div className="flex justify-end gap-2 pt-2">
              <button onClick={() => setStep(2)} className="px-4 py-2 text-xs text-slate-500">
                跳过
              </button>
              <button
                onClick={() => void createProjectAndNext()}
                className="rounded-md bg-blue-600 px-4 py-2 text-xs font-medium text-white hover:bg-blue-700"
              >
                下一步
              </button>
            </div>
          </div>
        )}

        {step === 2 && snippets && (
          <div className="space-y-4">
            <h2 className="text-lg font-semibold">接入 AI Agent（可选）</h2>
            <p className="text-xs text-slate-500">稍后也可以在「设置 → MCP 接入」中随时查看和复制。</p>
            <pre className="overflow-x-auto rounded bg-slate-950 p-3 font-mono text-[11px] text-slate-200">
              {snippets.claudeCode}
            </pre>
            <div className="flex justify-between pt-2">
              <button
                onClick={() => navigate('/settings')}
                className="rounded border border-slate-300 px-3 py-2 text-xs dark:border-slate-700"
              >
                去配置本地模型
              </button>
              <button
                onClick={() => navigate(createdSlug ? `/project/${createdSlug}` : '/foundation')}
                className="rounded-md bg-blue-600 px-4 py-2 text-xs font-medium text-white hover:bg-blue-700"
              >
                进入 Contexta
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
