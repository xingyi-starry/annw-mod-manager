use crate::error::{LocalError, Result};
use crate::secure::{hash_open_file, AccessIntent, GameRootDir};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const ANNW_APP_ID: &str = "3345550";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistryHive {
    CurrentUser,
    LocalMachine32,
    LocalMachine64,
}

/// Logical registry views: callers never spell WOW6432Node or native registry paths.
pub trait RegistryView: Send + Sync {
    fn read_string(&self, hive: RegistryHive, subkey: &str, value: &str) -> Result<Option<String>>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemRegistryView;

#[cfg(windows)]
impl RegistryView for SystemRegistryView {
    fn read_string(&self, hive: RegistryHive, subkey: &str, value: &str) -> Result<Option<String>> {
        use winreg::enums::*;
        use winreg::RegKey;
        let (root, flags) = match hive {
            RegistryHive::CurrentUser => (RegKey::predef(HKEY_CURRENT_USER), KEY_READ),
            RegistryHive::LocalMachine32 => (
                RegKey::predef(HKEY_LOCAL_MACHINE),
                KEY_READ | KEY_WOW64_32KEY,
            ),
            RegistryHive::LocalMachine64 => (
                RegKey::predef(HKEY_LOCAL_MACHINE),
                KEY_READ | KEY_WOW64_64KEY,
            ),
        };
        match root.open_subkey_with_flags(subkey, flags) {
            Ok(key) => match key.get_value::<String, _>(value) {
                Ok(value) => Ok(Some(value)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(LocalError::Registry(format!("{subkey}\\{value}: {e}"))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(LocalError::Registry(format!("{subkey}: {e}"))),
        }
    }
}

#[cfg(not(windows))]
impl RegistryView for SystemRegistryView {
    fn read_string(
        &self,
        _hive: RegistryHive,
        _subkey: &str,
        _value: &str,
    ) -> Result<Option<String>> {
        Ok(None)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BepInExStatus {
    pub installed: bool,
    pub complete: bool,
    pub version: Option<String>,
    pub missing_components: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GameCandidate {
    pub game_root: PathBuf,
    pub library_root: Option<PathBuf>,
    pub app_id: Option<String>,
    pub install_dir: Option<String>,
    pub assembly_sha256: String,
    pub bepinex: BepInExStatus,
    pub steam_state_flags: Option<u32>,
    /// StateFlags bit 4 means an update is required; it is informational and does
    /// not prevent the user from inspecting this otherwise valid installation.
    pub state_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveryIssue {
    pub location: PathBuf,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscoveryReport {
    pub candidates: Vec<GameCandidate>,
    pub issues: Vec<DiscoveryIssue>,
}

#[derive(Debug, Clone)]
pub struct SteamDiscovery<R = SystemRegistryView> {
    registry: R,
}

impl Default for SteamDiscovery<SystemRegistryView> {
    fn default() -> Self {
        Self {
            registry: SystemRegistryView,
        }
    }
}

impl<R: RegistryView> SteamDiscovery<R> {
    pub fn new(registry: R) -> Self {
        Self { registry }
    }

    pub fn steam_roots(&self) -> (Vec<PathBuf>, Vec<DiscoveryIssue>) {
        let mut roots = Vec::new();
        let mut issues = Vec::new();
        let registry_locations = [
            (
                RegistryHive::CurrentUser,
                r"Software\Valve\Steam",
                "SteamPath",
            ),
            (
                RegistryHive::LocalMachine32,
                r"Software\Valve\Steam",
                "InstallPath",
            ),
            (
                RegistryHive::LocalMachine64,
                r"Software\Valve\Steam",
                "InstallPath",
            ),
        ];
        for (hive, key, value) in registry_locations {
            match self.registry.read_string(hive, key, value) {
                Ok(Some(path)) if !path.trim().is_empty() => roots.push(PathBuf::from(path)),
                Ok(_) => {}
                Err(error) => issues.push(DiscoveryIssue {
                    location: PathBuf::from(key),
                    message: error.to_string(),
                }),
            }
        }
        #[cfg(windows)]
        if let Some(program_files) = std::env::var_os("ProgramFiles(x86)") {
            roots.push(PathBuf::from(program_files).join("Steam"));
        }
        dedup_paths(&mut roots);
        (roots, issues)
    }

    pub fn discover(&self) -> DiscoveryReport {
        let (roots, issues) = self.steam_roots();
        self.discover_from_roots_with_issues(roots, issues)
    }

    pub fn discover_from_roots(&self, roots: impl IntoIterator<Item = PathBuf>) -> DiscoveryReport {
        self.discover_from_roots_with_issues(roots.into_iter().collect(), Vec::new())
    }

    fn discover_from_roots_with_issues(
        &self,
        roots: Vec<PathBuf>,
        mut issues: Vec<DiscoveryIssue>,
    ) -> DiscoveryReport {
        let mut libraries = Vec::new();
        for root in roots {
            let manifest_locations = [
                root.join("steamapps").join("libraryfolders.vdf"),
                root.join("config").join("libraryfolders.vdf"),
            ];
            for location in manifest_locations {
                match read_library_folders(&location) {
                    Ok(found) => libraries.extend(found),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => issues.push(DiscoveryIssue {
                        location,
                        message: error.to_string(),
                    }),
                }
            }
            // A Steam root is itself a library even if its libraryfolders file is old,
            // absent, or partially corrupt.
            libraries.push(root.join("steamapps"));
        }
        dedup_paths(&mut libraries);
        let mut candidates = Vec::new();
        for steamapps in libraries {
            let manifest = steamapps.join(format!("appmanifest_{ANNW_APP_ID}.acf"));
            if !manifest.is_file() {
                continue;
            }
            match read_app_manifest(&manifest, &steamapps) {
                Ok(Some(candidate)) => candidates.push(candidate),
                Ok(None) => issues.push(DiscoveryIssue {
                    location: manifest,
                    message: "app id, installdir or required game files are invalid".into(),
                }),
                Err(error) => issues.push(DiscoveryIssue {
                    location: manifest,
                    message: error.to_string(),
                }),
            }
        }
        candidates.sort_by(|a, b| a.game_root.cmp(&b.game_root));
        candidates.dedup_by(|a, b| paths_equal(&a.game_root, &b.game_root));
        DiscoveryReport { candidates, issues }
    }
}

pub fn manually_validate_game_root(game_root: &Path) -> Result<GameCandidate> {
    validate_game_candidate(game_root, None, None, None)?.ok_or_else(|| {
        LocalError::InvalidGameRoot {
            path: game_root.to_path_buf(),
            reason: "AnnW.exe, Assembly-CSharp.dll and Mono runtime are required".into(),
        }
    })
}

fn read_app_manifest(path: &Path, steamapps: &Path) -> std::io::Result<Option<GameCandidate>> {
    let text = fs::read_to_string(path)?;
    let document = parse_keyvalues(&text).map_err(std::io::Error::other)?;
    let root = document
        .get("appstate")
        .or_else(|| document.iter().next().map(|(_, node)| node));
    let Some(root) = root else { return Ok(None) };
    let root = match root {
        VdfNode::Object(fields) => fields,
        VdfNode::Scalar(_) => return Ok(None),
    };
    let appid = scalar(root, "appid");
    if appid.as_deref() != Some(ANNW_APP_ID) {
        return Ok(None);
    }
    let Some(install_dir) = scalar(root, "installdir").filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    if Path::new(&install_dir).is_absolute()
        || install_dir.contains('/')
        || install_dir.contains('\\')
        || crate::paths::normalize_relative_path(&install_dir).is_err()
    {
        return Ok(None);
    }
    let mut components = Path::new(&install_dir).components();
    if !matches!(components.next(), Some(std::path::Component::Normal(_)))
        || components.next().is_some()
    {
        return Ok(None);
    }
    let state_flags = scalar(root, "stateflags").and_then(|v| v.parse::<u32>().ok());
    // Common resolves relative to library's steamapps, validating the ACF value rather
    // than trusting an arbitrary path supplied by it.
    let game_root = steamapps.join("common").join(&install_dir);
    validate_game_candidate(
        &game_root,
        steamapps.parent().map(Path::to_path_buf),
        Some(install_dir),
        state_flags,
    )
    .map_err(|error| std::io::Error::other(error.to_string()))
}

fn validate_game_candidate(
    game_root: &Path,
    library_root: Option<PathBuf>,
    install_dir: Option<String>,
    state_flags: Option<u32>,
) -> Result<Option<GameCandidate>> {
    if !game_root.is_dir() {
        return Ok(None);
    }
    // ACF's installdir is only a name. Root/common/file ancestors are opened
    // nofollow and checked as handles before accepting or hashing any game DLL.
    let root = GameRootDir::open(game_root)?;
    let mut assembly = None;
    for relative in [
        "AnnW.exe",
        "AnnW_Data/Managed/Assembly-CSharp.dll",
        "MonoBleedingEdge/EmbedRuntime/mono-2.0-bdwgc.dll",
    ] {
        let Some(file) = root
            .target(relative, false)?
            .open_existing(AccessIntent::Read)?
        else {
            return Ok(None);
        };
        if relative.ends_with("Assembly-CSharp.dll") {
            assembly = Some(hash_open_file(&file)?.sha256);
        }
    }
    let game_root = fs::canonicalize(game_root).unwrap_or_else(|_| game_root.to_path_buf());
    let state_warning = state_flags.filter(|flags| flags & 4 == 0).map(|_| {
        "Steam does not report this installation as complete (bit 4 is absent)".to_string()
    });
    Ok(Some(GameCandidate {
        bepinex: bepinex_status(&game_root),
        game_root,
        library_root,
        app_id: Some(ANNW_APP_ID.into()),
        install_dir,
        assembly_sha256: assembly.expect("required Assembly-CSharp was checked"),
        steam_state_flags: state_flags,
        state_warning,
    }))
}
pub fn bepinex_status(game_root: &Path) -> BepInExStatus {
    let required = [
        "winhttp.dll",
        "doorstop_config.ini",
        ".doorstop_version",
        "BepInEx/core/BepInEx.dll",
    ];
    let missing_components = required
        .iter()
        .filter(|relative| !game_root.join(relative).is_file())
        .map(|relative| (*relative).to_string())
        .collect::<Vec<_>>();
    let installed = required
        .iter()
        .any(|relative| game_root.join(relative).is_file());
    let version = bepinex_dll_version(&game_root.join("BepInEx/core/BepInEx.dll"))
        .or_else(|_| fs::read_to_string(game_root.join("BepInEx/core/BepInEx.dll.version")))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    BepInExStatus {
        installed,
        complete: missing_components.is_empty(),
        version,
        missing_components,
    }
}

#[cfg(windows)]
fn bepinex_dll_version(path: &Path) -> std::io::Result<String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
    };

    let file_name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut ignored = 0_u32;
    // SAFETY: file_name is a live NUL-terminated UTF-16 buffer.
    let size = unsafe { GetFileVersionInfoSizeW(file_name.as_ptr(), &mut ignored) };
    if size == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut data = vec![0_u8; size as usize];
    // SAFETY: data is writable for exactly the advertised size.
    if unsafe { GetFileVersionInfoW(file_name.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let root: Vec<u16> = "\\\0".encode_utf16().collect();
    let mut value = std::ptr::null_mut::<c_void>();
    let mut length = 0_u32;
    // SAFETY: the immutable version resource remains alive during this query,
    // and value/length point to valid out-parameters.
    if unsafe { VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut value, &mut length) } == 0
        || value.is_null()
        || (length as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "BepInEx.dll has no fixed version resource",
        ));
    }
    // SAFETY: VerQueryValueW returned a fixed-info block of at least this size.
    // read_unaligned avoids imposing alignment on the resource's byte buffer.
    let info = unsafe { std::ptr::read_unaligned(value.cast::<VS_FIXEDFILEINFO>()) };
    if info.dwSignature != 0xFEEF04BD {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "BepInEx.dll fixed version signature is invalid",
        ));
    }
    Ok(format!(
        "{}.{}.{}.{}",
        info.dwFileVersionMS >> 16,
        info.dwFileVersionMS & 0xffff,
        info.dwFileVersionLS >> 16,
        info.dwFileVersionLS & 0xffff
    ))
}

#[cfg(not(windows))]
fn bepinex_dll_version(_path: &Path) -> std::io::Result<String> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "DLL version resources require Windows",
    ))
}

#[derive(Debug, Clone)]
enum VdfNode {
    Object(BTreeMap<String, VdfNode>),
    Scalar(String),
}

fn scalar(node: &BTreeMap<String, VdfNode>, key: &str) -> Option<String> {
    node.iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
        .and_then(|(_, value)| match value {
            VdfNode::Scalar(value) => Some(value.clone()),
            _ => None,
        })
}

fn object<'a>(
    node: &'a BTreeMap<String, VdfNode>,
    key: &str,
) -> Option<&'a BTreeMap<String, VdfNode>> {
    node.iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
        .and_then(|(_, value)| match value {
            VdfNode::Object(value) => Some(value),
            _ => None,
        })
}

