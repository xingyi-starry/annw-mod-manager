use crate::error::{IoResultExt, LocalError, Result};
use crate::paths::ensure_game_root_safe;
use crate::store::unique_suffix;
use cap_std::fs::{Dir, OpenOptions};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions as StdOpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug)]
pub(crate) struct VerifiedPayload {
    access: Arc<Mutex<()>>,
    file: File,
    expected: Snapshot,
}

impl VerifiedPayload {
    pub(crate) fn new(mut file: File, sha256: String, size: u64, label: &str) -> Result<Self> {
        let snapshot = hash_stream(&mut file, &mut std::io::sink())?;
        if snapshot.sha256 != sha256 {
            return Err(LocalError::DigestMismatch {
                path: PathBuf::from(label),
                expected: sha256,
                actual: snapshot.sha256,
            });
        }
        if snapshot.size != size {
            return Err(LocalError::SizeMismatch {
                path: PathBuf::from(label),
                expected: size,
                actual: snapshot.size,
            });
        }
        Ok(Self {
            file,
            access: Arc::new(Mutex::new(())),
            expected: Snapshot { sha256, size },
        })
    }

    pub(crate) fn from_path(path: &Path, snapshot: &Snapshot) -> Result<Self> {
        let metadata = fs::symlink_metadata(path).at(path)?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(LocalError::UnsafePath {
                path: path.to_path_buf(),
                reason: "payload/backup is not a regular non-symlink file".into(),
            });
        }
        Self::new(
            File::open(path).at(path)?,
            snapshot.sha256.clone(),
            snapshot.size,
            &path.display().to_string(),
        )
    }

    pub(crate) fn try_clone(&self) -> Result<Self> {
        Ok(Self {
            file: self.file.try_clone().at("clone payload handle")?,
            access: Arc::clone(&self.access),
            expected: self.expected.clone(),
        })
    }
    pub(crate) fn snapshot(&self) -> &Snapshot {
        &self.expected
    }

    pub(crate) fn copy_to(&self, output: &mut impl Write, label: &str) -> Result<()> {
        let _guard = self
            .access
            .lock()
            .map_err(|_| LocalError::Transaction("payload stream lock poisoned".into()))?;
        let mut reader = self.file.try_clone().at(label)?;
        let actual = hash_stream(&mut reader, output)?;
        if actual != self.expected {
            return Err(LocalError::DigestMismatch {
                path: PathBuf::from(label),
                expected: self.expected.sha256.clone(),
                actual: actual.sha256,
            });
        }
        Ok(())
    }
}

/// The only ambient-authority trust point. On Windows the handle cannot be
/// renamed/deleted from underneath the capability because FILE_SHARE_DELETE is
/// deliberately absent. Every later path is resolved from directory handles.
#[derive(Debug)]
pub(crate) struct GameRootDir {
    dir: Dir,
}

