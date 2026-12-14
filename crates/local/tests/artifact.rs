use annw_mod_core::Artifact;
use annw_mod_local::{
    ArtifactFetcher, ArtifactRequest, DownloadProgress, LocalError, LocalStore, Result,
};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};
use std::sync::Mutex;
use url::Url;

#[derive(Default)]
struct MockFetcher {
    calls: Mutex<Vec<String>>,
}

impl ArtifactFetcher for MockFetcher {
    fn open(&self, url: &Url, _maximum_size: u64) -> Result<Box<dyn Read>> {
        self.calls.lock().unwrap().push(url.to_string());
        let host = url.host_str().unwrap();
        if host == "bad-hash.invalid" {
            Ok(Box::new(Cursor::new(b"incorrect bytes".to_vec())))
        } else if host == "bad-size.invalid" {
            Ok(Box::new(Cursor::new(vec![0_u8; 400])))
        } else {
            Ok(Box::new(Cursor::new(b"expected artifact".to_vec())))
        }
    }
}

#[test]
fn streams_verifies_falls_back_deletes_partial_and_uses_cache() {
    let temp = tempfile::tempdir().unwrap();
    let store = LocalStore::bootstrap(temp.path()).unwrap();
    let bytes = b"expected artifact";
    let artifact = Artifact {
        urls: vec![
            "https://bad-hash.invalid/mod.zip".into(),
            "https://bad-size.invalid/mod.zip".into(),
            "https://good.invalid/mod.zip".into(),
        ],
        size: bytes.len() as u64,
        sha256: hex::encode(Sha256::digest(bytes)).parse().unwrap(),
    };
    let fetcher = MockFetcher::default();
    let mut events: Vec<DownloadProgress> = Vec::new();
    let downloaded = annw_mod_local::artifact::download_artifact(
        &store,
        &ArtifactRequest::new(artifact.clone()),
        None,
        &fetcher,
        |event| events.push(event),
    )
    .unwrap();
    assert!(!downloaded.cache_hit);
    assert_eq!(std::fs::read(&downloaded.path).unwrap(), bytes);
    assert_eq!(fetcher.calls.lock().unwrap().len(), 3);
    assert!(events.last().unwrap().finished);
    let partials = std::fs::read_dir(store.paths().artifacts.clone())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "part")
        })
        .count();
    assert_eq!(partials, 0);

    let cached = annw_mod_local::artifact::download_artifact(
        &store,
        &ArtifactRequest::new(artifact),
        None,
        &fetcher,
        |_| {},
    )
    .unwrap();
    assert!(cached.cache_hit);
    assert_eq!(
        fetcher.calls.lock().unwrap().len(),
        3,
        "cache hit must not issue HTTP"
    );
}

#[test]
fn insecure_candidate_is_rejected_before_fetch() {
    let temp = tempfile::tempdir().unwrap();
    let store = LocalStore::bootstrap(temp.path()).unwrap();
    let bytes = b"expected artifact";
    let artifact = Artifact {
        urls: vec!["https://good.invalid/mod.zip".into()],
        size: bytes.len() as u64,
        sha256: hex::encode(Sha256::digest(bytes)).parse().unwrap(),
    };
    let fetcher = MockFetcher::default();
    let result = annw_mod_local::artifact::download_artifact(
        &store,
        &ArtifactRequest::new(artifact),
        Some("http://127.0.0.1:9000"),
        &fetcher,
        |_| {},
    );
    assert!(matches!(
        result,
        Err(LocalError::InvalidDownloadUrl(_)) | Err(LocalError::Core(_))
    ));
    assert!(fetcher.calls.lock().unwrap().is_empty());
}
