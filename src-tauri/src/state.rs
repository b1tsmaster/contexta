use contexta_core::paths::Home;

use crate::index_worker::IndexService;
use crate::jobs::explore::ExploreSessionStore;
use crate::jobs::JobQueue;
use crate::llm::download::DownloadManager;
use crate::llm::runtime::LlmRuntime;
use crate::mcp_http::EmbeddedMcpServer;
use crate::updater::UpdaterState;

#[derive(Clone)]
pub struct AppState {
    pub home: Home,
    pub index: IndexService,
    pub llm: LlmRuntime,
    pub downloads: DownloadManager,
    pub mcp_http: EmbeddedMcpServer,
    pub updater: UpdaterState,
    pub jobs: JobQueue,
    pub explore_sessions: ExploreSessionStore,
}
