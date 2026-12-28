//! Pure helpers used by `ferron-package` to build platform bundles.
//!
//! Everything here is free of platform-specific calls so it can be unit
//! tested on any operating system.

use std::{
    fs::{self, File},
    io::{self, BufReader, Cursor},
    path::{Path, PathBuf},
};

/// Packaging targets supported by `ferron build`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Windows,
    Linux,
    MacOs,
}

impl Target {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "windows" | "win32" | "win" => Some(Self::Windows),
            "linux" => Some(Self::Linux),
            "macos" | "darwin" | "mac" => Some(Self::MacOs),
            _ => None,
        }
    }

    pub fn host() -> Option<Self> {
        Self::parse(std::env::consts::OS)
    }
}

/// Decoded RGBA image.
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Loads the largest image from a `.ico` or `.png` file.
pub fn load_rgba(path: &Path) -> io::Result<Rgba> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    let file = File::open(path)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
    match extension.as_deref() {
        Some("png") => decode_png(BufReader::new(file)),
        Some("ico") => {
            let directory = ico::IconDir::read(BufReader::new(file))?;
            let entry = directory
                .entries()
                .iter()
                .max_by_key(|entry| entry.width() * entry.height())
                .ok_or_else(|| invalid("the icon contains no images"))?;
            let image = entry.decode()?;
            Ok(Rgba {
                width: image.width(),
                height: image.height(),
                data: image.rgba_data().to_vec(),
            })
        }
        _ => Err(invalid("icons must be .ico or .png files")),
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

fn decode_png(reader: impl io::Read) -> io::Result<Rgba> {
    let mut decoder = png::Decoder::new(reader);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(to_io)?;
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).map_err(to_io)?;
    buffer.truncate(info.buffer_size());
    let data = match info.color_type {
        png::ColorType::Rgba => buffer,
        png::ColorType::Rgb => buffer
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        png::ColorType::Grayscale => buffer
            .iter()
            .flat_map(|&value| [value, value, value, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buffer
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect(),
        png::ColorType::Indexed => return Err(invalid("unsupported PNG color type")),
    };
    Ok(Rgba {
        width: info.width,
        height: info.height,
        data,
    })
}

fn to_io(error: impl std::error::Error + Send + Sync + 'static) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

/// Nearest-neighbour resize, enough for icon generation.
pub fn resize(image: &Rgba, size: u32) -> Rgba {
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let source_x = (x * image.width / size).min(image.width - 1);
            let source_y = (y * image.height / size).min(image.height - 1);
            let offset = ((source_y * image.width + source_x) * 4) as usize;
            data.extend_from_slice(&image.data[offset..offset + 4]);
        }
    }
    Rgba {
        width: size,
        height: size,
        data,
    }
}

pub fn encode_png(image: &Rgba) -> io::Result<Vec<u8>> {
    let mut output = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut output, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(to_io)?;
        writer.write_image_data(&image.data).map_err(to_io)?;
    }
    Ok(output)
}

pub fn encode_ico(image: &Rgba) -> io::Result<Vec<u8>> {
    let mut directory = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16, 32, 48, 64, 128, 256] {
        let resized = resize(image, size);
        let entry = ico::IconImage::from_rgba_data(size, size, resized.data);
        directory.add_entry(ico::IconDirEntry::encode(&entry)?);
    }
    let mut output = Vec::new();
    directory.write(&mut output)?;
    Ok(output)
}

pub fn encode_icns(image: &Rgba) -> io::Result<Vec<u8>> {
    let mut family = icns::IconFamily::new();
    for size in [32, 64, 128, 256, 512] {
        let resized = resize(image, size);
        let icon = icns::Image::from_data(icns::PixelFormat::RGBA, size, size, resized.data)
            .map_err(to_io)?;
        family.add_icon(&icon).map_err(to_io)?;
    }
    let mut cursor = Cursor::new(Vec::new());
    family.write(&mut cursor)?;
    Ok(cursor.into_inner())
}

/// Characters other than letters, digits, `-`, `_` and `.` become `-`.
pub fn sanitize_name(name: &str) -> String {
    name.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '-'
            }
        })
        .collect()
}

