//! Electron-style `autoUpdater`, started only by the Rust side of the app.
//!
//! The server publishes a small JSON manifest (`ferron build` writes it) next to
//! the package. Both URLs must be HTTPS and the package is only kept or run when
//! its ed25519 signature matches the public key compiled into the app. The
//! signature covers the app name, platform, version and package hash, so a
//! server cannot relabel an old package as a newer one.
//!
//! All calls block: run them on their own thread. There is deliberately no IPC
//! method for any of this.
//!
//! ```no_run
//! use ferron::updater::Updater;
//!
//! # fn main() -> Result<(), ferron::updater::UpdateError> {
//! let updater = Updater::new(
//!     "https://example.com/update-windows-x86_64.json",
//!     "0000000000000000000000000000000000000000000000000000000000000000",
//!     "my-app",
//!     "1.0.0",
//! )?;
//! if let Some(update) = updater.check()? {
//!     update.download()?.install()?;
//! }
//! # Ok(())
//! # }
//! ```

use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MANIFEST_LIMIT: u64 = 64 * 1024;
/// Largest package an app accepts.
pub const PACKAGE_LIMIT: u64 = 512 * 1024 * 1024;
const OLD_DOWNLOAD: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    // The URL is not repeated: it may carry a password or token.
    #[error("update URLs must be https:// without credentials")]
    InsecureUrl,
    #[error("pre-release {0} refused")]
    Prerelease(String),
    #[error("the app is not running, so it cannot quit to install")]
    NotRunning,
    #[error("invalid update public or private key (expected 64 hex characters)")]
    InvalidKey,
    #[error("invalid version: {0}")]
    InvalidVersion(String),
    #[error("invalid update manifest: {0}")]
    InvalidManifest(String),
    #[error("version {offered} is not newer than the installed {current}")]
    NotNewer { offered: String, current: String },
    #[error("the update signature does not match: the package was discarded")]
    BadSignature,
    #[error("download failed: {0}")]
    Download(String),
    #[error("could not save or start the update: {0}")]
    Io(#[from] std::io::Error),
    #[error("installing is only automatic on Windows; the verified package is at {0}")]
    ManualInstall(PathBuf),
}

/// What the update server publishes.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Manifest {
    pub version: String,
    pub url: String,
    /// ed25519 signature, in hex.
    pub signature: String,
}

/// `os-arch` of the running program, e.g. `windows-x86_64`.
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// The public key (hex) that matches a 32 byte private seed (hex).
pub fn public_key(seed: &str) -> Result<String, UpdateError> {
    let key = SigningKey::from_bytes(&decode_hex(seed).ok_or(UpdateError::InvalidKey)?);
    Ok(encode_hex(key.verifying_key().as_bytes()))
}

/// Builds the manifest for a package. Used by `ferron build`.
pub fn sign_package(
    seed: &str,
    app: &str,
    version: &str,
    url: &str,
    package: &[u8],
) -> Result<Manifest, UpdateError> {
    require_https(url)?;
    parse_version(version)?;
    let key = SigningKey::from_bytes(&decode_hex(seed).ok_or(UpdateError::InvalidKey)?);
    let signature = key.sign(&signed_message(app, &platform(), version, package));
    Ok(Manifest {
        version: version.into(),
        url: url.into(),
        signature: encode_hex(&signature.to_bytes()),
    })
}

fn signed_message(app: &str, platform: &str, version: &str, package: &[u8]) -> Vec<u8> {
    let hash = encode_hex(&Sha256::digest(package));
    format!("ferron-update-v1\n{app}\n{platform}\n{version}\n{hash}").into_bytes()
}

pub struct Updater {
    feed: String,
    key: VerifyingKey,
    app: String,
    current: Version,
    prerelease: bool,
}

impl Updater {
    /// `public_key` is 64 hex characters; `app` is the `name` of `package.json`
    /// and `current_version` the version this build was made from.
    pub fn new(
        feed_url: &str,
        public_key: &str,
        app: &str,
        current_version: &str,
    ) -> Result<Self, UpdateError> {
        require_https(feed_url)?;
        let key = decode_hex(public_key)
            .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
            .filter(|key| !key.is_weak())
            .ok_or(UpdateError::InvalidKey)?;
        Ok(Self {
            feed: feed_url.into(),
            key,
            app: crate::bundle::sanitize_name(app),
            current: parse_version(current_version)?,
            prerelease: false,
        })
    }

