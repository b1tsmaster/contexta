import { useEffect } from 'react';
import { HashRouter, Navigate, Route, Routes } from 'react-router';
import { subscribeEvents } from './lib/events';
import { useProjectsStore } from './store/projects';
import { useExploreStore } from './store/explore';
import { useLlmStore } from './store/llm';
import { useUiStore } from './store/ui';
import { useUpdaterStore } from './store/updater';
import { UpdateModal } from './components/UpdateModal';
import { CommandPalette } from './components/CommandPalette';
import { HomePage } from './pages/HomePage';
import { DocPage } from './pages/DocPage';
import { ScopeDetailPage } from './pages/ScopeDetailPage';
import { SettingsPage } from './pages/SettingsPage';
import { ExploringPage } from './pages/ExploringPage';
import './App.css';

function AppShell() {
  const refreshProjects = useProjectsStore((s) => s.refresh);
  const setRepoProgress = useProjectsStore((s) => s.setRepoProgress);
  const loadExploreSessions = useExploreStore((s) => s.loadSessions);
  const pushExploreEvent = useExploreStore((s) => s.pushEvent);
  const setLlmStatus = useLlmStore((s) => s.setStatus);
  const setDownload = useLlmStore((s) => s.setDownload);
  const refreshLlm = useLlmStore((s) => s.refresh);
  const refreshAssets = useLlmStore((s) => s.refreshAssets);
  const loadConfig = useUiStore((s) => s.loadConfig);
  const setUpdaterInfo = useUpdaterStore((s) => s.setInfo);
  const refreshUpdater = useUpdaterStore((s) => s.refresh);

  useEffect(() => {
    void refreshProjects();
    void loadExploreSessions();
    void refreshLlm();
    void refreshAssets();
    void loadConfig();
    void refreshUpdater();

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
        const rid = p.kind.startsWith('repo_init:')
          ? p.kind.slice('repo_init:'.length)
          : p.kind;
        setRepoProgress(rid, p.stage, p.message);
      },
      onExploreEvent: (ev) => {
        pushExploreEvent(ev);
      },
      onUpdaterStatus: (info) => {
        setUpdaterInfo(info);
      },
      onUpdaterReady: (info) => {
        setUpdaterInfo(info);
      },
    }).then((fn) => {
      unlisten = fn;
    });

    return () => unlisten?.();
  }, [
    refreshProjects,
    loadExploreSessions,
    pushExploreEvent,
    refreshLlm,
    refreshAssets,
    loadConfig,
    setLlmStatus,
    setDownload,
    setRepoProgress,
    setUpdaterInfo,
    refreshUpdater,
  ]);

  return (
    <>
      <Routes>
        <Route path="/" element={<HomePage />} />
        <Route path="/doc" element={<DocPage />} />
        <Route path="/scope" element={<ScopeDetailPage />} />
        <Route path="/exploring" element={<ExploringPage />} />
        <Route path="/settings" element={<SettingsPage />} />
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
      <CommandPalette />
      <UpdateModal />
    </>
  );
}

export default function App() {
  return (
    <HashRouter>
      <AppShell />
    </HashRouter>
  );
}