const WEB_EXTENSIONS: &[&str] = &[
    "html", "htm", "css", "js", "mjs", "tsx", "json", "wasm", // code and data
    "png", "jpg", "jpeg", "gif", "webp", "avif", "bmp", "ico", "svg", // images
    "woff", "woff2", "ttf", "otf", "eot", // fonts
];

/// Result of scanning a project for packaging; paths are relative and sorted.
#[derive(Debug, Default)]
pub struct ProjectFiles {
    /// Web files that belong in the package.
    pub web: Vec<PathBuf>,
    /// Files and directories left out because their names suggest secrets.
    pub sensitive: Vec<PathBuf>,
}

/// Web files of the project that belong in the package.
///
/// Everything under the root `resources/` directory is included, whatever its
/// extension. Skips hidden entries, symlinks, `node_modules`, npm/TypeScript/editor manifests,
/// names that look like secrets and the root build, config and test report directories.
/// The secret check is by name only; file contents are not inspected.
pub fn web_files(root: &Path) -> io::Result<ProjectFiles> {
    let mut files = ProjectFiles::default();
    collect_web_files(root, Path::new(""), &mut files)?;
    files.web.sort();
    files.sensitive.sort();
    Ok(files)
}

/// `name` must be lowercase.
fn is_sensitive(name: &str) -> bool {
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    matches!(
        extension,
        Some(
            "pem"
                | "key"
                | "p12"
                | "pfx"
                | "jks"
                | "keystore"
                | "env"
                | "seed"
                | "p8"
                | "ppk"
                | "pk8"
                | "asc"
                | "gpg"
                | "kdbx"
                | "bak"
                | "db"
        )
    ) || (name.starts_with("id_") && !is_web_file(name))
        || name.starts_with("secret")
        || name.starts_with("credential")
        || name
            .split(['.', '-', '_', ' '])
            .any(|word| matches!(word, "secret" | "secrets" | "credential" | "credentials"))
        || [
            "service-account",
            "service_account",
            "serviceaccount",
            "firebase-adminsdk",
            "private-key",
            "private_key",
            "id_rsa",
        ]
        .iter()
        .any(|pattern| name.contains(pattern))
}

fn collect_web_files(root: &Path, relative: &Path, files: &mut ProjectFiles) -> io::Result<()> {
    for entry in fs::read_dir(root.join(relative))? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy().to_ascii_lowercase();
        if kind.is_symlink() || name.starts_with('.') || is_hidden(&entry)? {
            continue;
        }
        let path = relative.join(&file_name);
        let at_root = relative.as_os_str().is_empty();
        if is_sensitive(&name) && name != "node_modules" {
            files.sensitive.push(path);
        } else if kind.is_dir() {
            let skipped = name == "node_modules"
                || (at_root
                    && matches!(
                        name.as_str(),
                        "config"
                            | "dist"
                            | "target"
                            | "coverage"
                            | "test-results"
                            | "playwright-report"
                    ));
            if !skipped {
                collect_web_files(root, &path, files)?;
            }
        } else if kind.is_file() && (is_resource(relative) || is_web_file(&name)) {
            files.web.push(path);
        }
    }
    Ok(())
}

fn is_resource(directory: &Path) -> bool {
    directory
        .iter()
        .next()
        .is_some_and(|first| first.eq_ignore_ascii_case("resources"))
}

/// `name` must be lowercase.
pub(crate) fn is_web_file(name: &str) -> bool {
    !matches!(
        name,
        "package.json" | "package-lock.json" | "jsconfig.json" | "tsconfig.json"
    ) && !(name.starts_with("tsconfig.") && name.ends_with(".json"))
        && name
            .rsplit_once('.')
            .is_some_and(|(_, extension)| WEB_EXTENSIONS.contains(&extension))
}

#[cfg(windows)]
fn is_hidden(entry: &fs::DirEntry) -> io::Result<bool> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    Ok(entry.metadata()?.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
}

#[cfg(not(windows))]
fn is_hidden(_entry: &fs::DirEntry) -> io::Result<bool> {
    Ok(false)
}

/// Code signing requested through environment variables. Nothing is read from
/// or written to the project.
#[derive(Clone, PartialEq, Eq)]
pub enum Signing {
    /// Windows: a `.pfx` file (`FERRON_SIGN_CERT`, `FERRON_SIGN_PASSWORD`).
    PfxFile {
        certificate: String,
        password: Option<String>,
    },
    /// Windows: a certificate of the user store (`FERRON_SIGN_THUMBPRINT`).
    Thumbprint(String),
    /// macOS: a keychain identity (`FERRON_SIGN_IDENTITY`).
    Identity(String),
}

