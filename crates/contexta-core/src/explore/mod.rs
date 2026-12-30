pub mod profile;

#[cfg(feature = "explore")]
pub mod plan;
#[cfg(feature = "explore")]
pub mod runner;
#[cfg(feature = "explore")]
pub mod tools;

pub use profile::{profile_folder, FolderKind, FolderProfile};

#[cfg(feature = "explore")]
pub use plan::{
    apply_explore_plan, load_explore_state, save_explore_state, ExploreDocDraft, ExplorePlan,
    ExploreState, MAX_DYNAMIC_DOCS,
};
#[cfg(feature = "explore")]
pub use runner::{
    EmbeddedExploreBackend, ExploreBackend, ExploreContext, ExploreEvent, ExploreOutput,
    ExploreRunnerOptions,
};

pub fn explore_enabled() -> bool {
    cfg!(feature = "explore")
}
