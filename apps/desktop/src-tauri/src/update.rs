use crate::error::{CommandError, CommandResult};
use crate::state::AppState;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::time::Duration;
use url::Url;

const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/xingyi-starry/annw-mod-manager/releases/latest";
const MAX_RELEASE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateDto {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Clone, Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

pub fn check(state: &AppState) -> CommandResult<AppUpdateDto> {
    let settings = state.inner.store.settings()?;
    if !settings.check_app_updates {
        return Ok(AppUpdateDto {
            available: false,
            version: None,
            download_url: None,
            notes: None,
        });
    }
    let client = reqwest::blocking::Client::builder()
        .use_rustls_tls()
        .redirect(reqwest::redirect::Policy::limited(5))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(45))
        .user_agent(concat!("annw-mod-manager/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| CommandError::new("update-check-failed", error.to_string()))?;
    let response = client
        .get(LATEST_RELEASE_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .map_err(|error| CommandError::new("update-check-failed", error.to_string()))?;
    if !response.status().is_success() || response.url().scheme() != "https" {
        return Err(CommandError::new(
            "update-check-failed",
            format!("GitHub latest release returned HTTP {}", response.status()),
        ));
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_RELEASE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RELEASE_BYTES {
        return Err(CommandError::new(
            "update-check-failed",
            "GitHub release response is too large",
        ));
    }
    let release: GitHubRelease = serde_json::from_slice(&bytes)
        .map_err(|error| CommandError::new("update-check-failed", error.to_string()))?;
    update_from_release(env!("CARGO_PKG_VERSION"), release)
}

fn update_from_release(current: &str, release: GitHubRelease) -> CommandResult<AppUpdateDto> {
    if release.draft || release.prerelease {
        return Ok(AppUpdateDto {
            available: false,
            version: None,
            download_url: None,
            notes: None,
        });
    }
    let current = parse_version(current)?;
    let version_text = release.tag_name.trim().to_string();
    let latest = parse_version(&version_text)?;
    if latest <= current {
        return Ok(AppUpdateDto {
            available: false,
            version: Some(version_text),
            download_url: None,
            notes: None,
        });
    }
    let asset = release.assets.iter().find(|asset| {
        let name = asset.name.to_ascii_lowercase();
        (name.contains("windows") || name.contains("win") || name.contains("x64"))
            && (name.ends_with(".exe") || name.ends_with(".msi") || name.ends_with(".zip"))
    });
    let download = asset
        .map(|asset| asset.browser_download_url.as_str())
        .unwrap_or(&release.html_url);
    let download = validated_https_url(download)?;
    Ok(AppUpdateDto {
        available: true,
        version: Some(version_text),
        download_url: Some(download),
        notes: release.body,
    })
}

fn parse_version(value: &str) -> CommandResult<Version> {
    value
        .trim()
        .strip_prefix('v')
        .unwrap_or(value.trim())
        .parse()
        .map_err(|error| {
            CommandError::new(
                "update-check-failed",
                format!("invalid release SemVer: {error}"),
            )
        })
}

fn validated_https_url(value: &str) -> CommandResult<String> {
    let url = Url::parse(value)
        .map_err(|error| CommandError::new("update-check-failed", error.to_string()))?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(CommandError::new(
            "update-check-failed",
            "GitHub release contained an unsafe download URL",
        ));
    }
    Ok(url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> GitHubRelease {
        GitHubRelease {
            tag_name: tag.into(),
            html_url: "https://github.com/xingyi-starry/annw-mod-manager/releases/tag/v1.2.0"
                .into(),
            body: Some("Manual download only.".into()),
            draft: false,
            prerelease: false,
            assets: vec![GitHubAsset {
                name: "ANNW-Mod-Manager-Windows-x64.msi".into(),
                browser_download_url: "https://github.com/xingyi-starry/annw-mod-manager/releases/download/v1.2.0/manager.msi".into(),
            }],
        }
    }

    #[test]
    fn parses_github_json_and_compares_semver() {
        let parsed: GitHubRelease = serde_json::from_str(
            r#"{
              "tag_name":"v1.2.0",
              "html_url":"https://github.com/example/release",
              "body":"notes",
              "draft":false,
              "prerelease":false,
              "assets":[{"name":"Windows-x64.exe","browser_download_url":"https://github.com/example/download.exe"}]
            }"#,
        )
        .unwrap();
        let update = update_from_release("1.1.9", parsed).unwrap();
        assert!(update.available);
        assert_eq!(update.version.as_deref(), Some("v1.2.0"));
        assert!(update.download_url.unwrap().ends_with("download.exe"));
        assert!(
            !update_from_release("1.2.0", release("v1.2.0"))
                .unwrap()
                .available
        );
        assert!(
            update_from_release("1.1.0", release("v1.10.0"))
                .unwrap()
                .available
        );
    }

    #[test]
    fn ignores_prereleases_or_drafts_and_rejects_unsafe_links() {
        let mut input = release("v2.0.0");
        input.prerelease = true;
        assert!(!update_from_release("1.0.0", input).unwrap().available);
        let mut input = release("v2.0.0");
        input.assets[0].browser_download_url = "http://example.com/manager.exe".into();
        assert!(update_from_release("1.0.0", input).is_err());
    }
}