impl Signing {
    /// `var` reads an environment variable. `None` means nothing was asked for.
    pub fn from_env(
        target: Target,
        var: impl Fn(&str) -> Option<String>,
    ) -> io::Result<Option<Self>> {
        let var = |name: &str| var(name).filter(|value| !value.is_empty());
        match target {
            Target::Windows => {
                let password = var("FERRON_SIGN_PASSWORD");
                match (var("FERRON_SIGN_CERT"), var("FERRON_SIGN_THUMBPRINT")) {
                    (Some(_), Some(_)) => Err(invalid(
                        "set only one of FERRON_SIGN_CERT and FERRON_SIGN_THUMBPRINT",
                    )),
                    (Some(certificate), None) => Ok(Some(Self::PfxFile {
                        certificate,
                        password,
                    })),
                    _ if password.is_some() => Err(invalid(
                        "FERRON_SIGN_PASSWORD is set without FERRON_SIGN_CERT",
                    )),
                    (None, thumbprint) => Ok(thumbprint.map(Self::Thumbprint)),
                }
            }
            Target::MacOs => Ok(var("FERRON_SIGN_IDENTITY").map(Self::Identity)),
            Target::Linux => Ok(None),
        }
    }

    /// Arguments of `signtool` or `codesign`. They may hold the password:
    /// never print them.
    pub fn arguments(&self, timestamp_url: Option<&str>, file: &Path) -> Vec<std::ffi::OsString> {
        let mut args: Vec<std::ffi::OsString> = Vec::new();
        let mut push = |values: &[&str]| args.extend(values.iter().map(Into::into));
        match self {
            Self::Identity(identity) => push(&[
                "--force",
                "--deep",
                "--options",
                "runtime",
                "--timestamp",
                "--sign",
                identity,
            ]),
            Self::PfxFile {
                certificate,
                password,
            } => {
                push(&["sign", "/fd", "SHA256", "/f", certificate]);
                if let Some(password) = password {
                    push(&["/p", password]);
                }
            }
            Self::Thumbprint(thumbprint) => push(&["sign", "/fd", "SHA256", "/sha1", thumbprint]),
        }
        if !matches!(self, Self::Identity(_))
            && let Some(url) = timestamp_url
        {
            push(&["/tr", url, "/td", "SHA256"]);
        }
        args.push(file.into());
        args
    }
}

/// NSIS macros that install and uninstall exactly `files` (relative to `dist`).
///
/// Directories are removed only when empty, so files added by the user survive.
pub fn nsis_file_macros(files: &[PathBuf]) -> io::Result<String> {
    let mut install = String::new();
    let mut uninstall = String::new();
    let mut directories: Vec<String> = Vec::new();
    let mut current = String::new();
    for file in files {
        let parts = file
            .iter()
            .map(|part| part.to_str())
            .collect::<Option<Vec<_>>>()
            .filter(|parts| {
                !parts
                    .iter()
                    .any(|part| part.contains(['$', '"', '\r', '\n']))
            })
            .ok_or_else(|| {
                invalid(&format!(
                    "the installer cannot include '{}': rename it (no '$', quotes or line breaks)",
                    file.display()
                ))
            })?;
        let path = parts.join("\\");
        let directory = parts[..parts.len() - 1].join("\\");
        if directory != current {
            let separator = if directory.is_empty() { "" } else { "\\" };
            install.push_str(&format!(
                "  SetOutPath \"$INSTDIR{separator}{directory}\"\n"
            ));
            current = directory;
        }
        install.push_str(&format!("  File \"..\\dist\\{path}\"\n"));
        uninstall.push_str(&format!("  Delete \"$INSTDIR\\{path}\"\n"));
        for end in 1..parts.len() {
            directories.push(parts[..end].join("\\"));
        }
    }
    // Reverse order puts every child before its parent.
    directories.sort();
    directories.dedup();
    for directory in directories.iter().rev() {
        uninstall.push_str(&format!("  RMDir \"$INSTDIR\\{directory}\"\n"));
    }
    Ok(format!(
        "!macro InstallWebFiles\n{install}  SetOutPath \"$INSTDIR\"\n!macroend\n\
         !macro UninstallWebFiles\n{uninstall}!macroend\n"
    ))
}

