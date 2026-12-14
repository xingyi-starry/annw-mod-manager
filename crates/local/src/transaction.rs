use crate::error::{IoResultExt, LocalError, Result};
use crate::secure::{
    backup_open_file, copy_verified_backup, hash_open_file, AccessIntent, GameRootDir, Snapshot,
    VerifiedPayload,
};
use crate::store::{unique_suffix, write_json, InstanceKey, LocalStore};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static ACTIVE_CHANGES: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();

fn active_changes() -> &'static Mutex<BTreeSet<String>> {
    ACTIVE_CHANGES.get_or_init(|| Mutex::new(BTreeSet::new()))
}

#[derive(Debug)]
pub struct GameChangeLock {
    file: File,
    path: PathBuf,
    instance_key: String,
}

impl GameChangeLock {
    pub fn acquire(store: &LocalStore, key: &InstanceKey) -> Result<Self> {
        let directory = store.instance_dir(key);
        fs::create_dir_all(&directory).at(&directory)?;
        let path = directory.join("change.lock");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .at(&path)?;
        // Windows byte-range locks alone do not reliably reject a second handle
        // in this same process. Keep both this process-local lock and the OS lock
        // so aliased paths and other manager processes are excluded as well.
        {
            let mut active = active_changes()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !active.insert(key.as_str().to_string()) {
                return Err(LocalError::ChangeLocked);
            }
        }
        if let Err(error) = file.try_lock_exclusive() {
            active_changes()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(key.as_str());
            return Err(if error.kind() == std::io::ErrorKind::WouldBlock {
                LocalError::ChangeLocked
            } else {
                LocalError::Io {
                    path: path.clone(),
                    source: error,
                }
            });
        }
        Ok(Self {
            file,
            path,
            instance_key: key.as_str().to_string(),
        })
    }

    pub fn lock_path(&self) -> &Path {
        &self.path
    }
}

impl Drop for GameChangeLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
        active_changes()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.instance_key);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "operation")]
pub(crate) enum AppliedOperation {
    Replaced {
        relative_path: String,
        backup: PathBuf,
        before: Option<Snapshot>,
        after: Option<Snapshot>,
        rolled_back: bool,
    },
    Deleted {
        relative_path: String,
        backup: PathBuf,
        before: Snapshot,
        after: Option<Snapshot>,
        rolled_back: bool,
    },
}

impl AppliedOperation {
    fn is_rolled_back(&self) -> bool {
        match self {
            Self::Replaced { rolled_back, .. } | Self::Deleted { rolled_back, .. } => *rolled_back,
        }
    }

    fn mark_rolled_back(&mut self) {
        match self {
            Self::Replaced { rolled_back, .. } | Self::Deleted { rolled_back, .. } => {
                *rolled_back = true
            }
        }
    }
}
/// File mutations are made only through `GameRootDir`; paths in the journal are
/// validated relative names, never independently reopened absolute game paths.
#[derive(Debug)]
pub(crate) struct Transaction {
    pub(crate) id: String,
    root: GameRootDir,
    directory: PathBuf,
    journal_path: PathBuf,
    operations: Vec<AppliedOperation>,
    next_backup: usize,
    committed: bool,
    #[cfg(test)]
    fail_after: Option<usize>,
}

impl Transaction {
    pub(crate) fn begin(store: &LocalStore, game_root: &Path) -> Result<Self> {
        // The root and all subsequently pinned parents remain alive through rollback.
        let root = GameRootDir::open(game_root)?;
        let id = format!("tx-{}", unique_suffix());
        let backups = store.transaction_dir(&id)?;
        let directory = backups
            .parent()
            .ok_or_else(|| LocalError::Transaction("invalid backups path".into()))?
            .to_path_buf();
        fs::create_dir_all(&backups).at(&backups)?;
        let journal_path = directory.join("transaction.json");
        let transaction = Self {
            id,
            root,
            directory,
            journal_path,
            operations: Vec::new(),
            next_backup: 0,
            committed: false,
            #[cfg(test)]
            fail_after: None,
        };
        transaction.write_journal()?;
        Ok(transaction)
    }

    #[cfg(test)]
    pub fn fail_after(&mut self, operation_count: usize) {
        self.fail_after = Some(operation_count);
    }

    pub(crate) fn replace(
        &mut self,
        payload: &VerifiedPayload,
        relative_path: &str,
        expected_before: Option<&Snapshot>,
        persistent_backup: Option<(&Path, &Snapshot)>,
    ) -> Result<()> {
        self.maybe_fault()?;
        let target = self.root.target(relative_path, true)?;
        let backup = self.new_backup_path();
        let actual = match target.open_existing(AccessIntent::Read)? {
            Some(file) => {
                let snapshot = backup_open_file(&file, &backup)?;
                check_before(expected_before, Some(&snapshot), relative_path)?;
                Some(snapshot)
            }
            None => {
                check_before(expected_before, None, relative_path)?;
                None
            }
        };
        self.operations.push(AppliedOperation::Replaced {
            relative_path: relative_path.to_string(),
            backup: backup.clone(),
            before: actual.clone(),
            after: Some(payload.snapshot().clone()),
            rolled_back: false,
        });
        self.write_journal()?;
        if let Some((destination, expected)) = persistent_backup {
            let before = actual.as_ref().ok_or_else(|| {
                LocalError::Transaction(format!(
                    "history backup {} requested for a missing target",
                    relative_path
                ))
            })?;
            // A history is bound to the exact action's relative path and before bytes,
            // never inferred by zipping it against a user-facing impact list.
            debug_assert_eq!(before, expected);
            if before != expected {
                return Err(LocalError::Transaction(format!(
                    "history/action mismatch at {relative_path}"
                )));
            }
            copy_verified_backup(&backup, destination, before)?;
        }
        target.replace_from(payload)
    }