    /// Accepts versions such as `2.0.0-beta.1`, which are refused by default.
    pub fn allow_prerelease(mut self, value: bool) -> Self {
        self.prerelease = value;
        self
    }

    /// Reads the feed. `None` when there is nothing newer.
    pub fn check(&self) -> Result<Option<Update<'_>>, UpdateError> {
        let body = fetch(&self.feed, MANIFEST_LIMIT)?;
        match self.evaluate(&body) {
            Ok(manifest) => Ok(Some(Update {
                updater: self,
                manifest,
            })),
            Err(UpdateError::NotNewer { .. } | UpdateError::Prerelease(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn evaluate(&self, body: &[u8]) -> Result<Manifest, UpdateError> {
        let manifest: Manifest = serde_json::from_slice(body)
            .map_err(|error| UpdateError::InvalidManifest(error.to_string()))?;
        let offered = parse_version(&manifest.version)?;
        if !offered.cmp_precedence(&self.current).is_gt() {
            return Err(UpdateError::NotNewer {
                offered: manifest.version,
                current: self.current.to_string(),
            });
        }
        if !offered.pre.is_empty() && !self.prerelease {
            return Err(UpdateError::Prerelease(manifest.version));
        }
        require_https(&manifest.url)?;
        Ok(manifest)
    }

    fn verify(&self, manifest: &Manifest, package: &[u8]) -> Result<(), UpdateError> {
        let signature = decode_hex(&manifest.signature)
            .map(|bytes| Signature::from_bytes(&bytes))
            .ok_or(UpdateError::BadSignature)?;
        let message = signed_message(&self.app, &platform(), &manifest.version, package);
        self.key
            .verify_strict(&message, &signature)
            .map_err(|_| UpdateError::BadSignature)
    }

    /// Verifies and only then writes the package into a new private folder.
    fn store(
        &self,
        manifest: &Manifest,
        package: &[u8],
        parent: &Path,
    ) -> Result<PathBuf, UpdateError> {
        self.verify(manifest, package)?;
        remove_old_downloads(parent, OLD_DOWNLOAD);
        let folder = private_folder(parent)?;
        // The name never comes from the server; the version was parsed as semver.
        let extension = match std::env::consts::OS {
            "windows" => "exe",
            "linux" => "deb",
            _ => "pkg",
        };
        let path = folder.join(format!("update-{}.{extension}", manifest.version));
        File::create_new(&path)?.write_all(package)?;
        Ok(path)
    }
}

/// A newer version offered by the feed; not yet downloaded or verified.
pub struct Update<'a> {
    updater: &'a Updater,
    manifest: Manifest,
}

impl<'a> Update<'a> {
    pub fn version(&self) -> &str {
        &self.manifest.version
    }

    /// Downloads and verifies the package.
    pub fn download(self) -> Result<Downloaded<'a>, UpdateError> {
        let package = fetch(&self.manifest.url, PACKAGE_LIMIT)?;
        let path = self
            .updater
            .store(&self.manifest, &package, &std::env::temp_dir())?;
        Ok(Downloaded { update: self, path })
    }
}

/// A package whose signature was verified.
pub struct Downloaded<'a> {
    update: Update<'a>,
    path: PathBuf,
}

impl Downloaded<'_> {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Verifies the file again and asks the app to quit; the installer starts only
    /// once the quit goes through. A `before-quit` callback that cancels it also
    /// cancels the installation. Windows only.
    pub fn install(self) -> Result<(), UpdateError> {
        if !cfg!(windows) {
            return Err(UpdateError::ManualInstall(self.path));
        }
        // Held open until the installer starts, so it cannot be swapped.
        let mut file = open_locked(&self.path)?;
        let mut package = Vec::new();
        file.read_to_end(&mut package)?;
        self.update
            .updater
            .verify(&self.update.manifest, &package)?;
        let path = self.path;
        crate::lifecycle::run_on_exit(move || {
            // `file` stays open until here.
            let _locked = &file;
            if let Err(error) = std::process::Command::new(&path)
                .env_remove("FERRON_UPDATE_KEY")
                .env_remove("FERRON_SIGN_PASSWORD")
                .spawn()
            {
                eprintln!("Could not start the installer: {error}");
            }
        });
        if !crate::app::quit() {
            return Err(UpdateError::NotRunning);
        }
        Ok(())
    }
}