/// `X.X.X.X` form of a semantic version, as required by `VIProductVersion`.
pub fn windows_version(version: &str) -> String {
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let mut parts = core.split('.').map(|part| part.parse::<u16>().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    format!("{}.{}.{}.{}", next(), next(), next(), next())
}

/// Reverse-DNS style identifier, e.g. `com.ferron.my-app`.
pub fn bundle_identifier(name: &str) -> String {
    format!("com.ferron.{}", sanitize_name(name).to_ascii_lowercase())
}

/// Debian architecture name for a Rust `ARCH` constant.
pub fn deb_architecture(arch: &str) -> &'static str {
    match arch {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "i386",
        "arm" => "armhf",
        _ => "all",
    }
}

/// Debian package names must be lowercase letters, digits, `+`, `-` and `.`.
pub fn deb_package_name(name: &str) -> String {
    let cleaned: String = sanitize_name(name)
        .to_ascii_lowercase()
        .chars()
        .map(|character| if character == '_' { '-' } else { character })
        .collect();
    if cleaned.len() < 2 {
        format!("app-{cleaned}")
    } else {
        cleaned
    }
}

pub fn deb_file_name(name: &str, version: &str, arch: &str) -> String {
    format!(
        "{}_{}_{}.deb",
        deb_package_name(name),
        version,
        deb_architecture(arch)
    )
}

pub fn app_bundle_name(name: &str) -> String {
    format!("{name}.app")
}

pub fn info_plist(name: &str, executable: &str, version: &str, icon_file: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>{name}</string>
    <key>CFBundleDisplayName</key>
    <string>{name}</string>
    <key>CFBundleIdentifier</key>
    <string>{identifier}</string>
    <key>CFBundleExecutable</key>
    <string>{executable}</string>
    <key>CFBundleIconFile</key>
    <string>{icon_file}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleVersion</key>
    <string>{version}</string>
    <key>CFBundleShortVersionString</key>
    <string>{version}</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
"#,
        name = xml_escape(name),
        identifier = xml_escape(&bundle_identifier(name)),
        executable = xml_escape(executable),
        icon_file = xml_escape(icon_file),
        version = xml_escape(version),
    )
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn desktop_entry(name: &str, exec: &str, icon: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nIcon={icon}\nTerminal=false\nCategories=Utility;\n"
    )
}