    pub(crate) fn delete(&mut self, relative_path: &str, expected_before: &Snapshot) -> Result<()> {
        self.maybe_fault()?;
        let target = self.root.target(relative_path, false)?;
        let backup = self.new_backup_path();
        let file = target.open_existing(AccessIntent::Delete)?.ok_or_else(|| {
            LocalError::Transaction(format!(
                "expected file disappeared before delete: {relative_path}"
            ))
        })?;
        let actual = backup_open_file(&file, &backup)?;
        check_before(Some(expected_before), Some(&actual), relative_path)?;
        self.operations.push(AppliedOperation::Deleted {
            relative_path: relative_path.to_string(),
            backup,
            before: actual,
            after: None,
            rolled_back: false,
        });
        self.write_journal()?;
        // DELETE disposition is applied to the same opened/checked object on Windows.
        target.delete_existing(file)
    }

    pub(crate) fn rollback(&mut self) -> Result<()> {
        for index in (0..self.operations.len()).rev() {
            if self.operations[index].is_rolled_back() {
                continue;
            }
            let operation = self.operations[index].clone();
            // `?` deliberately stops before more third-party bytes are modified;
            // this operation, all backups, and the journal stay recoverable.
            self.rollback_one(&operation)?;
            self.operations[index].mark_rolled_back();
            self.write_journal()?;
        }
        self.committed = true;
        self.cleanup()
    }

    fn rollback_one(&self, operation: &AppliedOperation) -> Result<()> {
        let (relative_path, backup, before, after) = match operation {
            AppliedOperation::Replaced {
                relative_path,
                backup,
                before,
                after,
                ..
            } => (relative_path, backup, before.clone(), after),
            AppliedOperation::Deleted {
                relative_path,
                backup,
                before,
                after,
                ..
            } => (relative_path, backup, Some(before.clone()), after),
        };
        match self.rollback_one_inner(relative_path, backup, &before, after) {
            Ok(()) => Ok(()),
            Err(error) => Err(LocalError::RollbackIncomplete {
                reason: format!("{relative_path}: {error}"),
                backups: self.directory.join("backups"),
            }),
        }
    }

    fn rollback_one_inner(
        &self,
        relative_path: &str,
        backup: &Path,
        before: &Option<Snapshot>,
        after: &Option<Snapshot>,
    ) -> Result<()> {
        let target = self.root.target(relative_path, before.is_some())?;
        let file = target.open_existing(AccessIntent::Delete)?;
        let current = match &file {
            Some(file) => Some(hash_open_file(file)?),
            None => None,
        };
        if &current == before {
            // The mutation was already reverted (or never reached its commit rename).
            drop(file);
            return Ok(());
        }
        if &current != after {
            drop(file);
            return Err(LocalError::Transaction(
                "outside modification after apply: neither before nor after identity matches"
                    .into(),
            ));
        }
        if let Some(before) = before {
            drop(file);
            let payload = VerifiedPayload::from_path(backup, before)?;
            target.replace_from(&payload)
        } else {
            match file {
                Some(file) => target.delete_existing(file),
                None => Err(LocalError::Transaction(
                    "after identity exists, but file handle is gone".into(),
                )),
            }
        }
    }
    pub(crate) fn commit(mut self) -> Result<()> {
        self.committed = true;
        self.cleanup()
    }

    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }

    fn new_backup_path(&mut self) -> PathBuf {
        let path = self
            .directory
            .join("backups")
            .join(format!("{:06}.bin", self.next_backup));
        self.next_backup += 1;
        path
    }

    fn write_journal(&self) -> Result<()> {
        write_json(&self.journal_path, &self.operations)
    }

    fn cleanup(&self) -> Result<()> {
        match fs::remove_dir_all(&self.directory) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(LocalError::Io {
                path: self.directory.clone(),
                source,
            }),
        }
    }

    fn maybe_fault(&self) -> Result<()> {
        #[cfg(test)]
        if self.fail_after == Some(self.operations.len()) {
            return Err(LocalError::Transaction("injected operation failure".into()));
        }
        Ok(())
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        if !self.committed && !self.operations.is_empty() {
            let _ = self.rollback();
        }
    }
}