#[cfg(windows)]
fn open_locked(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

#[cfg(not(windows))]
fn open_locked(path: &Path) -> std::io::Result<File> {
    File::open(path)
}

/// Folders of earlier updates; recent ones may still be in use.
fn remove_old_downloads(parent: &Path, age: Duration) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry
            .file_name()
            .to_string_lossy()
            .starts_with("ferron-update-");
        // Neither call follows links.
        let old = entry.file_type().is_ok_and(|kind| kind.is_dir())
            && entry
                .metadata()
                .and_then(|data| data.modified())
                .is_ok_and(|time| time.elapsed().is_ok_and(|elapsed| elapsed >= age));
        if ours && old {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn private_folder(parent: &Path) -> std::io::Result<PathBuf> {
    use std::hash::{BuildHasher, RandomState};
    let folder = parent.join(format!(
        "ferron-update-{:016x}",
        RandomState::new().hash_one(std::process::id())
    ));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&folder)?;
    Ok(folder)
}

fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, UpdateError> {
    require_https(url)?;
    let download = |error: ureq::Error| UpdateError::Download(hide_urls(&error.to_string()));
    // rustls deprecates `ring` for lacking post-quantum key exchange. It is kept for
    // build time; the downloaded files are still checked against the update signature.
    #[allow(deprecated)]
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        // Also applies to every redirect.
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(30 * 60)))
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(download)?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(download)
}