impl GameRootDir {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        ensure_game_root_safe(path)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
                FILE_SHARE_WRITE,
            };
            let file = StdOpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                .open(path)
                .at(path)?;
            validate_handle(&file, true, path)?;
            Ok(Self {
                dir: Dir::from_std_file(file),
            })
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let file = StdOpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(path)
                .at(path)?;
            validate_handle(&file, true, path)?;
            Ok(Self {
                dir: Dir::from_std_file(file),
            })
        }
    }

    pub(crate) fn try_clone(&self) -> Result<Self> {
        Ok(Self {
            dir: self.dir.try_clone().at("game root handle")?,
        })
    }

    pub(crate) fn target(&self, relative: &str, create: bool) -> Result<SecureTarget> {
        let normalized = crate::paths::normalize_relative_path(relative)?;
        let mut parts = normalized.split('/').collect::<Vec<_>>();
        let name = parts
            .pop()
            .expect("validated paths are nonempty")
            .to_string();
        let chain = self.open_chain(&parts, create)?;
        Ok(SecureTarget {
            chain,
            name,
            relative: normalized,
        })
    }

    /// Missing ancestors are an absent file too; inspection must never create them.
    pub(crate) fn open_optional(&self, relative: &str) -> Result<Option<File>> {
        match self.target(relative, false) {
            Ok(target) => target.open_existing(AccessIntent::Read),
            Err(error) if is_not_found(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Enumerates exclusive-owned content through nofollow handles. Every entry
    /// is opened and checked for *all* Windows reparse bits, not just is_symlink.
    pub(crate) fn list_exclusive_files(&self, directory: &str) -> Result<Vec<(String, Snapshot)>> {
        let directory = directory.trim_end_matches('/');
        crate::paths::normalize_relative_path(directory)?;
        if !self.dir.try_exists(directory).at(directory)? {
            return Ok(Vec::new());
        }
        let parts = directory.split('/').collect::<Vec<_>>();
        let chain = self.open_chain(&parts, false)?;
        let directory_handle = chain.current.try_clone()?;
        let mut result = Vec::new();
        directory_handle.list_into(directory, &mut result, &chain)?;
        Ok(result)
    }

    fn list_into(
        &self,
        prefix: &str,
        result: &mut Vec<(String, Snapshot)>,
        _ancestor_pin: &DirectoryChain,
    ) -> Result<()> {
        for entry in self.dir.entries().at(prefix)? {
            let entry = entry.at(prefix)?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| LocalError::UnsafePath {
                    path: PathBuf::from(prefix),
                    reason: "exclusive filename is not UTF-8".into(),
                })?;
            validate_component(&name)?;
            let file = match open_child(&self.dir, &name, AccessIntent::Read) {
                Ok(file) => file,
                Err(error) if is_not_found(&error) => continue,
                Err(error) => return Err(error),
            };
            let metadata = validate_reparse(&file, Path::new(&name))?;
            let relative = format!("{prefix}/{name}");
            if metadata.is_dir() {
                let child = open_child_dir(&self.dir, &name)?;
                let pin = DirectoryChain {
                    current: child.try_clone()?,
                    _ancestors: Vec::new(),
                };
                child.list_into(&relative, result, &pin)?;
            } else if metadata.is_file() {
                let mut clone = file.try_clone().at(&relative)?;
                let snapshot = hash_stream(&mut clone, &mut std::io::sink())?;
                result.push((relative, snapshot));
            } else {
                return Err(LocalError::UnsafePath {
                    path: PathBuf::from(relative),
                    reason: "exclusive entry is not a regular directory/file".into(),
                });
            }
        }
        Ok(())
    }

    fn open_chain(&self, parts: &[&str], create: bool) -> Result<DirectoryChain> {
        let mut current = self.try_clone()?;
        // The previous directory is intentionally moved into this pin vector on
        // every iteration. The entire chain is alive until commit/delete returns.
        let mut ancestors = Vec::new();
        for component in parts {
            validate_component(component)?;
            let child = match open_child_dir(&current.dir, component) {
                Ok(child) => child,
                Err(error) if create && is_not_found(&error) => {
                    current.dir.create_dir(component).at(component)?;
                    open_child_dir(&current.dir, component)?
                }
                Err(error) => return Err(error),
            };
            ancestors.push(current);
            current = child;
        }
        Ok(DirectoryChain {
            current,
            _ancestors: ancestors,
        })
    }
}

/// Keeps the final parent directory open. Its ownership chain is rooted in a
/// GameRootDir which itself lives for the whole transaction, including rollback.
#[derive(Debug)]
struct DirectoryChain {
    current: GameRootDir,
    _ancestors: Vec<GameRootDir>,
}

#[derive(Debug)]
pub(crate) struct SecureTarget {
    chain: DirectoryChain,
    name: String,
    relative: String,
}

#[derive(Clone, Copy)]
pub(crate) enum AccessIntent {
    Read,
    Delete,
}

impl SecureTarget {
    pub(crate) fn open_existing(&self, intent: AccessIntent) -> Result<Option<File>> {
        match open_child(&self.chain.current.dir, &self.name, intent) {
            Ok(file) => {
                validate_handle(&file, false, Path::new(&self.relative))?;
                Ok(Some(file))
            }
            Err(error) if is_not_found(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn replace_from(&self, payload: &VerifiedPayload) -> Result<()> {
        let (temporary, mut output) = self.create_temporary()?;
        let result = (|| -> Result<()> {
            // The same already-open source handle supplies hash and copied bytes;
            // there is no hash-then-reopen path window.
            payload.copy_to(&mut output, &self.relative)?;
            output.sync_all().at(&self.relative)?;
            drop(output);
            rename_write_through(&self.chain.current.dir, &temporary, &self.name)
        })();
        if result.is_err() {
            let _ = self.chain.current.dir.remove_file(&temporary);
        }
        result
    }

    pub(crate) fn delete_existing(self, existing: File) -> Result<()> {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::{
                FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
            };
            let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
            // SAFETY: `existing` owns a valid handle with DELETE access; `info` is
            // initialized and alive for the call. This acts on the checked object,
            // not on a pathname which could have been swapped to a reparse point.
            let ok = unsafe {
                SetFileInformationByHandle(
                    existing.as_raw_handle() as _,
                    FileDispositionInfo,
                    &info as *const _ as _,
                    std::mem::size_of_val(&info) as u32,
                )
            };
            if ok == 0
                && !matches!(
                    std::io::Error::last_os_error().kind(),
                    std::io::ErrorKind::NotFound
                )
            {
                return Err(std::io::Error::last_os_error()).at(&self.relative);
            }
            drop(existing);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            drop(existing);
            self.chain
                .current
                .dir
                .remove_file(&self.name)
                .at(self.relative)
        }
    }

    fn create_temporary(&self) -> Result<(String, File)> {
        loop {
            let temporary = format!(".annw-{}.tmp", unique_suffix());
            let mut options = OpenOptions::new();
            options.read(true).write(true).create_new(true);
            configure_open(&mut options, AccessIntent::Read);
            match self.chain.current.dir.open_with(&temporary, &options) {
                Ok(file) => {
                    let file = file.into_std();
                    validate_handle(&file, false, Path::new(&self.relative))?;
                    return Ok((temporary, file));
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error).at(&self.relative),
            }
        }
    }
}

pub(crate) fn hash_open_file(file: &File) -> Result<Snapshot> {
    let mut clone = file.try_clone().at("clone hash handle")?;
    hash_stream(&mut clone, &mut std::io::sink())
}
pub(crate) fn backup_open_file(file: &File, destination: &Path) -> Result<Snapshot> {
    let parent = destination.parent().ok_or_else(|| {
        LocalError::Transaction(format!("{} has no parent", destination.display()))
    })?;
    fs::create_dir_all(parent).at(parent)?;
    let mut source = file.try_clone().at(destination)?;
    let mut output = StdOpenOptions::new()
        .create_new(true)
        .write(true)
        .open(destination)
        .at(destination)?;
    let snapshot = hash_stream(&mut source, &mut output).inspect_err(|_| {
        let _ = fs::remove_file(destination);
    })?;
    output.sync_all().at(destination)?;
    Ok(snapshot)
}

pub(crate) fn copy_verified_backup(
    source: &Path,
    destination: &Path,
    expected: &Snapshot,
) -> Result<()> {
    let payload = VerifiedPayload::from_path(source, expected)?;
    let parent = destination.parent().ok_or_else(|| {
        LocalError::Transaction(format!("{} has no parent", destination.display()))
    })?;
    fs::create_dir_all(parent).at(parent)?;
    let temporary = parent.join(format!(".annw-{}.tmp", unique_suffix()));
    let result = (|| -> Result<()> {
        let mut output = StdOpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)
            .at(&temporary)?;
        payload.copy_to(&mut output, &source.display().to_string())?;
        output.sync_all().at(&temporary)?;
        drop(output);
        crate::store::replace_file(&temporary, destination)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn validate_component(component: &str) -> Result<()> {
    if component.is_empty()
        || component == "."
        || component == ".."
        || component.contains(['/', '\\'])
    {
        return Err(LocalError::UnsafePath {
            path: PathBuf::from(component),
            reason: "handle-relative operations require one normal component".into(),
        });
    }
    Ok(())
}

fn open_child_dir(parent: &Dir, name: &str) -> Result<GameRootDir> {
    let file = open_child(parent, name, AccessIntent::Read)?;
    validate_handle(&file, true, Path::new(name))?;
    Ok(GameRootDir {
        dir: Dir::from_std_file(file),
    })
}

fn open_child(parent: &Dir, name: &str, intent: AccessIntent) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    configure_open(&mut options, intent);
    Ok(parent.open_with(name, &options).at(name)?.into_std())
}

fn configure_open(options: &mut OpenOptions, intent: AccessIntent) {
    #[cfg(windows)]
    {
        use cap_std::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
        if matches!(intent, AccessIntent::Delete) {
            // Win32 DELETE=0x00010000 and GENERIC_READ=0x80000000.
            const DELETE_ACCESS: u32 = 0x0001_0000;
            const GENERIC_READ_ACCESS: u32 = 0x8000_0000;
            options
                .access_mode(DELETE_ACCESS | GENERIC_READ_ACCESS)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
        }
    }
    #[cfg(not(windows))]
    {
        use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt as _};
        let _ = intent;
        options.follow(FollowSymlinks::No);
    }
}

fn validate_handle(file: &File, directory: bool, path: &Path) -> Result<fs::Metadata> {
    let metadata = validate_reparse(file, path)?;
    if directory && !metadata.is_dir() {
        return Err(LocalError::UnsafePath {
            path: path.to_path_buf(),
            reason: "opened handle is not a directory".into(),
        });
    }
    if !directory && !metadata.is_file() {
        return Err(LocalError::UnsafePath {
            path: path.to_path_buf(),
            reason: "opened handle is not a regular file".into(),
        });
    }
    Ok(metadata)
}

fn validate_reparse(file: &File, path: &Path) -> Result<fs::Metadata> {
    let metadata = file.metadata().at(path)?;
    if metadata.file_type().is_symlink() {
        return Err(LocalError::UnsafePath {
            path: path.to_path_buf(),
            reason: "symbolic link in handle path".into(),
        });
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(LocalError::UnsafePath {
                path: path.to_path_buf(),
                reason: "Windows reparse point".into(),
            });
        }
    }
    Ok(metadata)
}
fn hash_stream<R: Read + Seek, W: Write>(reader: &mut R, writer: &mut W) -> Result<Snapshot> {
    reader.seek(SeekFrom::Start(0)).at("seek verified stream")?;
    let mut hasher = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = [0_u8; 128 * 1024];
    loop {
        let count = reader.read(&mut buffer).at("read verified stream")?;
        if count == 0 {
            break;
        }
        size = size.saturating_add(count as u64);
        hasher.update(&buffer[..count]);
        writer
            .write_all(&buffer[..count])
            .at("write verified stream")?;
    }
    Ok(Snapshot {
        sha256: hex::encode(hasher.finalize()),
        size,
    })
}

fn is_not_found(error: &LocalError) -> bool {
    matches!(error, LocalError::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound)
}

#[cfg(not(windows))]
fn rename_write_through(parent: &Dir, from: &str, to: &str) -> Result<()> {
    parent.rename(from, parent, to).at(to)
}

#[cfg(windows)]
fn rename_write_through(parent: &Dir, from: &str, to: &str) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFinalPathNameByHandleW, MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    // Derive the path from the pinned handle, never from the original game root.
    let handle = parent
        .try_clone()
        .at("clone rename parent")?
        .into_std_file();
    let raw = handle.as_raw_handle() as _;
    let mut capacity = 1024_usize;
    let parent_path = loop {
        let mut wide = vec![0_u16; capacity];
        // SAFETY: handle is live and `wide` is writable for `capacity` UTF-16 units.
        let length =
            unsafe { GetFinalPathNameByHandleW(raw, wide.as_mut_ptr(), wide.len() as u32, 0) };
        if length == 0 {
            return Err(std::io::Error::last_os_error()).at("GetFinalPathNameByHandleW");
        }
        if (length as usize) < capacity {
            wide.truncate(length as usize);
            break PathBuf::from(String::from_utf16(&wide).map_err(|error| {
                LocalError::UnsafePath {
                    path: PathBuf::from(to),
                    reason: error.to_string(),
                }
            })?);
        }
        capacity = (length as usize).saturating_add(1);
        if capacity > 65_536 {
            return Err(LocalError::UnsafePath {
                path: PathBuf::from(to),
                reason: "parent handle path exceeds Windows limit".into(),
            });
        }
    };
    let source = parent_path.join(from);
    let destination = parent_path.join(to);
    let source_w: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination_w: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: both buffers are live and NUL-terminated. `handle` pins the parent
    // object through the replacement and Windows itself serializes the namespace.
    let ok = unsafe {
        MoveFileExW(
            source_w.as_ptr(),
            destination_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        let error = std::io::Error::last_os_error();
        return Err(LocalError::Transaction(format!(
            "MoveFileExW from {} to {} failed (source exists: {}, target exists: {}): {error}",
            source.display(),
            destination.display(),
            source.exists(),
            destination.exists()
        )));
    }
    Ok(())
}
