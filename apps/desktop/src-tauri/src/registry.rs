use crate::error::{CommandError, CommandResult};
use crate::model::{RegistryState, RegistryStatusDto};
use crate::state::{write_json_atomic, AppState, TrustedSnapshot};
use annw_mod_core::{
    verify_minisign, Hash256, MinisignPublicKey, ModManifest, RegistryClient, RegistryIndex,
    RuntimeManifest, ValidationOptions,
};
use annw_mod_local::{MetadataCache, Settings};
use reqwest::blocking::{Client, Response};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;
use url::Url;

pub const DEFAULT_API_HOST: &str =
    "https://raw.githubusercontent.com/xingyi-starry/annw-mod-meta/registry";
const MAX_SIGNATURE_SIZE: u64 = 64 * 1024;
const MAX_MANIFEST_SIZE: u64 = 4 * 1024 * 1024;
const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CachedManifestDocument {
    schema_version: u32,
    generation: u64,
    mods: Vec<CachedManifest>,
    runtimes: Vec<CachedManifest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CachedManifest {
    id: String,
    version: String,
    /// Exact bytes fetched from the immutable URL, represented as UTF-8 JSON.
    json: String,
}

#[derive(Clone)]
struct VerifiedCache {
    metadata: MetadataCache,
    snapshot: TrustedSnapshot,
}

pub fn effective_api_host(settings: &Settings) -> String {
    settings
        .api_host
        .as_deref()
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .unwrap_or(DEFAULT_API_HOST)
        .trim_end_matches('/')
        .to_string()
}

pub fn configured_public_key() -> CommandResult<Option<MinisignPublicKey>> {
    let encoded = option_env!("ANNW_REGISTRY_PUBLIC_KEY")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    #[cfg(debug_assertions)]
    let encoded = encoded.or_else(|| {
        std::env::var("ANNW_REGISTRY_PUBLIC_KEY")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    });
    encoded
        .map(|encoded| {
            MinisignPublicKey::from_key_file_contents(&encoded)
                .map_err(CommandError::from)
                .map_err(|error| CommandError::signature(error.message))
        })
        .transpose()
}

#[cfg(test)]
pub(crate) fn fixture_public_key() -> MinisignPublicKey {
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    // Synthetic automated-test-only identity, never a maintainer/release key.
    let verifying = ed25519_dalek::SigningKey::from_bytes(&[0x54; 32]).verifying_key();
    let mut bytes = b"Ed".to_vec();
    bytes.extend_from_slice(&[0x54; 8]);
    bytes.extend_from_slice(verifying.as_bytes());
    MinisignPublicKey::from_base64(&BASE64.encode(bytes)).expect("valid synthetic fixture key")
}

pub fn not_configured_status() -> RegistryStatusDto {
    RegistryStatusDto {
        state: RegistryState::Error,
        source: "not-configured".into(),
        refreshed_at: None,
        error: Some(
            "Registry signature public key is not configured; unsigned fallback is forbidden."
                .into(),
        ),
    }
}

pub fn online_status(host: &str, snapshot: &TrustedSnapshot) -> RegistryStatusDto {
    RegistryStatusDto {
        state: RegistryState::Ready,
        source: host.to_string(),
        refreshed_at: Some(snapshot.verified_at.clone()),
        error: None,
    }
}

pub fn cached_status(snapshot: &TrustedSnapshot, error: &CommandError) -> RegistryStatusDto {
    RegistryStatusDto {
        state: RegistryState::Error,
        source: "cache (offline)".into(),
        refreshed_at: Some(snapshot.verified_at.clone()),
        error: Some(format!(
            "Showing the last verified cache; online refresh failed [{}]: {}",
            error.code, error.message
        )),
    }
}

pub fn failed_status(error: &CommandError) -> RegistryStatusDto {
    if error.code == "not-configured" {
        return not_configured_status();
    }
    RegistryStatusDto {
        state: RegistryState::Error,
        source: "unavailable".into(),
        refreshed_at: None,
        error: Some(error.message.clone()),
    }
}

/// Loads and re-verifies both the signed index and every exact manifest byte.
/// A pretty-printed/parsed manifest cache is insufficient because its bytes would
/// no longer be covered by the digest in the signed index.
pub fn load_cached_snapshot(state: &AppState) -> CommandResult<Option<TrustedSnapshot>> {
    let Some(key) = configured_public_key()? else {
        return Ok(None);
    };
    load_verified_cache(state, &key).map(|cache| cache.map(|cache| cache.snapshot))
}

pub fn refresh(state: &AppState) -> CommandResult<TrustedSnapshot> {
    let _refresh_guard = state
        .inner
        .refresh_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(key) = configured_public_key()? else {
        return Err(CommandError::new(
            "not-configured",
            "Registry signature public key is not configured; unsigned fallback is forbidden.",
        ));
    };
    let settings = state.inner.store.settings()?;
    let host = effective_api_host(&settings);
    let previous = load_verified_cache(state, &key).unwrap_or_default();
    let client = RegistryClient::new(&host, key.clone(), ValidationOptions::default())?;
    let previous_index = previous.as_ref().map(|cached| &cached.snapshot.index);
    let etag = previous
        .as_ref()
        .and_then(|cached| cached.metadata.etag.as_deref());
    let fetched = client.fetch_index_with_etag(previous_index, etag)?;
    let Some(fetched) = fetched else {
        let cached = previous.ok_or_else(|| {
            CommandError::new(
                "registry-cache-missing",
                "Registry returned not-modified but no verified local snapshot exists.",
            )
        })?;
        let _work = state
            .inner
            .work_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if effective_api_host(&state.inner.store.settings()?) != host {
            return Err(CommandError::new(
                "settings-changed",
                "Mirror changed during metadata refresh.",
            ));
        }
        let mut snapshot = cached.snapshot;
        snapshot.verified_at = chrono::Utc::now().to_rfc3339();
        state.replace_snapshot(snapshot.clone());
        return Ok(snapshot);
    };

    // RegistryClient has already verified a signature. Fetching the detached bytes
    // again and verifying against the exact returned index gives LocalStore the complete
    // signed pair it requires for restart verification. No key is ever fetched from host.
    let transport = MetadataTransport::new()?;
    let signature_url = normalized_host(&host)?
        .join("v1/index.json.minisig")
        .map_err(|error| CommandError::new("invalid-url", error.to_string()))?;
    let signature = transport.read_https(signature_url, MAX_SIGNATURE_SIZE)?;
    verify_minisign(&fetched.index_json, &signature, &key).map_err(CommandError::from)?;
    let minisig = String::from_utf8(signature)
        .map_err(|_| CommandError::signature("registry signature is not valid UTF-8"))?;

    let (snapshot, document) = fetch_complete_snapshot(&fetched.index, &transport)?;
    retain_manifest_bytes(state, &document)?;
    let cache_path = manifest_cache_path(state, fetched.index.generation);
    write_json_atomic(&cache_path, &document)?;
    let verified_at_time = time::OffsetDateTime::now_utc();
    let index_json = String::from_utf8(fetched.index_json)
        .map_err(|_| CommandError::integrity("verified registry index is not valid UTF-8"))?;
    let metadata = MetadataCache {
        index_json,
        minisig,
        etag: fetched.etag,
        generation: fetched.index.generation,
        verified_at: verified_at_time,
    };
    let _work = state
        .inner
        .work_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if effective_api_host(&state.inner.store.settings()?) != host {
        return Err(CommandError::new(
            "settings-changed",
            "Mirror changed during metadata refresh.",
        ));
    }
    // This is the commit point. If it fails, the previous current.json remains
    // authoritative and the new manifest document is only an unreferenced orphan.
    state.inner.store.save_verified_metadata(&metadata)?;
    let mut snapshot = snapshot;
    snapshot.verified_at = format_time(verified_at_time)?;
    state.replace_snapshot(snapshot.clone());
    Ok(snapshot)
}

fn fetch_complete_snapshot(
    index: &RegistryIndex,
    transport: &MetadataTransport,
) -> CommandResult<(TrustedSnapshot, CachedManifestDocument)> {
    let mut manifests = BTreeMap::new();
    let mut cached_mods = Vec::new();
    for (id, references) in &index.mods {
        let mut versions = BTreeMap::new();
        for reference in references {
            let url = https_url(&reference.manifest_url)?;
            let bytes = transport.read_https(url, MAX_MANIFEST_SIZE)?;
            if Hash256::digest(&bytes) != reference.manifest_sha256 {
                return Err(CommandError::integrity(format!(
                    "Manifest {} {} SHA-256 differs from the signed index.",
                    id, reference.version
                )));
            }
            let manifest: ModManifest = serde_json::from_slice(&bytes)?;
            manifest.validate()?;
            if manifest.id() != id || manifest.version() != &reference.version {
                return Err(CommandError::integrity(format!(
                    "Manifest identity/version for {id} {} differs from its index entry.",
                    reference.version
                )));
            }
            cached_mods.push(CachedManifest {
                id: id.to_string(),
                version: reference.version.to_string(),
                json: String::from_utf8(bytes)
                    .map_err(|_| CommandError::integrity("manifest is not valid UTF-8"))?,
            });
            versions.insert(reference.version.clone(), manifest);
        }
        manifests.insert(id.clone(), versions);
    }

    let mut runtimes = BTreeMap::new();
    let mut cached_runtimes = Vec::new();
    for (id, references) in &index.runtimes {
        let mut versions = BTreeMap::new();
        for reference in references {
            let url = https_url(&reference.manifest_url)?;
            let bytes = transport.read_https(url, MAX_MANIFEST_SIZE)?;
            if Hash256::digest(&bytes) != reference.manifest_sha256 {
                return Err(CommandError::integrity(format!(
                    "Runtime manifest {id} {} SHA-256 differs from the signed index.",
                    reference.version
                )));
            }
            let manifest: RuntimeManifest = serde_json::from_slice(&bytes)?;
            manifest.validate()?;
            if &manifest.runtime.id != id || manifest.runtime.version != reference.version {
                return Err(CommandError::integrity(format!(
                    "Runtime manifest identity/version for {id} {} differs from its index entry.",
                    reference.version
                )));
            }
            cached_runtimes.push(CachedManifest {
                id: id.clone(),
                version: reference.version.to_string(),
                json: String::from_utf8(bytes)
                    .map_err(|_| CommandError::integrity("runtime manifest is not valid UTF-8"))?,
            });
            versions.insert(reference.version.to_string(), manifest);
        }
        runtimes.insert(id.clone(), versions);
    }
    let index = index.clone();
    let snapshot = TrustedSnapshot {
        verified_at: index.issued_at.clone(),
        index,
        manifests,
        runtimes,
    };
    let document = CachedManifestDocument {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        generation: snapshot.index.generation,
        mods: cached_mods,
        runtimes: cached_runtimes,
    };
    Ok((snapshot, document))
}

fn load_verified_cache(
    state: &AppState,
    key: &MinisignPublicKey,
) -> CommandResult<Option<VerifiedCache>> {
    let Some(metadata) = state.inner.store.metadata_cache()? else {
        return Ok(None);
    };
    verify_minisign(
        metadata.index_json.as_bytes(),
        metadata.minisig.as_bytes(),
        key,
    )
    .map_err(CommandError::from)?;
    let index: RegistryIndex = serde_json::from_str(&metadata.index_json)?;
    index.validate()?;
    if index.generation != metadata.generation {
        return Err(CommandError::integrity(
            "cached metadata generation differs from signed index",
        ));
    }
    let document_path = manifest_cache_path(state, index.generation);
    if !document_path.is_file() {
        return Ok(None);
    }
    let document: CachedManifestDocument = serde_json::from_slice(&fs::read(&document_path)?)?;
    if document.schema_version != SNAPSHOT_SCHEMA_VERSION || document.generation != index.generation
    {
        return Err(CommandError::integrity(
            "cached manifest document schema/generation mismatch",
        ));
    }
    let snapshot = verify_cached_manifests(&index, document.clone())?;
    retain_manifest_bytes(state, &document)?;
    if snapshot.manifests.len() != index.mods.len()
        || snapshot.runtimes.len() != index.runtimes.len()
        || snapshot.manifests.iter().any(|(id, versions)| {
            index
                .mods
                .get(id)
                .is_none_or(|expected| expected.len() != versions.len())
        })
        || snapshot.runtimes.iter().any(|(id, versions)| {
            index
                .runtimes
                .get(id)
                .is_none_or(|expected| expected.len() != versions.len())
        })
    {
        return Err(CommandError::integrity(
            "cached manifest set is incomplete or differs from the signed index",
        ));
    }
    Ok(Some(VerifiedCache {
        snapshot: TrustedSnapshot {
            verified_at: format_time(metadata.verified_at)?,
            ..snapshot
        },
        metadata,
    }))
}

fn verify_cached_manifests(
    index: &RegistryIndex,
    document: CachedManifestDocument,
) -> CommandResult<TrustedSnapshot> {
    let mut manifests = BTreeMap::new();
    for cached in document.mods {
        let id = cached.id.parse::<annw_mod_core::ModId>()?;
        let version = cached.version.parse::<annw_mod_core::PackageVersion>()?;
        let reference = index
            .mods
            .get(&id)
            .and_then(|entries| entries.iter().find(|entry| entry.version == version))
            .ok_or_else(|| {
                CommandError::integrity("cache contains a manifest absent from signed index")
            })?;
        if Hash256::digest(cached.json.as_bytes()) != reference.manifest_sha256 {
            return Err(CommandError::integrity(format!(
                "Cached manifest {id} {version} failed SHA-256 verification."
            )));
        }
        let manifest: ModManifest = serde_json::from_str(&cached.json)?;
        manifest.validate()?;
        if manifest.id() != &id || manifest.version() != &version {
            return Err(CommandError::integrity(
                "cached manifest identity/version mismatch",
            ));
        }
        let versions = manifests.entry(id).or_insert_with(BTreeMap::new);
        if versions.insert(version, manifest).is_some() {
            return Err(CommandError::integrity("duplicate cached mod manifest"));
        }
    }
    let mut runtimes = BTreeMap::new();
    for cached in document.runtimes {
        let version = cached.version.parse::<annw_mod_core::RuntimeVersion>()?;
        let reference = index
            .runtimes
            .get(&cached.id)
            .and_then(|entries| entries.iter().find(|entry| entry.version == version))
            .ok_or_else(|| {
                CommandError::integrity("cache contains a runtime absent from signed index")
            })?;
        if Hash256::digest(cached.json.as_bytes()) != reference.manifest_sha256 {
            return Err(CommandError::integrity(format!(
                "Cached runtime manifest {} {version} failed SHA-256 verification.",
                cached.id
            )));
        }
        let manifest: RuntimeManifest = serde_json::from_str(&cached.json)?;
        manifest.validate()?;
        if manifest.runtime.id != cached.id || manifest.runtime.version != version {
            return Err(CommandError::integrity(
                "cached runtime identity/version mismatch",
            ));
        }
        let versions = runtimes.entry(cached.id).or_insert_with(BTreeMap::new);
        if versions.insert(version.to_string(), manifest).is_some() {
            return Err(CommandError::integrity("duplicate cached runtime manifest"));
        }
    }
    Ok(TrustedSnapshot {
        index: index.clone(),
        verified_at: index.issued_at.clone(),
        manifests,
        runtimes,
    })
}

pub(crate) fn retained_manifest_json(
    store: &annw_mod_local::LocalStore,
    digest: &str,
) -> Option<String> {
    let hash = digest.parse::<Hash256>().ok()?;
    let bytes = fs::read(
        store
            .paths()
            .metadata
            .join("manifests-by-sha256")
            .join(format!("{hash}.json")),
    )
    .ok()?;
    let json: String = serde_json::from_slice(&bytes).ok()?;
    (Hash256::digest(json.as_bytes()) == hash).then_some(json)
}

// Exact immutable documents survive registry generations and artifact-cache cleanup.
fn retain_manifest_bytes(state: &AppState, document: &CachedManifestDocument) -> CommandResult<()> {
    let root = state
        .inner
        .store
        .paths()
        .metadata
        .join("manifests-by-sha256");
    fs::create_dir_all(&root)?;
    for cached in document.mods.iter().chain(&document.runtimes) {
        let hash = Hash256::digest(cached.json.as_bytes());
        let path = root.join(format!("{hash}.json"));
        if !path.exists() {
            write_json_atomic(&path, &cached.json)?;
        }
    }
    Ok(())
}

fn manifest_cache_path(state: &AppState, generation: u64) -> PathBuf {
    state
        .inner
        .store
        .paths()
        .metadata
        .join(format!("manifests-{generation}.json"))
}

fn format_time(value: time::OffsetDateTime) -> CommandResult<String> {
    value
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|error| CommandError::new("invalid-local-state", error.to_string()))
}