fn check_before(
    expected: Option<&Snapshot>,
    actual: Option<&Snapshot>,
    relative_path: &str,
) -> Result<()> {
    if expected != actual {
        return Err(LocalError::Transaction(format!(
            "target changed after planning: {relative_path}; refusing unplanned overwrite/delete"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{hash_file, LocalStore};

    fn payload(path: &Path) -> VerifiedPayload {
        let snapshot = Snapshot {
            sha256: hash_file(path).unwrap(),
            size: fs::metadata(path).unwrap().len(),
        };
        VerifiedPayload::from_path(path, &snapshot).unwrap()
    }

    #[test]
    fn injected_failure_rolls_back_replacements_and_new_files() {
        let temp = tempfile::tempdir().unwrap();
        let store = LocalStore::bootstrap(temp.path().join("data")).unwrap();
        let game = temp.path().join("game");
        fs::create_dir_all(&game).unwrap();
        let original = game.join("first.dll");
        let staged_first = temp.path().join("staged-first");
        let staged_second = temp.path().join("staged-second");
        fs::write(&original, b"original").unwrap();
        fs::write(&staged_first, b"replacement").unwrap();
        fs::write(&staged_second, b"new").unwrap();
        let original_snapshot = Snapshot {
            sha256: hash_file(&original).unwrap(),
            size: 8,
        };
        let mut transaction = Transaction::begin(&store, &game).unwrap();
        transaction.fail_after(1);
        transaction
            .replace(
                &payload(&staged_first),
                "first.dll",
                Some(&original_snapshot),
                None,
            )
            .unwrap();
        assert!(transaction
            .replace(&payload(&staged_second), "second.dll", None, None)
            .is_err());
        transaction.rollback().unwrap();
        assert_eq!(fs::read(&original).unwrap(), b"original");
        assert!(!game.join("second.dll").exists());
        assert!(!transaction.directory().exists());
    }

    #[test]
    fn deletion_is_restored_and_lock_is_exclusive() {
        let temp = tempfile::tempdir().unwrap();
        let store = LocalStore::bootstrap(temp.path()).unwrap();
        let key = store.instance_key(Path::new("game"));
        let lock = GameChangeLock::acquire(&store, &key).unwrap();
        assert!(matches!(
            GameChangeLock::acquire(&store, &key),
            Err(LocalError::ChangeLocked)
        ));
        drop(lock);
        let game = temp.path().join("game");
        fs::create_dir_all(&game).unwrap();
        let target = game.join("delete-me");
        fs::write(&target, b"restore").unwrap();
        let snapshot = Snapshot {
            sha256: hash_file(&target).unwrap(),
            size: 7,
        };
        let mut transaction = Transaction::begin(&store, &game).unwrap();
        transaction.delete("delete-me", &snapshot).unwrap();
        assert!(!target.exists());
        transaction.rollback().unwrap();
        assert_eq!(fs::read(target).unwrap(), b"restore");
    }

    #[test]
    fn target_swap_after_planning_is_rejected_before_mutation() {
        let temp = tempfile::tempdir().unwrap();
        let store = LocalStore::bootstrap(temp.path().join("data")).unwrap();
        let game = temp.path().join("game");
        fs::create_dir_all(&game).unwrap();
        let target = game.join("file.dll");
        let staged = temp.path().join("staged");
        fs::write(&target, b"planned").unwrap();
        fs::write(&staged, b"payload").unwrap();
        let planned = Snapshot {
            sha256: hash_file(&target).unwrap(),
            size: 7,
        };
        fs::write(&target, b"swapped").unwrap();
        let mut transaction = Transaction::begin(&store, &game).unwrap();
        assert!(transaction
            .replace(&payload(&staged), "file.dll", Some(&planned), None)
            .is_err());
        assert_eq!(fs::read(target).unwrap(), b"swapped");
        transaction.rollback().unwrap();
    }
    #[test]
    fn rollback_never_overwrites_or_deletes_external_x_after_apply() {
        let temp = tempfile::tempdir().unwrap();
        let store = LocalStore::bootstrap(temp.path().join("data")).unwrap();
        let game = temp.path().join("game");
        fs::create_dir_all(&game).unwrap();
        let target = game.join("file.dll");
        let staged = temp.path().join("staged.dll");
        let second_staged = temp.path().join("second.dll");
        fs::write(&target, b"original").unwrap();
        fs::write(&staged, b"applied").unwrap();
        fs::write(&second_staged, b"second").unwrap();
        let before = Snapshot {
            sha256: hash_file(&target).unwrap(),
            size: 8,
        };
        let mut transaction = Transaction::begin(&store, &game).unwrap();
        transaction.fail_after(1);
        transaction
            .replace(&payload(&staged), "file.dll", Some(&before), None)
            .unwrap();
        // A deterministic post-apply/pre-rollback user modification.
        fs::write(&target, b"outside-x").unwrap();
        assert!(transaction
            .replace(&payload(&second_staged), "second.dll", None, None)
            .is_err());
        let error = transaction.rollback().unwrap_err();
        assert!(matches!(error, LocalError::RollbackIncomplete { .. }));
        assert_eq!(fs::read(&target).unwrap(), b"outside-x");
        assert!(transaction
            .directory()
            .join("backups")
            .join("000000.bin")
            .is_file());
        assert!(transaction.directory().join("transaction.json").is_file());
    }
}
