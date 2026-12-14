//! Archive verification is intentionally delegated to `annw-mod-core` so registry,
//! CLI and desktop agree on ZIP bombs, duplicate paths, path escapes and hashes.

pub use annw_mod_core::{verify_zip_archive, verify_zip_archive_to_temp, ArchiveLimits};

use crate::error::Result;
use crate::package::{PackageLimits, PackageManifest, PreparedPackage};
use std::path::Path;

pub fn prepare_verified_archive(
    archive: &Path,
    manifest: PackageManifest,
    limits: &PackageLimits,
    temporary_parent: &Path,
) -> Result<PreparedPackage> {
    PreparedPackage::open(archive, manifest, limits, temporary_parent)
}