fn read_library_folders(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    let text = fs::read_to_string(path)?;
    let document = parse_keyvalues(&text).map_err(std::io::Error::other)?;
    let folder_root = object(&document, "libraryfolders")
        .or_else(|| object(&document, "LibraryFolders"))
        .unwrap_or(&document);
    let mut libraries = Vec::new();
    for (key, value) in folder_root {
        if !key.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        match value {
            VdfNode::Object(fields) => {
                if let Some(path) = scalar(fields, "path").filter(|p| !p.trim().is_empty()) {
                    libraries.push(PathBuf::from(path).join("steamapps"));
                }
            }
            // Old KeyValues format: "1" "D:\\SteamLibrary".
            VdfNode::Scalar(path) if !path.trim().is_empty() => {
                libraries.push(PathBuf::from(path).join("steamapps"));
            }
            _ => {}
        }
    }
    Ok(libraries)
}

fn parse_keyvalues(input: &str) -> std::result::Result<BTreeMap<String, VdfNode>, String> {
    // Steam's real .vdf/.acf documents are an unbraced sequence of
    // `"AppState" { ... }` / `"libraryfolders" { ... }` entries. Child objects
    // still use balanced braces; only the outer document is implicitly braced.
    let mut tokens = Vec::with_capacity(2);
    tokens.push(Token {
        text: "{".into(),
        offset: 0,
    });
    let end = keyvalues_tokens(input)?;
    let end_offset = end.last().map_or(0, |token| token.offset + 1);
    tokens.extend(end);
    tokens.push(Token {
        text: "}".into(),
        offset: end_offset,
    });
    let mut position = 0;
    let root = parse_keyvalues_object(&tokens, &mut position)?;
    if position != tokens.len() {
        return Err(format!(
            "trailing token at byte {}",
            tokens[position].offset
        ));
    }
    Ok(root)
}

