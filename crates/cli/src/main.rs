use annw_mod_core::{
    manifest::validate_url, verify_minisign, verify_zip_archive, verify_zip_archive_with_ignored,
    ArchiveLimits, Artifact, Hash256, ManifestKind, MinisignPublicKey, ModManifest, RegistryIndex,
    RuntimeManifest, ValidationOptions, VersionedManifestRef,
};
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use clap::{Args, Parser, Subcommand, ValueEnum};
use reqwest::StatusCode;
use serde::Deserialize;
use std::{
    fs::File,
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::Command,
};
use url::Url;
use walkdir::WalkDir;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

#[derive(Parser)]
#[command(
    name = "annw-mod-tool",
    version,
    about = "Build and verify ANNW mod registry data"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Validate or deterministically package a mod manifest.
    Manifest {
        #[command(subcommand)]
        command: ManifestCommand,
    },
    /// Fully verify an archive against a manifest.
    Archive {
        #[command(subcommand)]
        command: ArchiveCommand,
    },
    /// Export JSON Schema.
    Schema {
        #[command(subcommand)]
        command: SchemaCommand,
    },
    /// Build, sign or verify a registry index.
    Index {
        #[command(subcommand)]
        command: IndexCommand,
    },
    /// Create a content-addressed static mirror.
    Mirror {
        #[command(subcommand)]
        command: MirrorCommand,
    },
}

#[derive(Subcommand)]
enum ManifestCommand {
    Validate {
        manifest: PathBuf,
        #[arg(long, value_enum, default_value = "mod")]
        kind: KindArg,
        #[command(flatten)]
        policy: PolicyArgs,
    },
    Pack {
        payload_dir: PathBuf,
        draft_manifest: PathBuf,
        output_zip: PathBuf,
        /// Destination for the completed manifest; the draft remains unchanged.
        #[arg(long)]
        manifest_out: PathBuf,
        #[command(flatten)]
        policy: PolicyArgs,
    },
}

#[derive(Subcommand)]
enum ArchiveCommand {
    Verify {
        archive: PathBuf,
        manifest: PathBuf,
        #[arg(long, value_enum, default_value = "mod")]
        kind: KindArg,
        #[command(flatten)]
        policy: PolicyArgs,
    },
}