pub fn deb_control(package: &str, version: &str, arch: &str, description: &str) -> String {
    format!(
        "Package: {package}\nVersion: {version}\nSection: utils\nPriority: optional\nArchitecture: {arch}\nMaintainer: {package} <noreply@localhost>\nDepends: libwebkit2gtk-4.1-0, libgtk-3-0\nDescription: {description}\n",
        arch = deb_architecture(arch),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_targets() {
        assert_eq!(Target::parse("linux"), Some(Target::Linux));
        assert_eq!(Target::parse("darwin"), Some(Target::MacOs));
        assert_eq!(Target::parse("macos"), Some(Target::MacOs));
        assert_eq!(Target::parse("windows"), Some(Target::Windows));
        assert_eq!(Target::parse("beos"), None);
    }

    #[test]
    fn info_plist_contains_keys_and_escapes() {
        let plist = info_plist("My <App>", "my-app", "1.2.3", "icon.icns");
        assert!(plist.contains("<key>CFBundleExecutable</key>\n    <string>my-app</string>"));
        assert!(plist.contains("<string>My &lt;App&gt;</string>"));
        assert!(plist.contains("<string>com.ferron.my--app-</string>"));
        assert!(plist.contains("<key>CFBundleIconFile</key>\n    <string>icon.icns</string>"));
        assert!(plist.contains("<string>1.2.3</string>"));
    }

    #[test]
    fn desktop_entry_format() {
        let entry = desktop_entry("My App", "/usr/bin/my-app", "my-app");
        assert!(entry.starts_with("[Desktop Entry]\nType=Application\n"));
        assert!(entry.contains("Name=My App\n"));
        assert!(entry.contains("Exec=/usr/bin/my-app\n"));
        assert!(entry.contains("Icon=my-app\n"));
    }

    #[test]
    fn deb_names() {
        assert_eq!(deb_package_name("My_App"), "my-app");
        assert_eq!(deb_package_name("x"), "app-x");
        assert_eq!(deb_architecture("x86_64"), "amd64");
        assert_eq!(deb_architecture("aarch64"), "arm64");
        assert_eq!(
            deb_file_name("My_App", "0.1.0", "x86_64"),
            "my-app_0.1.0_amd64.deb"
        );
    }

    #[test]
    fn deb_control_fields() {
        let control = deb_control("my-app", "0.1.0", "x86_64", "Demo");
        assert!(control.contains("Package: my-app\n"));
        assert!(control.contains("Architecture: amd64\n"));
        assert!(control.contains("Version: 0.1.0\n"));
        assert!(control.ends_with("Description: Demo\n"));
    }

    #[test]
    fn sanitizes_and_names_bundle() {
        assert_eq!(sanitize_name("a b/c"), "a-b-c");
        assert_eq!(app_bundle_name("Demo"), "Demo.app");
    }

    #[test]
    fn collects_only_web_files() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let write = |path: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        };
        let expected = [
            "app.mjs",
            "assets/data.json",
            "assets/fonts/a.WOFF2",
            "assets/logo.svg",
            "index.html",
            "src/config/settings.js",
            "src/main.tsx",
            "style.css",
            "wasm/core.wasm",
        ];
        for path in expected {
            write(path);
        }
        for path in [
            "config/x.js",
            "node_modules/a/index.js",
            "src/node_modules/a.js",
            "dist/index.html",
            "target/a.json",
            ".git/a.js",
            ".env.json",
            "package.json",
            "package-lock.json",
            "jsconfig.json",
            "tsconfig.json",
            "src/tsconfig.app.json",
            "coverage/index.html",
            "main.rs",
            "config.toml",
            "notes.md",
        ] {
            write(path);
        }
        let expected: Vec<PathBuf> = expected.iter().map(PathBuf::from).collect();
        assert_eq!(web_files(root).unwrap().web, expected);
    }

    #[test]
    fn leaves_secrets_out_and_reports_them() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir(root.join("secrets")).unwrap();
        let sensitive = [
            "Credentials.json",
            "client_secret_123.json",
            "firebase-adminsdk-x.json",
            "google-service-account.json",
            "secret.js",
            "server.key",
            "server.pem",
        ];
        for name in sensitive.iter().chain(&["secrets/a.json", "keyboard.js"]) {
            fs::write(root.join(name), "x").unwrap();
        }
        let files = web_files(root).unwrap();
        assert_eq!(files.web, [PathBuf::from("keyboard.js")]);
        let mut expected: Vec<PathBuf> = sensitive.iter().map(PathBuf::from).collect();
        expected.push("secrets".into());
        expected.sort();
        assert_eq!(files.sensitive, expected);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn skips_symlinks() {
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.json"), "x").unwrap();
        let directory = tempfile::tempdir().unwrap();
        let link = directory.path().join("linked");
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        // A junction needs no special privilege, unlike a Windows symlink.
        #[cfg(windows)]
        assert!(
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(outside.path())
                .output()
                .unwrap()
                .status
                .success()
        );
        assert!(web_files(directory.path()).unwrap().web.is_empty());
    }

    #[test]
    fn resources_keep_every_file_but_not_secrets() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir_all(root.join("resources/media")).unwrap();
        fs::create_dir_all(root.join("src/resources")).unwrap();
        for path in [
            "resources/media/intro.mp4",
            "resources/data.bin",
            "resources/package.json",
            "resources/.env",
            "resources/server.key",
            "src/resources/data.bin",
        ] {
            fs::write(root.join(path), "x").unwrap();
        }
        let files = web_files(root).unwrap();
        let expected: Vec<PathBuf> = [
            "resources/data.bin",
            "resources/media/intro.mp4",
            "resources/package.json",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(files.web, expected);
        assert_eq!(files.sensitive, [Path::new("resources").join("server.key")]);

        for name in [
            "prod.env",
            "update.seed",
            "a.p8",
            "a.ppk",
            "a.pk8",
            "a.asc",
            "a.gpg",
            "a.kdbx",
            "a.bak",
            "a.db",
            "id_ed25519",
            "id_ecdsa.pub",
        ] {
            assert!(is_sensitive(name), "{name}");
        }
        assert!(!is_sensitive("id_card.png"));
    }

    fn signing(target: Target, vars: &[(&str, &str)]) -> io::Result<Option<Signing>> {
        Signing::from_env(target, |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn signing_comes_only_from_the_environment() {
        assert!(signing(Target::Windows, &[]).unwrap().is_none());
        assert!(
            signing(Target::Windows, &[("FERRON_SIGN_CERT", "")])
                .unwrap()
                .is_none()
        );
        assert!(signing(Target::Windows, &[("FERRON_SIGN_PASSWORD", "p")]).is_err());
        assert!(
            signing(
                Target::Windows,
                &[("FERRON_SIGN_CERT", "a"), ("FERRON_SIGN_THUMBPRINT", "b")]
            )
            .is_err()
        );
        let pfx = signing(
            Target::Windows,
            &[("FERRON_SIGN_CERT", "c.pfx"), ("FERRON_SIGN_PASSWORD", "p")],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            pfx.arguments(Some("http://ts"), Path::new("a.exe")),
            [
                "sign",
                "/fd",
                "SHA256",
                "/f",
                "c.pfx",
                "/p",
                "p",
                "/tr",
                "http://ts",
                "/td",
                "SHA256",
                "a.exe"
            ]
        );
        let store = signing(Target::Windows, &[("FERRON_SIGN_THUMBPRINT", "AB")])
            .unwrap()
            .unwrap();
        assert_eq!(
            store.arguments(None, Path::new("a.exe")),
            ["sign", "/fd", "SHA256", "/sha1", "AB", "a.exe"]
        );
        let mac = signing(Target::MacOs, &[("FERRON_SIGN_IDENTITY", "Me")])
            .unwrap()
            .unwrap();
        assert_eq!(
            mac.arguments(Some("ignored"), Path::new("A.app")).last(),
            Some(&"A.app".into())
        );
    }

    #[test]
    fn nsis_macros_remove_only_installed_files() {
        let files: Vec<PathBuf> = ["a/b/c.js", "index.html"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let script = nsis_file_macros(&files).unwrap();
        assert!(
            script.contains("SetOutPath \"$INSTDIR\\a\\b\"\n  File \"..\\dist\\a\\b\\c.js\"\n")
        );
        assert!(script.contains("SetOutPath \"$INSTDIR\"\n  File \"..\\dist\\index.html\""));
        assert!(script.contains("Delete \"$INSTDIR\\a\\b\\c.js\""));
        assert!(script.find("RMDir \"$INSTDIR\\a\\b\"") < script.find("RMDir \"$INSTDIR\\a\"\n"));
        assert!(!script.contains("RMDir /r"));
        assert!(nsis_file_macros(&[PathBuf::from("$x.js")]).is_err());
    }

    #[test]
    fn windows_versions() {
        assert_eq!(windows_version("1.2.3"), "1.2.3.0");
        assert_eq!(windows_version("2.0.1-beta.4+7"), "2.0.1.0");
        assert_eq!(windows_version("nope"), "0.0.0.0");
    }

    #[test]
    fn png_roundtrip_and_conversions() {
        let image = Rgba {
            width: 2,
            height: 2,
            data: [255, 0, 0, 255].repeat(4),
        };
        let png = encode_png(&image).unwrap();
        let decoded = decode_png(Cursor::new(png)).unwrap();
        assert_eq!((decoded.width, decoded.height), (2, 2));
        assert_eq!(decoded.data, image.data);
        assert!(encode_ico(&image).unwrap().len() > 6);
        let icns = encode_icns(&image).unwrap();
        assert_eq!(&icns[..4], b"icns");
    }

    #[test]
    fn loads_png_and_rejects_unknown_extension() {
        let directory = tempfile::tempdir().unwrap();
        let image = Rgba {
            width: 1,
            height: 1,
            data: vec![1, 2, 3, 4],
        };
        let path = directory.path().join("icon.png");
        std::fs::write(&path, encode_png(&image).unwrap()).unwrap();
        assert_eq!(load_rgba(&path).unwrap().data, vec![1, 2, 3, 4]);
        assert!(load_rgba(&directory.path().join("icon.bmp")).is_err());
    }
}