#[derive(Debug)]
struct Token {
    text: String,
    offset: usize,
}

fn keyvalues_tokens(input: &str) -> std::result::Result<Vec<Token>, String> {
    let bytes = input.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b if b.is_ascii_whitespace() => i += 1,
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'{' | b'}' => {
                result.push(Token {
                    text: (bytes[i] as char).to_string(),
                    offset: i,
                });
                i += 1;
            }
            b'"' => {
                let start = i;
                i += 1;
                let mut text = String::new();
                loop {
                    let Some(byte) = bytes.get(i).copied() else {
                        return Err(format!("unterminated quoted token at {start}"));
                    };
                    match byte {
                        b'"' => {
                            i += 1;
                            break;
                        }
                        b'\\' => {
                            i += 1;
                            let escaped =
                                *bytes.get(i).ok_or_else(|| "trailing escape".to_string())?;
                            // Valve paths commonly contain escaped backslashes. Supporting
                            // the conventional escapes plus preserving unknown ones avoids
                            // corrupting Windows paths such as D:\\SteamLibrary.
                            match escaped {
                                b'n' => text.push('\n'),
                                b't' => text.push('\t'),
                                b'r' => text.push('\r'),
                                b'"' => text.push('"'),
                                b'\\' => text.push('\\'),
                                other => {
                                    text.push('\\');
                                    text.push(other as char);
                                }
                            }
                            i += 1;
                        }
                        other => {
                            let tail = std::str::from_utf8(&bytes[i..])
                                .map_err(|e| format!("non-UTF-8 VDF: {e}"))?;
                            let ch = tail
                                .chars()
                                .next()
                                .ok_or_else(|| "unexpected eof".to_string())?;
                            text.push(ch);
                            i += ch.len_utf8();
                            if other.is_ascii() && i == start {
                                return Err("VDF decoding stalled".into());
                            }
                        }
                    }
                }
                result.push(Token {
                    text,
                    offset: start,
                });
            }
            _ => {
                let start = i;
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && bytes[i] != b'{'
                    && bytes[i] != b'}'
                {
                    i += 1;
                }
                result.push(Token {
                    text: input[start..i].to_string(),
                    offset: start,
                });
            }
        }
    }
    Ok(result)
}