fn hide_urls(message: &str) -> String {
    message
        .split(' ')
        .map(|word| if word.contains("://") { "<url>" } else { word })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Checks what `ferron build` needs to publish, before it builds anything.
pub fn validate_publisher(seed: &str, base_url: &str, version: &str) -> Result<(), UpdateError> {
    public_key(seed)?;
    require_https(base_url)?;
    parse_version(version).map(drop)
}

fn require_https(url: &str) -> Result<(), UpdateError> {
    let authority = url
        .get(..8)
        .filter(|scheme| scheme.eq_ignore_ascii_case("https://"))
        .map(|_| url[8..].split(['/', '?', '#']).next().unwrap_or_default());
    let valid = authority.is_some_and(|host| {
        !host.is_empty() && !host.starts_with(':') && !host.contains(['@', '\\'])
    }) && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    valid.then_some(()).ok_or(UpdateError::InsecureUrl)
}

fn parse_version(version: &str) -> Result<Version, UpdateError> {
    Version::parse(version).map_err(|_| UpdateError::InvalidVersion(version.into()))
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn decode_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let text = text.trim();
    if text.len() != N * 2 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; N];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: &str = "0707070707070707070707070707070707070707070707070707070707070707";
    const FEED: &str = "https://example.com/update.json";
    const URL: &str = "https://example.com/app-setup.exe";

    fn updater(current: &str) -> Updater {
        Updater::new(FEED, &public_key(SEED).unwrap(), "app", current).unwrap()
    }

    fn manifest(version: &str, package: &[u8]) -> Manifest {
        sign_package(SEED, "app", version, URL, package).unwrap()
    }

    fn body(manifest: &Manifest) -> Vec<u8> {
        serde_json::to_vec(manifest).unwrap()
    }

    #[test]
    fn accepts_a_newer_signed_package() {
        let updater = updater("1.0.0");
        let manifest = updater.evaluate(&body(&manifest("1.1.0", b"new"))).unwrap();
        let parent = tempfile::tempdir().unwrap();
        let path = updater.store(&manifest, b"new", parent.path()).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"new");
    }

    #[test]
    fn invalid_signatures_are_rejected_and_nothing_is_written() {
        let updater = updater("1.0.0");
        let good = manifest("1.1.0", b"new");
        let other_seed = "09".repeat(32);
        let other_key = sign_package(&other_seed, "app", "1.1.0", URL, b"new").unwrap();
        let other_app = sign_package(SEED, "other", "1.1.0", URL, b"new").unwrap();
        let relabelled = Manifest {
            version: "9.0.0".into(),
            ..good.clone()
        };
        let garbage = Manifest {
            signature: "zz".into(),
            ..good.clone()
        };
        let parent = tempfile::tempdir().unwrap();
        for (manifest, package) in [
            (&good, &b"tampered"[..]),
            (&other_key, b"new"),
            (&other_app, b"new"),
            (&relabelled, b"new"),
            (&garbage, b"new"),
        ] {
            assert!(matches!(
                updater.store(manifest, package, parent.path()),
                Err(UpdateError::BadSignature)
            ));
        }
        assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
    }

    #[test]
    fn downgrades_and_reinstalls_are_refused() {
        let updater = updater("2.0.0");
        for version in ["1.9.9", "2.0.0", "2.0.0+build.2", "2.0.0-beta.1"] {
            assert!(matches!(
                updater.evaluate(&body(&manifest(version, b"x"))),
                Err(UpdateError::NotNewer { .. })
            ));
        }
        assert!(updater.evaluate(&body(&manifest("2.0.1", b"x"))).is_ok());
        let bad = Manifest {
            version: "../3".into(),
            url: URL.into(),
            signature: String::new(),
        };
        assert!(matches!(
            updater.evaluate(&body(&bad)),
            Err(UpdateError::InvalidVersion(_))
        ));
    }

    #[test]
    fn insecure_urls_are_refused() {
        let key = public_key(SEED).unwrap();
        for url in [
            "http://example.com/u.json",
            "file:///c:/u.json",
            "ftp://example.com/u.json",
            "https://",
            "https:///path",
            "https://user:pass@example.com/u",
            "https://exa mple.com/u",
            "//example.com/u",
        ] {
            assert!(
                matches!(
                    Updater::new(url, &key, "app", "1.0.0"),
                    Err(UpdateError::InsecureUrl)
                ),
                "{url}"
            );
            assert!(matches!(fetch(url, 1), Err(UpdateError::InsecureUrl)));
        }
        let mut insecure = manifest("2.0.0", b"x");
        insecure.url = "http://example.com/app-setup.exe".into();
        assert!(matches!(
            updater("1.0.0").evaluate(&body(&insecure)),
            Err(UpdateError::InsecureUrl)
        ));
        assert!(sign_package(SEED, "app", "2.0.0", &insecure.url, b"x").is_err());
    }

    #[test]
    fn prereleases_need_opting_in() {
        let body = body(&manifest("2.0.0-beta.1", b"x"));
        assert!(matches!(
            updater("1.0.0").evaluate(&body),
            Err(UpdateError::Prerelease(_))
        ));
        assert!(
            updater("1.0.0")
                .allow_prerelease(true)
                .evaluate(&body)
                .is_ok()
        );
    }

    #[test]
    fn errors_do_not_repeat_urls() {
        let error = require_https("https://user:hunter2@example.com").unwrap_err();
        assert!(!error.to_string().contains("hunter2"));
        assert_eq!(hide_urls("bad http://a/?t=1 uri"), "bad <url> uri");
    }

    #[test]
    fn publisher_settings_are_checked_early() {
        assert!(validate_publisher(SEED, "https://example.com", "1.0.0").is_ok());
        assert!(validate_publisher("x", "https://example.com", "1.0.0").is_err());
        assert!(validate_publisher(SEED, "http://example.com", "1.0.0").is_err());
        assert!(validate_publisher(SEED, "https://example.com", "1.0").is_err());
    }

    #[test]
    fn only_old_update_folders_are_removed() {
        let parent = tempfile::tempdir().unwrap();
        let ours = private_folder(parent.path()).unwrap();
        let other = parent.path().join("keep");
        fs::create_dir(&other).unwrap();
        remove_old_downloads(parent.path(), OLD_DOWNLOAD);
        assert!(ours.exists());
        remove_old_downloads(parent.path(), Duration::ZERO);
        assert!(!ours.exists() && other.exists());
    }

    #[test]
    fn bad_keys_are_refused() {
        for key in ["", "abc", &"g".repeat(64), &"00".repeat(32)] {
            assert!(matches!(
                Updater::new(FEED, key, "app", "1.0.0"),
                Err(UpdateError::InvalidKey)
            ));
        }
    }
}
