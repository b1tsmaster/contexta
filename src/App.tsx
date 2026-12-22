import { useEffect } from 'react';
import { HashRouter, Navigate, Route, Routes } from 'react-router';
import { api } from './lib/api';
import { subscribeEvents } from './lib/events';
import { useProjectsStore } from './store/projects';
import { useLlmStore } from './store/llm';
import { Sidebar } from './components/Sidebar';
import { LocalModelBanner } from './components/LocalModelBanner';
import { UpdateModal } from './components/UpdateModal';
import { ProjectHome } from './pages/ProjectHome';
import { ProjectSettings } from './pages/ProjectSettings';
import { FoundationPage } from './pages/FoundationPage';
import { UngroupedPage } from './pages/UngroupedPage';
import { SettingsPage, applyTheme } from './pages/SettingsPage';
import { Onboarding } from './pages/Onboarding';
import './App.css';

function HomeRedirect() {
  const { projects, loaded } = useProjectsStore();
  if (!loaded) return <div className="p-8 text-sm text-slate-400">加载中…</div>;
  if (projects.length === 0) return <Navigate to="/onboarding" replace />;
  return <Navigate to={`/project/${projects[0].slug}`} replace />;
}

function AppShell() {
  const refreshProjects = useProjectsStore((s) => s.refresh);
  const setRepoProgress = useProjectsStore((s) => s.setRepoProgress);
  const setLlmStatus = useLlmStore((s) => s.setStatus);
  const setDownload = useLlmStore((s) => s.setDownload);
  const refreshLlm = useLlmStore((s) => s.refresh);
  const refreshAssets = useLlmStore((s) => s.refreshAssets);

  useEffect(() => {
    void refreshProjects();
    void refreshLlm();
    void refreshAssets();
    void api.getConfig().then((cfg) => applyTheme(cfg.ui.theme));

    let unlisten: (() => void) | undefined;
    void subscribeEvents({
      onRegistryChanged: () => void refreshProjects(),
      onInboxChanged: () => {
        void refreshProjects();
        window.dispatchEvent(new Event('contexta:reload-view'));
      },
      onKbChanged: () => {
        window.dispatchEvent(new Event('contexta:reload-view'));
      },
      onLlmStatus: (s) => setLlmStatus(s),
      onDownloadProgress: (p) => {
        setDownload(p);
        if (p.status === 'done') {
          void refreshAssets();
        }
      },
      onJobProgress: (p) => {
        const rid = p.kind.startsWith('repo_init:') ? p.kind.slice('repo_init:'.length) : p.kind;
        setRepoProgress(rid, p.stage, p.message);
      },
    }).then((fn) => {
      unlisten = fn;
    });

    return () => unlisten?.();
  }, [refreshProjects, refreshLlm, refreshAssets, setLlmStatus, setDownload, setRepoProgress]);

  return (
    <Routes>
      <Route path="/onboarding" element={<Onboarding />} />
      <Route
        path="*"
        element={
          <div className="flex h-screen w-screen overflow-hidden bg-slate-50 text-slate-900 dark:bg-slate-950 dark:text-slate-100">
            <Sidebar />
            <div className="flex flex-1 min-w-0 flex-col overflow-hidden">
              <LocalModelBanner />
              <div className="flex-1 min-w-0 overflow-hidden">
                <Routes>
                  <Route path="/" element={<HomeRedirect />} />
                  <Route path="/project/:slug" element={<ProjectHome />} />
                  <Route path="/project/:slug/settings" element={<ProjectSettings />} />
                  <Route path="/foundation" element={<FoundationPage />} />
                  <Route path="/ungrouped" element={<UngroupedPage />} />
                  <Route path="/settings" element={<SettingsPage />} />
                </Routes>
              </div>
            </div>
            <UpdateModal />
          </div>
        }
      />
    </Routes>
  );
}

export default function App() {
  return (
    <HashRouter>
      <AppShell />
    </HashRouter>
  );
}