#[derive(Subcommand)]
enum SchemaCommand {
    Export {
        /// Write to stdout when omitted.
        output: Option<PathBuf>,
        /// Emit separate mod, runtime and index schemas into this directory.
        #[arg(long, conflicts_with = "output")]
        output_dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum IndexCommand {
    Build {
        manifest_dir: PathBuf,
        output: PathBuf,
        api_host: String,
        previous: Option<PathBuf>,
        #[arg(long)]
        issued_at: Option<DateTime<Utc>>,
        #[command(flatten)]
        policy: PolicyArgs,
    },
    Sign {
        index: PathBuf,
        secret_key: PathBuf,
        signature: PathBuf,
        /// External minisign executable; no private key handling in core.
        #[arg(long, default_value = "minisign")]
        minisign: PathBuf,
    },
    Verify {
        index: PathBuf,
        signature: PathBuf,
        public_key: PathBuf,
        #[command(flatten)]
        policy: PolicyArgs,
    },
}

#[derive(Subcommand)]
enum MirrorCommand {
    Sync {
        /// Local path or HTTPS URL of index.json. Local HTTP/file require flags.
        index: String,
        /// Defaults to `<index>.minisig`.
        #[arg(long)]
        signature: Option<String>,
        public_key: PathBuf,
        output: PathBuf,
        /// Existing mirror to try before original artifact URLs.
        artifact_host: Option<String>,
        #[command(flatten)]
        policy: PolicyArgs,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum KindArg {
    Mod,
    Runtime,
}

#[derive(Clone, Debug, Default, Args)]
struct PolicyArgs {
    /// Testing only: permit file:// sources.
    #[arg(long)]
    allow_file_urls: bool,
    /// Testing only: permit HTTP on localhost/loopback.
    #[arg(long)]
    allow_local_http: bool,
}

impl From<&PolicyArgs> for ValidationOptions {
    fn from(value: &PolicyArgs) -> Self {
        Self {
            allow_file_urls: value.allow_file_urls,
            allow_local_http_urls: value.allow_local_http,
        }
    }
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Commands::Manifest { command } => match command {
            ManifestCommand::Validate {
                manifest,
                kind,
                policy,
            } => validate_manifest_command(&manifest, kind, &(&policy).into()),
            ManifestCommand::Pack {
                payload_dir,
                draft_manifest,
                output_zip,
                manifest_out,
                policy,
            } => pack_mod(
                &payload_dir,
                &draft_manifest,
                &output_zip,
                &manifest_out,
                &(&policy).into(),
            ),
        },
        Commands::Archive {
            command:
                ArchiveCommand::Verify {
                    archive,
                    manifest,
                    kind,
                    policy,
                },
        } => verify_archive_command(&archive, &manifest, kind, &(&policy).into()),
        Commands::Schema {
            command: SchemaCommand::Export { output, output_dir },
        } => export_schema(output.as_deref(), output_dir.as_deref()),
        Commands::Index { command } => match command {
            IndexCommand::Build {
                manifest_dir,
                output,
                api_host,
                previous,
                issued_at,
                policy,
            } => build_index(
                &manifest_dir,
                &output,
                &api_host,
                previous.as_deref(),
                issued_at,
                &(&policy).into(),
            ),
            IndexCommand::Sign {
                index,
                secret_key,
                signature,
                minisign,
            } => {
                let status = Command::new(&minisign)
                    .arg("-Sm")
                    .arg(&index)
                    .arg("-s")
                    .arg(&secret_key)
                    .arg("-x")
                    .arg(&signature)
                    .status()
                    .with_context(|| format!("failed to execute {}", minisign.display()))?;
                if !status.success() {
                    bail!("minisign exited with {status}");
                }
                Ok(())
            }
            IndexCommand::Verify {
                index,
                signature,
                public_key,
                policy,
            } => {
                let key = read_public_key(&public_key)?;
                verify_minisign(&read(&index)?, &read(&signature)?, &key)?;
                let parsed: RegistryIndex = serde_json::from_slice(&read(&index)?)?;
                parsed.validate_with_options(&(&policy).into())?;
                println!("verified index generation {}", parsed.generation);
                Ok(())
            }
        },
        Commands::Mirror {
            command:
                MirrorCommand::Sync {
                    index,
                    signature,
                    public_key,
                    output,
                    artifact_host,
                    policy,
                },
        } => mirror_sync(
            &index,
            signature.as_deref(),
            &public_key,
            &output,
            artifact_host.as_deref(),
            &(&policy).into(),
        ),
    }
}

fn validate_manifest_command(
    path: &Path,
    kind: KindArg,
    options: &ValidationOptions,
) -> Result<()> {
    let bytes = read(path)?;
    match kind {
        KindArg::Mod => ModManifest::from_json_slice(&bytes)?.validate_with_options(options)?,
        KindArg::Runtime => {
            RuntimeManifest::from_json_slice(&bytes)?.validate_with_options(options)?
        }
    }
    println!("valid {}", path.display());
    Ok(())
}

fn verify_archive_command(
    archive: &Path,
    manifest: &Path,
    kind: KindArg,
    options: &ValidationOptions,
) -> Result<()> {
    let bytes = read(manifest)?;
    match kind {
        KindArg::Mod => {
            let manifest = ModManifest::from_json_slice(&bytes)?;
            manifest.validate_with_options(options)?;
            verify_zip_archive(
                archive,
                &manifest.artifact,
                &manifest.files,
                &ArchiveLimits::default(),
            )?;
        }
        KindArg::Runtime => {
            let manifest = RuntimeManifest::from_json_slice(&bytes)?;
            manifest.validate_with_options(options)?;
            verify_zip_archive_with_ignored(
                archive,
                &manifest.artifact,
                &manifest.files,
                &manifest.ignored_archive_entries,
                &ArchiveLimits::default(),
            )?;
        }
    }
    println!("verified {}", archive.display());
    Ok(())
}

fn pack_mod(
    payload_dir: &Path,
    draft_path: &Path,
    output_zip: &Path,
    manifest_out: &Path,
    options: &ValidationOptions,
) -> Result<()> {
    let mut manifest = ModManifest::from_json_slice(&read(draft_path)?)?;
    let mut draft = manifest.clone();
    // Zero is a convenient conventional placeholder for pack's two generated
    // artifact fields. Files still require their real size and hashes.
    if draft.artifact.size == 0 {
        draft.artifact.size = 1;
    }
    draft.validate_with_options(options)?;

    let mut declared = manifest.files.clone();
    declared.sort_by(|a, b| a.archive_path.cmp(&b.archive_path));
    let declared_paths: std::collections::BTreeSet<_> =
        declared.iter().map(|f| f.archive_path.as_str()).collect();
    for entry in WalkDir::new(payload_dir).follow_links(false) {
        let entry = entry?;
        if entry.file_type().is_symlink() {
            bail!("payload symlink {} is forbidden", entry.path().display());
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let relative = entry
            .path()
            .strip_prefix(payload_dir)?
            .to_str()
            .ok_or_else(|| anyhow!("payload path is not UTF-8"))?
            .replace('\\', "/");
        if !declared_paths.contains(relative.as_str()) {
            bail!("payload file {relative:?} is not registered; top-level README/licenses are never packed implicitly");
        }
    }

    if let Some(parent) = output_zip.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(output_zip)?;
    let mut zip = ZipWriter::new(BufWriter::new(file));
    let options_zip = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(6))
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    for payload in &declared {
        let source = payload_dir.join(
            payload
                .archive_path
                .replace('/', std::path::MAIN_SEPARATOR_STR),
        );
        let bytes = read(&source)
            .with_context(|| format!("reading declared payload {}", source.display()))?;
        if bytes.len() as u64 != payload.size {
            bail!("{} size differs from draft", payload.archive_path);
        }
        if Hash256::digest(&bytes) != payload.sha256 {
            bail!("{} SHA-256 differs from draft", payload.archive_path);
        }
        zip.start_file(&payload.archive_path, options_zip)?;
        zip.write_all(&bytes)?;
    }
    zip.finish()?.flush()?;
    manifest.artifact.size = std::fs::metadata(output_zip)?.len();
    manifest.artifact.sha256 = Hash256::digest_file(output_zip)?;
    verify_zip_archive(
        output_zip,
        &manifest.artifact,
        &manifest.files,
        &ArchiveLimits::default(),
    )?;
    write_json(manifest_out, &manifest)?;
    println!(
        "packed {} bytes, SHA-256 {}",
        manifest.artifact.size, manifest.artifact.sha256
    );
    Ok(())
}

fn export_schema(output: Option<&Path>, output_dir: Option<&Path>) -> Result<()> {
    if let Some(directory) = output_dir {
        write_json(
            &directory.join("mod-manifest.schema.json"),
            &annw_mod_core::mod_manifest_schema(),
        )?;
        write_json(
            &directory.join("runtime-manifest.schema.json"),
            &annw_mod_core::runtime_manifest_schema(),
        )?;
        write_json(
            &directory.join("index.schema.json"),
            &annw_mod_core::index_schema(),
        )?;
        println!("wrote three schemas to {}", directory.display());
        return Ok(());
    }
    let bytes = serde_json::to_vec_pretty(&annw_mod_core::json_schema())?;
    if let Some(path) = output {
        write_bytes(path, &bytes)?;
        println!("wrote {}", path.display());
    } else {
        std::io::stdout().write_all(&bytes)?;
        std::io::stdout().write_all(b"\n")?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Header {
    kind: ManifestKind,
}

fn build_index(
    source: &Path,
    output: &Path,
    api_host: &str,
    previous: Option<&Path>,
    issued_at: Option<DateTime<Utc>>,
    options: &ValidationOptions,
) -> Result<()> {
    let base = base_url(api_host, options)?;
    let generation = match previous {
        Some(path) => {
            let previous: RegistryIndex = serde_json::from_slice(&read(path)?)?;
            previous.validate_with_options(options)?;
            previous
                .generation
                .checked_add(1)
                .ok_or_else(|| anyhow!("generation overflow"))?
        }
        None => 1,
    };
    let mut index = RegistryIndex::new(generation, issued_at.unwrap_or_else(Utc::now))?;
    let mut source_files = Vec::new();
    for entry in WalkDir::new(source).follow_links(false) {
        let entry = entry?;
        if entry.file_type().is_file()
            && entry.path().extension().and_then(|e| e.to_str()) == Some("json")
        {
            if output.exists() && entry.path().starts_with(output) {
                continue;
            }
            source_files.push(entry.into_path());
        }
    }
    source_files.sort();
    if source_files.is_empty() {
        bail!("no JSON manifests found");
    }
    for path in source_files {
        let bytes = read(&path)?;
        match serde_json::from_slice::<Header>(&bytes)?.kind {
            ManifestKind::Mod => {
                let manifest = ModManifest::from_json_slice(&bytes)?;
                manifest.validate_with_options(options)?;
                let version = manifest.version().clone();
                let id = manifest.id().clone();
                insert_mod_ref(
                    &mut index,
                    &manifest,
                    &bytes,
                    manifest_url(&base, id.as_str(), &version.to_string())?,
                );
                copy_manifest(
                    output,
                    "manifests",
                    id.as_str(),
                    &version.to_string(),
                    &bytes,
                )?;
            }
            ManifestKind::Runtime => {
                let manifest = RuntimeManifest::from_json_slice(&bytes)?;
                manifest.validate_with_options(options)?;
                let version = manifest.runtime.version.clone();
                let id = manifest.runtime.id.clone();
                insert_runtime_ref(
                    &mut index,
                    &manifest,
                    &bytes,
                    runtime_manifest_url(&base, &id, &version.to_string())?,
                );
                copy_manifest(output, "runtimes", &id, &version.to_string(), &bytes)?;
            }
        }
    }
    index.sort_versions();
    index.validate_with_options(options)?;
    let index_path = output.join("v1/index.json");
    write_json(&index_path, &index)?;
    println!("built generation {generation} at {}", index_path.display());
    Ok(())
}

fn insert_mod_ref(index: &mut RegistryIndex, manifest: &ModManifest, bytes: &[u8], url: String) {
    index
        .mods
        .entry(manifest.id().clone())
        .or_default()
        .push(VersionedManifestRef {
            version: manifest.version().clone(),
            manifest_url: url,
            manifest_sha256: Hash256::digest(bytes),
        });
}

fn insert_runtime_ref(
    index: &mut RegistryIndex,
    manifest: &RuntimeManifest,
    bytes: &[u8],
    url: String,
) {
    index
        .runtimes
        .entry(manifest.runtime.id.clone())
        .or_default()
        .push(annw_mod_core::RuntimeManifestRef {
            version: manifest.runtime.version.clone(),
            manifest_url: url,
            manifest_sha256: Hash256::digest(bytes),
        });
}

fn copy_manifest(
    output: &Path,
    category: &str,
    id: &str,
    version: &str,
    bytes: &[u8],
) -> Result<()> {
    write_bytes(
        &output
            .join("v1")
            .join(category)
            .join(id)
            .join(format!("{version}.json")),
        bytes,
    )
}

fn mirror_sync(
    index_location: &str,
    signature_location: Option<&str>,
    public_key: &Path,
    output: &Path,
    artifact_host: Option<&str>,
    options: &ValidationOptions,
) -> Result<()> {
    let index_bytes = read_location(index_location, options, 16 * 1024 * 1024)?;
    let default_signature = format!("{index_location}.minisig");
    let signature_bytes = read_location(
        signature_location.unwrap_or(&default_signature),
        options,
        64 * 1024,
    )?;
    verify_minisign(
        &index_bytes,
        &signature_bytes,
        &read_public_key(public_key)?,
    )?;
    let index: RegistryIndex = serde_json::from_slice(&index_bytes)?;
    index.validate_with_options(options)?;

    for (id, entries) in &index.mods {
        for entry in entries {
            let (manifest, bytes) = fetch_mod_manifest(entry, options)?;
            if manifest.id() != id || manifest.version() != &entry.version {
                bail!("mod identity/version differs from index");
            }
            mirror_artifact(
                &manifest.artifact,
                &manifest.files,
                &[],
                output,
                artifact_host,
                options,
            )?;
            copy_manifest(
                output,
                "manifests",
                id.as_str(),
                &entry.version.to_string(),
                &bytes,
            )?;
        }
    }
    for (id, entries) in &index.runtimes {
        for entry in entries {
            let (manifest, bytes) = fetch_runtime_manifest(entry, options)?;
            if &manifest.runtime.id != id || manifest.runtime.version != entry.version {
                bail!("runtime identity/version differs from index");
            }
            mirror_artifact(
                &manifest.artifact,
                &manifest.files,
                &manifest.ignored_archive_entries,
                output,
                artifact_host,
                options,
            )?;
            copy_manifest(output, "runtimes", id, &entry.version.to_string(), &bytes)?;
        }
    }
    write_bytes(&output.join("v1/index.json"), &index_bytes)?;
    write_bytes(&output.join("v1/index.json.minisig"), &signature_bytes)?;
    println!(
        "mirrored generation {} into {}",
        index.generation,
        output.display()
    );
    Ok(())
}

fn fetch_mod_manifest(
    entry: &VersionedManifestRef,
    options: &ValidationOptions,
) -> Result<(ModManifest, Vec<u8>)> {
    let bytes = read_location(&entry.manifest_url, options, 4 * 1024 * 1024)?;
    verify_manifest_hash(&bytes, &entry.manifest_url, entry.manifest_sha256)?;
    let manifest = ModManifest::from_json_slice(&bytes)?;
    manifest.validate_with_options(options)?;
    Ok((manifest, bytes))
}

fn fetch_runtime_manifest(
    entry: &annw_mod_core::RuntimeManifestRef,
    options: &ValidationOptions,
) -> Result<(RuntimeManifest, Vec<u8>)> {
    let bytes = read_location(&entry.manifest_url, options, 4 * 1024 * 1024)?;
    verify_manifest_hash(&bytes, &entry.manifest_url, entry.manifest_sha256)?;
    let manifest = RuntimeManifest::from_json_slice(&bytes)?;
    manifest.validate_with_options(options)?;
    Ok((manifest, bytes))
}

fn verify_manifest_hash(bytes: &[u8], manifest_url: &str, expected_hash: Hash256) -> Result<()> {
    if Hash256::digest(bytes) != expected_hash {
        bail!("manifest hash mismatch for {manifest_url}");
    }
    Ok(())
}

fn mirror_artifact(
    artifact: &Artifact,
    files: &[annw_mod_core::PayloadFile],
    ignored: &[String],
    output: &Path,
    artifact_host: Option<&str>,
    options: &ValidationOptions,
) -> Result<()> {
    let destination = annw_mod_core::artifact_cache_path(output.join("v1"), &artifact.sha256);
    if destination.exists() {
        verify_zip_archive_with_ignored(
            &destination,
            artifact,
            files,
            ignored,
            &ArchiveLimits::default(),
        )?;
        return Ok(());
    }
    let candidates =
        annw_mod_core::artifact_candidate_urls_with_policy(artifact, artifact_host, options)?;
    let mut last_error = None;
    for candidate in candidates {
        match read_location(candidate.as_str(), options, artifact.size) {
            Ok(bytes) if bytes.len() as u64 != artifact.size => {
                last_error = Some(anyhow!("artifact size mismatch from {candidate}"))
            }
            Ok(bytes) if Hash256::digest(&bytes) != artifact.sha256 => {
                last_error = Some(anyhow!("artifact hash mismatch from {candidate}"))
            }
            Ok(bytes) => {
                if let Some(parent) = destination.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut temporary = tempfile::NamedTempFile::new_in(destination.parent().unwrap())?;
                temporary.write_all(&bytes)?;
                temporary.flush()?;
                verify_zip_archive_with_ignored(
                    temporary.path(),
                    artifact,
                    files,
                    ignored,
                    &ArchiveLimits::default(),
                )?;
                temporary.persist(&destination)?;
                return Ok(());
            }
            Err(error) => last_error = Some(error.context(format!("downloading {candidate}"))),
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow!("no artifact candidates")))
}

fn read_location(location: &str, options: &ValidationOptions, maximum: u64) -> Result<Vec<u8>> {
    if Path::new(location).exists() && !location.contains("://") {
        return read_limited_file(Path::new(location), maximum);
    }
    let url = validate_url(location, options)?;
    if url.scheme() == "file" {
        let path = url
            .to_file_path()
            .map_err(|_| anyhow!("invalid file URL {url}"))?;
        return read_limited_file(&path, maximum);
    }
    let client = reqwest::blocking::Client::builder()
        .use_rustls_tls()
        .build()?;
    let response = client.get(url).send()?;
    if response.status() != StatusCode::OK {
        bail!("HTTP {} for {location}", response.status());
    }
    if response
        .content_length()
        .is_some_and(|length| length > maximum)
    {
        bail!("response exceeds {maximum} bytes");
    }
    let mut bytes = Vec::new();
    response.take(maximum + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > maximum {
        bail!("response exceeds {maximum} bytes");
    }
    Ok(bytes)
}

fn read_limited_file(path: &Path, maximum: u64) -> Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(maximum + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > maximum {
        bail!("{} exceeds {maximum} bytes", path.display());
    }
    Ok(bytes)
}

fn read_public_key(path: &Path) -> Result<MinisignPublicKey> {
    Ok(MinisignPublicKey::from_key_file_contents(
        &String::from_utf8(read(path)?)?,
    )?)
}

fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).with_context(|| format!("reading {}", path.display()))
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    write_bytes(path, &bytes)
}

fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

fn base_url(value: &str, options: &ValidationOptions) -> Result<Url> {
    let mut url = validate_url(value, options)?;
    if !url.path().ends_with('/') {
        url.set_path(&format!("{}/", url.path()));
    }
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

fn manifest_url(base: &Url, id: &str, version: &str) -> Result<String> {
    Ok(base
        .join(&format!("v1/manifests/{id}/{version}.json"))?
        .to_string())
}

fn runtime_manifest_url(base: &Url, id: &str, version: &str) -> Result<String> {
    Ok(base
        .join(&format!("v1/runtimes/{id}/{version}.json"))?
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> ModManifest {
        ModManifest {
            schema_version: 1,
            kind: ManifestKind::Mod,
            mod_metadata: annw_mod_core::ModMetadata {
                id: "example".parse().unwrap(),
                name: "Example".into(),
                version: "1.0.0".parse().unwrap(),
                description: "test".into(),
                authors: vec!["fixture".into()],
                license: "MIT".into(),
                homepage: None,
            },
            game: annw_mod_core::GameRequirement {
                game_id: "tactical-annihilation".into(),
                steam_app_id: 3345550,
                assembly_sha256: vec![Hash256::digest(b"game")],
                display_version: None,
            },
            runtime: None,
            dependencies: vec![],
            conflicts: vec![],
            artifact: Artifact {
                urls: vec!["https://example.com/a.zip".into()],
                size: 0,
                sha256: Hash256::digest(b"placeholder"),
            },
            files: vec![annw_mod_core::PayloadFile {
                archive_path: "a.dll".into(),
                install_path: "BepInEx/plugins/example/a.dll".into(),
                size: 7,
                sha256: Hash256::digest(b"payload"),
            }],
            plugin_guids: vec!["example.plugin".into()],
            exclusive_directories: vec!["BepInEx/plugins/example".into()],
        }
    }

    #[test]
    fn cli_accepts_required_command_shapes() {
        assert!(Cli::try_parse_from(["annw-mod-tool", "manifest", "validate", "mod.json"]).is_ok());
        assert!(Cli::try_parse_from([
            "annw-mod-tool",
            "archive",
            "verify",
            "a.zip",
            "mod.json",
            "--kind",
            "runtime"
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["annw-mod-tool", "schema", "export"]).is_ok());
        assert!(Cli::try_parse_from([
            "annw-mod-tool",
            "mirror",
            "sync",
            "index.json",
            "public.key",
            "out"
        ])
        .is_ok());
    }

    #[test]
    fn schema_export_is_valid_json() {
        let schema = serde_json::to_value(annw_mod_core::json_schema()).unwrap();
        assert!(schema.get("definitions").is_some());
    }

    #[test]
    fn pack_is_deterministic_and_rejects_outer_documents() {
        let temp = tempfile::tempdir().unwrap();
        let payload = temp.path().join("payload");
        std::fs::create_dir(&payload).unwrap();
        std::fs::write(payload.join("a.dll"), b"payload").unwrap();
        let draft_path = temp.path().join("draft.json");
        write_json(&draft_path, &draft()).unwrap();
        let first = temp.path().join("first.zip");
        let second = temp.path().join("second.zip");
        pack_mod(
            &payload,
            &draft_path,
            &first,
            &temp.path().join("first.json"),
            &ValidationOptions::default(),
        )
        .unwrap();
        pack_mod(
            &payload,
            &draft_path,
            &second,
            &temp.path().join("second.json"),
            &ValidationOptions::default(),
        )
        .unwrap();
        assert_eq!(read(&first).unwrap(), read(&second).unwrap());
        let completed =
            ModManifest::from_json_slice(&read(&temp.path().join("first.json")).unwrap()).unwrap();
        assert!(completed.artifact.size > 0);
        completed.validate().unwrap();

        std::fs::write(payload.join("README.txt"), b"must not enter game").unwrap();
        assert!(pack_mod(
            &payload,
            &draft_path,
            &temp.path().join("bad.zip"),
            &temp.path().join("bad.json"),
            &ValidationOptions::default()
        )
        .is_err());
    }

    #[test]
    fn signed_fixture_builds_a_verified_content_addressed_mirror() {
        use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
        use blake2::{Blake2b512, Digest as _};
        use ed25519_dalek::{Signer as _, SigningKey};

        let temp = tempfile::tempdir().unwrap();
        let payload = temp.path().join("payload");
        std::fs::create_dir(&payload).unwrap();
        std::fs::write(payload.join("a.dll"), b"payload").unwrap();
        let draft_path = temp.path().join("draft.json");
        write_json(&draft_path, &draft()).unwrap();
        let archive = temp.path().join("fixture.zip");
        let completed_path = temp.path().join("completed.json");
        pack_mod(
            &payload,
            &draft_path,
            &archive,
            &completed_path,
            &ValidationOptions::default(),
        )
        .unwrap();

        let mut manifest = ModManifest::from_json_slice(&read(&completed_path).unwrap()).unwrap();
        manifest.artifact.urls = vec![Url::from_file_path(&archive).unwrap().to_string()];
        let sources = temp.path().join("sources");
        let manifest_path = sources.join("example/1.0.0.json");
        write_json(&manifest_path, &manifest).unwrap();
        let registry = temp.path().join("registry");
        let options = ValidationOptions {
            allow_file_urls: true,
            allow_local_http_urls: false,
        };
        let base = Url::from_directory_path(&registry).unwrap();
        build_index(&sources, &registry, base.as_str(), None, None, &options).unwrap();

        let signing = SigningKey::from_bytes(&[0x42; 32]);
        let verifying = signing.verifying_key();
        let mut public_bytes = b"Ed".to_vec();
        public_bytes.extend_from_slice(&[0x23; 8]);
        public_bytes.extend_from_slice(verifying.as_bytes());
        let public_path = temp.path().join("fixture-public.key");
        write_bytes(
            &public_path,
            format!(
                "untrusted comment: test only\n{}\n",
                BASE64.encode(public_bytes)
            )
            .as_bytes(),
        )
        .unwrap();

        let index_path = registry.join("v1/index.json");
        let index_bytes = read(&index_path).unwrap();
        let signature = signing.sign(&Blake2b512::digest(&index_bytes));
        let mut signature_bytes = b"ED".to_vec();
        signature_bytes.extend_from_slice(&[0x23; 8]);
        signature_bytes.extend_from_slice(&signature.to_bytes());
        let mut global_message = signature.to_bytes().to_vec();
        global_message.extend_from_slice(b"test fixture");
        let global = signing.sign(&global_message);
        let signature_text = format!(
            "untrusted comment: fixture\n{}\ntrusted comment: test fixture\n{}\n",
            BASE64.encode(signature_bytes),
            BASE64.encode(global.to_bytes())
        );
        write_bytes(
            &registry.join("v1/index.json.minisig"),
            signature_text.as_bytes(),
        )
        .unwrap();

        let mirror = temp.path().join("mirror");
        mirror_sync(
            index_path.to_str().unwrap(),
            None,
            &public_path,
            &mirror,
            None,
            &options,
        )
        .unwrap();
        let mirrored_artifact =
            annw_mod_core::artifact_cache_path(mirror.join("v1"), &manifest.artifact.sha256);
        assert_eq!(read(&mirrored_artifact).unwrap(), read(&archive).unwrap());
        assert_eq!(
            read(&mirror.join("v1/manifests/example/1.0.0.json")).unwrap(),
            read(&manifest_path).unwrap()
        );
        assert_eq!(read(&mirror.join("v1/index.json")).unwrap(), index_bytes);
    }
}