fn normalized_host(host: &str) -> CommandResult<Url> {
    let mut url = https_url(host)?;
    if !url.path().ends_with('/') {
        url.set_path(&format!("{}/", url.path()));
    }
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

fn https_url(value: &str) -> CommandResult<Url> {
    let url =
        Url::parse(value).map_err(|error| CommandError::new("invalid-url", error.to_string()))?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(CommandError::new(
            "invalid-url",
            format!("Refusing non-HTTPS or credentialed metadata URL {value}."),
        ));
    }
    Ok(url)
}

struct MetadataTransport {
    client: Client,
}

impl MetadataTransport {
    fn new() -> CommandResult<Self> {
        let client = Client::builder()
            .use_rustls_tls()
            .redirect(reqwest::redirect::Policy::limited(5))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .user_agent(concat!("annw-mod-manager/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| CommandError::new("registry-unavailable", error.to_string()))?;
        Ok(Self { client })
    }

    fn read_https(&self, url: Url, maximum: u64) -> CommandResult<Vec<u8>> {
        let response = self
            .client
            .get(url)
            .send()
            .map_err(|error| CommandError::new("registry-unavailable", error.to_string()))?;
        read_success_limited(response, maximum)
    }
}

fn read_success_limited(response: Response, maximum: u64) -> CommandResult<Vec<u8>> {
    if !response.status().is_success() {
        return Err(CommandError::new(
            "registry-unavailable",
            format!("metadata endpoint returned HTTP {}", response.status()),
        ));
    }
    if response.url().scheme() != "https" {
        return Err(CommandError::new(
            "invalid-url",
            "metadata redirect downgraded away from HTTPS",
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > maximum)
    {
        return Err(CommandError::integrity(format!(
            "metadata response exceeds {maximum} bytes"
        )));
    }
    let mut bytes = Vec::new();
    response
        .take(maximum.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > maximum {
        return Err(CommandError::integrity(format!(
            "metadata response exceeds {maximum} bytes"
        )));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_metadata_survives_registry_generations_and_rejects_corruption() {
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::initialize_for_test(temp.path()).unwrap();
        let old = "{\"name\":\"Installed version metadata\"}";
        let old_hash = Hash256::digest(old.as_bytes()).to_string();
        let mut document = CachedManifestDocument {
            schema_version: 1,
            generation: 1,
            mods: vec![CachedManifest {
                id: "fixture.mod".into(),
                version: "1.0.0".into(),
                json: old.into(),
            }],
            runtimes: vec![],
        };
        retain_manifest_bytes(&state, &document).unwrap();
        document.generation = 2;
        document.mods[0].version = "2.0.0".into();
        document.mods[0].json = "{\"name\":\"New version metadata\"}".into();
        retain_manifest_bytes(&state, &document).unwrap();
        assert_eq!(
            retained_manifest_json(&state.inner.store, &old_hash).as_deref(),
            Some(old)
        );
        let path = state
            .inner
            .store
            .paths()
            .metadata
            .join("manifests-by-sha256")
            .join(format!("{old_hash}.json"));
        write_json_atomic(&path, &"modified metadata").unwrap();
        assert!(retained_manifest_json(&state.inner.store, &old_hash).is_none());
        assert!(retained_manifest_json(&state.inner.store, "../escape").is_none());
    }

    #[test]
    fn default_host_is_used_without_persisted_override() {
        assert_eq!(effective_api_host(&Settings::default()), DEFAULT_API_HOST);
        assert_eq!(
            effective_api_host(&Settings {
                api_host: Some("https://registry.example/base/".into()),
                ..Settings::default()
            }),
            "https://registry.example/base"
        );
    }

    #[test]
    fn fixture_factory_is_test_only_and_parseable() {
        let fixture = fixture_public_key();
        assert_eq!(fixture.to_base64().len(), 56);
    }

    #[test]
    fn rejects_insecure_manifest_transport() {
        assert!(https_url("http://example.com/manifest.json").is_err());
        assert!(https_url("https://user@example.com/manifest.json").is_err());
    }
}
