#![forbid(unsafe_op_in_unsafe_fn)]
//! Local game discovery, verified content storage and transactional BepInEx deployment.
//!
//! No function in this crate starts or stops the game.  In particular, deployment
//! surfaces file-in-use errors instead of trying to guess whether the game is running.

pub mod archive;
pub mod artifact;
pub mod discovery;
pub mod error;
pub mod ledger;
pub mod manager;
pub mod package;
pub mod paths;
mod secure;
pub mod store;
mod transaction;

pub use artifact::{
    ArtifactDownload, ArtifactFetcher, ArtifactRequest, DownloadProgress, HttpArtifactFetcher,
};
pub use discovery::{
    manually_validate_game_root, BepInExStatus, DiscoveryIssue, DiscoveryReport, GameCandidate,
    RegistryView, SteamDiscovery,
};
pub use error::{LocalError, Result};
pub use ledger::{
    adopt_manual_installation, FileHealth, FileOwnership, InstalledMod, InstalledRuntime,
    ModHealth, RegisteredVersion, RuntimeHealth,
};
pub use manager::{
    DeploymentImpact, DeploymentOptions, DeploymentPlan, DeploymentReceipt, ImpactKind,
    LocalManager, PackageKind, PlannedPackage,
};
pub use package::{ExpectedFile, PackageLimits, PackageManifest, PreparedPackage, VersionedRule};
pub use store::{
    FileBackup, InstanceKey, InstanceState, LocalStore, MetadataCache, Settings, StorePaths,
};
pub use transaction::GameChangeLock;