fn parse_keyvalues_object(
    tokens: &[Token],
    position: &mut usize,
) -> std::result::Result<BTreeMap<String, VdfNode>, String> {
    if tokens.get(*position).map(|t| t.text.as_str()) != Some("{") {
        return Err(format!("expected '{{' at token {}", *position));
    }
    *position += 1;
    let mut result = BTreeMap::new();
    loop {
        let token = tokens
            .get(*position)
            .ok_or_else(|| "unterminated object".to_string())?;
        if token.text == "}" {
            *position += 1;
            return Ok(result);
        }
        let key = token.text.clone();
        *position += 1;
        let value = tokens
            .get(*position)
            .ok_or_else(|| format!("missing value for {key}"))?;
        if value.text == "{" {
            let child = parse_keyvalues_object(tokens, position)?;
            result.insert(key, VdfNode::Object(child));
        } else if value.text == "}" {
            return Err(format!("missing value for {key}"));
        } else {
            result.insert(key, VdfNode::Scalar(value.text.clone()));
            *position += 1;
        }
    }
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches(['\\', '/']))
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn dedup_paths(paths: &mut Vec<PathBuf>) {
    let mut unique = BTreeSet::new();
    paths.retain(|path| {
        #[cfg(windows)]
        let key = path
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_lowercase();
        #[cfg(not(windows))]
        let key = path.to_string_lossy().to_string();
        unique.insert(key)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_old_new_and_malformed_keyvalues() {
        let new =
            r#""libraryfolders" { "0" { "path" "D:\\Steam Library" "apps" { "3345550" "1" } } }"#;
        let paths = parse_keyvalues(new).unwrap();
        let root = object(&paths, "libraryfolders").unwrap();
        assert!(matches!(root.get("0"), Some(VdfNode::Object(_))));
        let old = r#"// comment
            "LibraryFolders" { "1" "E:\\Games" "2" "F:/Steam" }"#;
        assert_eq!(keyvalues_tokens(old).unwrap().len(), 7);
        assert!(parse_keyvalues(r#""a" { "b" }"#).is_err());
    }

    #[test]
    fn app_manifest_rejects_path_escape() {
        let temp = tempfile::tempdir().unwrap();
        let steamapps = temp.path().join("steamapps");
        fs::create_dir_all(&steamapps).unwrap();
        let acf = steamapps.join("appmanifest_3345550.acf");
        fs::write(
            &acf,
            r#""AppState" { "appid" "3345550" "installdir" "..\\outside" }"#,
        )
        .unwrap();
        assert!(read_app_manifest(&acf, &steamapps).unwrap().is_none());
    }
}
