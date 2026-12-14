use crate::error::{IoResultExt, LocalError, Result};
use crate::store::{hash_file, unique_suffix, LocalStore};
use annw_mod_core::{artifact_candidate_urls, Artifact};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone)]
pub struct ArtifactRequest {
    pub artifact: Artifact,
}

impl ArtifactRequest {
    pub fn new(artifact: Artifact) -> Self {
        Self { artifact }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadProgress {
    pub sha256: String,
    pub url: Option<Url>,
    pub attempt: usize,
    pub downloaded_bytes: u64,
    pub expected_bytes: u64,
    pub cache_hit: bool,
    pub finished: bool,
}

#[derive(Debug, Clone)]
pub struct ArtifactDownload {
    pub path: PathBuf,
    pub cache_hit: bool,
    pub source_url: Option<Url>,
}

pub trait ArtifactFetcher: Send + Sync {
    /// Opens a verified HTTPS response represented as a blocking byte stream.
    /// Implementations must reject non-success statuses and non-HTTPS redirects.
    fn open(&self, url: &Url, maximum_size: u64) -> Result<Box<dyn Read>>;
}

#[derive(Debug, Clone)]
pub struct HttpArtifactFetcher {
    client: reqwest::blocking::Client,
    maximum_redirects: usize,
}

impl Default for HttpArtifactFetcher {
    fn default() -> Self {
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(120))
            .user_agent(concat!("annw-mod-manager/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("static HTTP client configuration is valid");
        Self {
            client,
            maximum_redirects: 5,
        }
    }
}

impl ArtifactFetcher for HttpArtifactFetcher {
    fn open(&self, url: &Url, maximum_size: u64) -> Result<Box<dyn Read>> {
        validate_https_url(url)?;
        let mut current = url.clone();
        for redirect in 0..=self.maximum_redirects {
            let response = self
                .client
                .get(current.clone())
                .send()
                .map_err(|e| LocalError::InvalidDownloadUrl(format!("GET {current}: {e}")))?;
            if response.status().is_redirection() {
                if redirect == self.maximum_redirects {
                    return Err(LocalError::InvalidDownloadUrl(format!(
                        "too many redirects from {url}"
                    )));
                }
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .ok_or_else(|| {
                        LocalError::InvalidDownloadUrl(format!(
                            "redirect without Location: {current}"
                        ))
                    })?
                    .to_str()
                    .map_err(|e| LocalError::InvalidDownloadUrl(e.to_string()))?;
                current = current
                    .join(location)
                    .map_err(|e| LocalError::InvalidDownloadUrl(e.to_string()))?;
                validate_https_url(&current)?;
                continue;
            }
            if !response.status().is_success() {
                return Err(LocalError::InvalidDownloadUrl(format!(
                    "GET {current} returned {}",
                    response.status()
                )));
            }
            if response
                .content_length()
                .is_some_and(|length| length > maximum_size)
            {
                return Err(LocalError::SizeMismatch {
                    path: PathBuf::from(current.as_str()),
                    expected: maximum_size,
                    actual: response.content_length().unwrap_or(maximum_size),
                });
            }
            return Ok(Box::new(response));
        }
        unreachable!("redirect loop returns or errors")
    }
}

pub fn download_artifact<F: ArtifactFetcher>(
    store: &LocalStore,
    request: &ArtifactRequest,
    custom_api_host: Option<&str>,
    fetcher: &F,
    mut progress_: impl FnMut(DownloadProgress),
) -> Result<ArtifactDownload> {
    let expected = request.artifact.sha256.to_string().to_ascii_lowercase();
    let expected_size = request.artifact.size;
    if expected_size == 0 {
        return Err(LocalError::SizeMismatch {
            path: PathBuf::from(&expected),
            expected: 1,
            actual: 0,
        });
    }
    if let Some(path) = store.artifact(&expected)? {
        progress_(DownloadProgress {
            sha256: expected,
            url: None,
            attempt: 0,
            downloaded_bytes: expected_size,
            expected_bytes: expected_size,
            cache_hit: true,
            finished: true,
        });
        return Ok(ArtifactDownload {
            path,
            cache_hit: true,
            source_url: None,
        });
    }

    let urls = artifact_candidate_urls(&request.artifact, custom_api_host)
        .map_err(|e| LocalError::Core(e.to_string()))?;
    // Core generates its API artifact route first when an override is supplied;
    // subsequent URLs are the immutable manifest sources. Validate again at this
    // trust boundary rather than relying on a future core implementation detail.
    for url in &urls {
        validate_https_url(url)?;
    }
    let destination = store.artifact_path(&expected)?;
    let mut attempts = Vec::new();
    for (index, url) in urls.iter().enumerate() {
        let attempt = index + 1;
        progress_(DownloadProgress {
            sha256: expected.clone(),
            url: Some(url.clone()),
            attempt,
            downloaded_bytes: 0,
            expected_bytes: expected_size,
            cache_hit: false,
            finished: false,
        });
        let part = destination.with_extension(format!("{}.part", unique_suffix()));
        let result = download_one(
            fetcher,
            url,
            &part,
            expected_size,
            &expected,
            |downloaded| {
                progress_(DownloadProgress {
                    sha256: expected.clone(),
                    url: Some(url.clone()),
                    attempt,
                    downloaded_bytes: downloaded,
                    expected_bytes: expected_size,
                    cache_hit: false,
                    finished: false,
                });
            },
        );
        match result {
            Ok(()) => {
                if destination.exists() {
                    // Another process won the content-addressed race. Verify it and
                    // discard our temporary copy rather than replacing good content.
                    fs::remove_file(&part).at(&part)?;
                    let actual = hash_file(&destination)?;
                    if actual == expected {
                        progress_(DownloadProgress {
                            sha256: expected,
                            url: Some(url.clone()),
                            attempt,
                            downloaded_bytes: expected_size,
                            expected_bytes: expected_size,
                            cache_hit: false,
                            finished: true,
                        });
                        return Ok(ArtifactDownload {
                            path: destination,
                            cache_hit: false,
                            source_url: Some(url.clone()),
                        });
                    }
                    return Err(LocalError::DigestMismatch {
                        path: destination,
                        expected,
                        actual,
                    });
                }
                fs::rename(&part, &destination).at(&destination)?;
                progress_(DownloadProgress {
                    sha256: expected,
                    url: Some(url.clone()),
                    attempt,
                    downloaded_bytes: expected_size,
                    expected_bytes: expected_size,
                    cache_hit: false,
                    finished: true,
                });
                return Ok(ArtifactDownload {
                    path: destination,
                    cache_hit: false,
                    source_url: Some(url.clone()),
                });
            }
            Err(error) => {
                let _ = fs::remove_file(&part);
                attempts.push(format!("{url}: {error}"));
            }
        }
    }
    Err(LocalError::ArtifactDownload {
        hash: expected,
        attempts: attempts.join("; "),
    })
}

fn download_one<F: ArtifactFetcher>(
    fetcher: &F,
    url: &Url,
    part: &Path,
    expected_size: u64,
    expected_hash: &str,
    mut progress_: impl FnMut(u64),
) -> Result<()> {
    let mut source = fetcher.open(url, expected_size)?;
    let parent = part
        .parent()
        .ok_or_else(|| LocalError::ArtifactNotCached(part.display().to_string()))?;
    fs::create_dir_all(parent).at(parent)?;
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(part)
        .at(part)?;
    let result = (|| -> Result<()> {
        let mut hasher = Sha256::new();
        let mut total = 0_u64;
        let mut buffer = [0_u8; 128 * 1024];
        loop {
            let count = source.read(&mut buffer).at(url.as_str())?;
            if count == 0 {
                break;
            }
            total = total.saturating_add(count as u64);
            if total > expected_size {
                return Err(LocalError::SizeMismatch {
                    path: part.to_path_buf(),
                    expected: expected_size,
                    actual: total,
                });
            }
            hasher.update(&buffer[..count]);
            output.write_all(&buffer[..count]).at(part)?;
            progress_(total);
        }
        if total != expected_size {
            return Err(LocalError::SizeMismatch {
                path: part.to_path_buf(),
                expected: expected_size,
                actual: total,
            });
        }
        let actual = hex::encode(hasher.finalize());
        if actual != expected_hash {
            return Err(LocalError::DigestMismatch {
                path: part.to_path_buf(),
                expected: expected_hash.into(),
                actual,
            });
        }
        output.sync_all().at(part)?;
        Ok(())
    })();
    drop(output);
    result
}

fn validate_https_url(url: &Url) -> Result<()> {
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(LocalError::InvalidDownloadUrl(url.to_string()));
    }
    Ok(())
}

/// Imports an already downloaded file while preserving exactly the same checks as
/// the network path. Useful for offline recovery and desktop "open package" flows.
pub fn import_cached_artifact(
    store: &LocalStore,
    source: &Path,
    artifact: &Artifact,
) -> Result<ArtifactDownload> {
    if fs::metadata(source).at(source)?.len() != artifact.size {
        return Err(LocalError::SizeMismatch {
            path: source.to_path_buf(),
            expected: artifact.size,
            actual: fs::metadata(source).at(source)?.len(),
        });
    }
    let path = store.import_artifact(source, &artifact.sha256.to_string())?;
    Ok(ArtifactDownload {
        path,
        cache_hit: true,
        source_url: None,
    })
}

#[allow(dead_code)]
fn _assert_file_send(_: File) {}
