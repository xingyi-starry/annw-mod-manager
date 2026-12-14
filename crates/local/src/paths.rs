use crate::error::{IoResultExt, LocalError, Result};
use crate::package::PackageKind;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeTarget {
    pub relative: String,
    pub absolute: PathBuf,
}

/// Converts an install path to the canonical slash-separated ledger representation.
/// Both separators and drive/UNC/prefix components are rejected to avoid platform ambiguity.
pub fn normalize_relative_path(value: &str) -> Result<String> {
    if value.is_empty() || value.len() > 900 || value.as_bytes().contains(&0) {
        return Err(unsafe_path(
            value,
            "empty, NUL-containing or overlong relative path",
        ));
    }
    if value.contains('\\') {
        return Err(unsafe_path(
            value,
            "backslashes are not portable install separators",
        ));
    }
    if value.starts_with('/') {
        return Err(unsafe_path(value, "absolute path"));
    }
    let mut components = Vec::new();
    for component in value.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(unsafe_path(value, "empty, . or .. component"));
        }
        if component.ends_with([' ', '.']) {
            return Err(unsafe_path(value, "trailing Windows dot/space"));
        }
        if component.contains(['<', '>', ':', '"', '|', '?', '*'])
            || component.chars().any(char::is_control)
        {
            return Err(unsafe_path(value, "reserved Windows character"));
        }
        if is_reserved_windows_name(component) {
            return Err(unsafe_path(value, "reserved Windows device name"));
        }
        let logical = Path::new(component);
        if logical
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(unsafe_path(value, "non-normal component"));
        }
        components.push(component);
    }
    Ok(components.join("/"))
}

fn is_reserved_windows_name(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component);
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || upper
            .strip_prefix("COM")
            .or_else(|| upper.strip_prefix("LPT"))
            .is_some_and(|suffix| {
                matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            })
}

pub fn collision_key(relative: &str) -> String {
    #[cfg(windows)]
    {
        relative.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        relative.to_string()
    }
}

pub fn is_allowed_install_path(relative: &str, kind: PackageKind) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    match kind {
        PackageKind::Mod => {
            parts.len() >= 3
                && parts[0].eq_ignore_ascii_case("BepInEx")
                && matches!(
                    parts[1].to_ascii_lowercase().as_str(),
                    "plugins" | "patchers" | "config"
                )
        }
        PackageKind::Runtime => {
            (parts.len() >= 3
                && parts[0].eq_ignore_ascii_case("BepInEx")
                && parts[1].eq_ignore_ascii_case("core"))
                || (parts.len() == 1
                    && matches!(
                        parts[0].to_ascii_lowercase().as_str(),
                        "winhttp.dll" | "doorstop_config.ini" | ".doorstop_version"
                    ))
        }
    }
}

pub fn safe_target(game_root: &Path, relative: &str, kind: PackageKind) -> Result<SafeTarget> {
    let relative = normalize_relative_path(relative)?;
    if !is_allowed_install_path(&relative, kind) {
        return Err(unsafe_path(
            relative,
            format!("path is outside the allowed {kind:?} payload roots"),
        ));
    }
    ensure_game_root_safe(game_root)?;
    let absolute = game_root.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
    ensure_no_reparse_between(game_root, &absolute)?;
    ensure_contained(game_root, &absolute)?;
    Ok(SafeTarget { relative, absolute })
}

pub fn safe_existing_ledger_target(game_root: &Path, relative: &str) -> Result<PathBuf> {
    let relative = normalize_relative_path(relative)?;
    ensure_game_root_safe(game_root)?;
    let absolute = game_root.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
    ensure_no_reparse_between(game_root, &absolute)?;
    ensure_contained(game_root, &absolute)?;
    Ok(absolute)
}

pub fn ensure_game_root_safe(game_root: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(game_root).at(game_root)?;
    if !metadata.is_dir() {
        return Err(unsafe_path(
            game_root.display().to_string(),
            "not a directory",
        ));
    }
    // Check the root itself, its ancestors, and directory junctions. Canonicalization
    // alone is insufficient: it silently follows a junction and can hide an escape.
    let mut current = Some(game_root);
    while let Some(path) = current {
        match fs::symlink_metadata(path) {
            Ok(metadata) => reject_reparse(&metadata, path)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(LocalError::Io {
                    path: path.to_path_buf(),
                    source: e,
                })
            }
        }
        current = path.parent();
    }
    Ok(())
}

fn ensure_no_reparse_between(game_root: &Path, absolute: &Path) -> Result<()> {
    let relative = absolute.strip_prefix(game_root).map_err(|_| {
        unsafe_path(
            absolute.display().to_string(),
            "target is lexically outside game root",
        )
    })?;
    let mut current = game_root.to_path_buf();
    for component in relative.components() {
        current.push(component.as_os_str());
        match fs::symlink_metadata(&current) {
            Ok(metadata) => reject_reparse(&metadata, &current)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Later ancestors cannot exist if this one does not, but keeping the
                // checks catches malformed input and races after directory creation.
            }
            Err(e) => {
                return Err(LocalError::Io {
                    path: current,
                    source: e,
                })
            }
        }
    }
    Ok(())
}

fn reject_reparse(metadata: &fs::Metadata, path: &Path) -> Result<()> {
    if metadata.file_type().is_symlink() {
        return Err(unsafe_path(
            path.display().to_string(),
            "symbolic link/reparse point",
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(unsafe_path(
                path.display().to_string(),
                "junction or other Windows reparse point",
            ));
        }
    }
    Ok(())
}

fn ensure_contained(game_root: &Path, target: &Path) -> Result<()> {
    let canonical_root = fs::canonicalize(game_root).at(game_root)?;
    let mut ancestor = target;
    let canonical_ancestor = loop {
        match fs::canonicalize(ancestor) {
            Ok(path) => break path,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                ancestor = ancestor.parent().ok_or_else(|| {
                    unsafe_path(target.display().to_string(), "no existing ancestor")
                })?;
            }
            Err(source) => {
                return Err(LocalError::Io {
                    path: ancestor.to_path_buf(),
                    source,
                })
            }
        }
    };
    if !path_starts_with(&canonical_ancestor, &canonical_root)
        && !paths_equal(&canonical_ancestor, &canonical_root)
    {
        return Err(unsafe_path(
            target.display().to_string(),
            "canonical target escapes game root",
        ));
    }
    // On Windows also compare prefixes to avoid short/long names and casing surprises;
    // strip_prefix has already rejected drive/UNC transitions.
    #[cfg(windows)]
    if canonical_root
        .to_string_lossy()
        .parse::<PathBuf>()
        .ok()
        .and_then(|_| target.to_str().map(str::to_string))
        .is_none()
    {
        return Err(unsafe_path(
            target.display().to_string(),
            "invalid Windows path",
        ));
    }
    Ok(())
}

fn path_starts_with(path: &Path, base: &Path) -> bool {
    #[cfg(windows)]
    {
        path.to_string_lossy().to_lowercase().starts_with(&format!(
            "{}\\",
            base.to_string_lossy().trim_end_matches('\\').to_lowercase()
        ))
    }
    #[cfg(not(windows))]
    {
        path.starts_with(base)
    }
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn unsafe_path(path: impl Into<String>, reason: impl Into<String>) -> LocalError {
    LocalError::UnsafePath {
        path: PathBuf::from(path.into()),
        reason: reason.into(),
    }
}
