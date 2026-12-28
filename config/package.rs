use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use ferron::bundle::{self, Target};

fn main() {
    if let Err(error) = package() {
        eprintln!("Packaging failed: {error}");
        std::process::exit(1);
    }
}

fn package() -> std::io::Result<()> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.parent().unwrap_or_else(|| Path::new("."));
    let dist = root.join("dist");
    let target = requested_target()?;
    let meta = project_meta(root)?;
    let project_name = meta.name.clone();
    let executable = format!("{project_name}{}", std::env::consts::EXE_SUFFIX);
    let icon = find_icon(root, manifest)?;
    let icon_image = bundle::load_rgba(&icon)?;
    let project = bundle::web_files(root)?;
    let files = project.web;
    if !files.iter().any(|file| file == Path::new("index.html")) {
        return Err(io::Error::other("index.html was not found in the project"));
    }
    check_reserved_names(
        &files,
        &[
            &executable,
            "deb-root",
            &bundle::app_bundle_name(&project_name),
        ],
    )?;

    if dist.exists() {
        fs::remove_dir_all(&dist)?;
    }
    fs::create_dir_all(&dist)?;
    copy(
        &manifest
            .join("target/release")
            .join(format!("ferron{}", std::env::consts::EXE_SUFFIX)),
        &dist.join(&executable),
    )?;
    copy_files(root, &dist, &files)?;
    println!("Web files packaged:");
    for file in &files {
        println!("  {}", file.display());
    }
    if !project.sensitive.is_empty() {
        println!("Left out because the name suggests a secret (rename to include):");
        for file in &project.sensitive {
            println!("  {}", file.display());
        }
    }
    // A project's own root icon is shipped as is, never replaced by a generated one.
    let own_icon = |name: &str| files.iter().any(|file| file == Path::new(name));
    let config = root.join("config.toml");
    if config.is_file() {
        copy(&config, &dist.join("config.toml"))?;
    }
    match target {
        Target::Windows => {
            if own_icon("icon.ico") {
                // Already copied with the web files.
            } else if icon.extension().is_some_and(|value| value == "ico") {
                copy(&icon, &dist.join("icon.ico"))?;
            } else {
                fs::write(dist.join("icon.ico"), bundle::encode_ico(&icon_image)?)?;
            }
            build_installer(root, manifest, &meta, &executable, &files, config.is_file())?;
        }
        Target::Linux => {
            if !own_icon("icon.png") {
                fs::write(dist.join("icon.png"), bundle::encode_png(&icon_image)?)?;
            }
            build_deb(
                root,
                &meta,
                &executable,
                &files,
                config.is_file(),
                &icon_image,
            )?;
        }
        Target::MacOs => {
            if !own_icon("icon.png") {
                fs::write(dist.join("icon.png"), bundle::encode_png(&icon_image)?)?;
            }
            build_app_bundle(
                root,
                &meta,
                &executable,
                &files,
                config.is_file(),
                &icon_image,
            )?;
        }
    }

    println!("Application packaged in {}", dist.display());
    println!("Run {}", dist.join(executable).display());
    Ok(())
}

fn requested_target() -> std::io::Result<Target> {
    let host = Target::host().ok_or_else(|| {
        std::io::Error::other(format!("unsupported platform: {}", std::env::consts::OS))
    })?;
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        if argument == "--target" {
            let value = args
                .next()
                .ok_or_else(|| std::io::Error::other("--target requires a value"))?;
            let target = Target::parse(&value).ok_or_else(|| {
                std::io::Error::other(format!(
                    "unknown target '{value}' (use windows, linux or macos)"
                ))
            })?;
            if target != host {
                return Err(std::io::Error::other(format!(
                    "cannot build the {value} package on {}: build on a {value} machine",
                    std::env::consts::OS
                )));
            }
            return Ok(target);
        }
    }
    Ok(host)
}

fn find_icon(root: &Path, manifest: &Path) -> std::io::Result<PathBuf> {
    [
        root.join("icon.png"),
        root.join("icon.ico"),
        manifest.join("icon.png"),
        manifest.join("icon.ico"),
    ]
    .into_iter()
    .find(|path| path.is_file())
    .ok_or_else(|| std::io::Error::other("no icon found (expected icon.png or icon.ico)"))
}

#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

fn require_tool(tool: &str, hint: &str) -> std::io::Result<()> {
    match Command::new(tool).arg("--version").output() {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(std::io::Error::other(
            format!("required tool '{tool}' was not found in PATH. {hint}"),
        )),
        Err(error) => Err(error),
    }
}

fn build_deb(
    root: &Path,
    meta: &Meta,
    executable: &str,
    files: &[PathBuf],
    has_config: bool,
    icon: &bundle::Rgba,
) -> std::io::Result<()> {
    require_tool("dpkg-deb", "Install it with: sudo apt install dpkg")?;
    let dist = root.join("dist");
    let package = bundle::deb_package_name(&meta.name);
    let staging = dist.join("deb-root");
    let lib_dir = staging.join("usr/lib").join(&package);
    let bin_dir = staging.join("usr/bin");
    let apps_dir = staging.join("usr/share/applications");
    let icons_dir = staging.join("usr/share/icons/hicolor/256x256/apps");
    for directory in [
        &lib_dir,
        &bin_dir,
        &apps_dir,
        &icons_dir,
        &staging.join("DEBIAN"),
    ] {
        fs::create_dir_all(directory)?;
    }
    copy(&dist.join(executable), &lib_dir.join(executable))?;
    make_executable(&lib_dir.join(executable))?;
    copy_files(root, &lib_dir, files)?;
    if has_config {
        copy(&dist.join("config.toml"), &lib_dir.join("config.toml"))?;
    }
    copy(&dist.join("icon.png"), &lib_dir.join("icon.png"))?;
    fs::write(
        icons_dir.join(format!("{package}.png")),
        bundle::encode_png(&bundle::resize(icon, 256))?,
    )?;
    let launcher = bin_dir.join(&package);
    fs::write(
        &launcher,
        format!("#!/bin/sh\nexec /usr/lib/{package}/{executable} \"$@\"\n"),
    )?;
    make_executable(&launcher)?;
    fs::write(
        apps_dir.join(format!("{package}.desktop")),
        bundle::desktop_entry(&meta.name, &package, &package),
    )?;
    fs::write(
        staging.join("DEBIAN/control"),
        bundle::deb_control(
            &package,
            &meta.version,
            std::env::consts::ARCH,
            &meta.description,
        ),
    )?;
    let output = dist.join(bundle::deb_file_name(
        &meta.name,
        &meta.version,
        std::env::consts::ARCH,
    ));
    let status = Command::new("dpkg-deb")
        .args(["--build", "--root-owner-group"])
        .arg(&staging)
        .arg(&output)
        .status()?;
    if !status.success() {
        return Err(std::io::Error::other(
            "dpkg-deb could not create the package",
        ));
    }
    fs::remove_dir_all(&staging)?;
    println!("Debian package created at {}", output.display());
    Ok(())
}

fn build_app_bundle(
    root: &Path,
    meta: &Meta,
    executable: &str,
    files: &[PathBuf],
    has_config: bool,
    icon: &bundle::Rgba,
) -> std::io::Result<()> {
    let dist = root.join("dist");
    let app = dist.join(bundle::app_bundle_name(&meta.name));
    let macos_dir = app.join("Contents/MacOS");
    let resources = app.join("Contents/Resources");
    fs::create_dir_all(&macos_dir)?;
    fs::create_dir_all(&resources)?;
    // The runtime looks for the web files, config.toml and the icon next to the executable.
    copy(&dist.join(executable), &macos_dir.join(executable))?;
    make_executable(&macos_dir.join(executable))?;
    copy_files(root, &macos_dir, files)?;
    if has_config {
        copy(&dist.join("config.toml"), &macos_dir.join("config.toml"))?;
    }
    copy(&dist.join("icon.png"), &macos_dir.join("icon.png"))?;
    fs::write(resources.join("icon.icns"), bundle::encode_icns(icon)?)?;
    fs::write(
        app.join("Contents/Info.plist"),
        bundle::info_plist(&meta.name, executable, &meta.version, "icon.icns"),
    )?;
    println!("App bundle created at {}", app.display());
    Ok(())
}

struct Meta {
    name: String,
    version: String,
    description: String,
}

fn project_meta(root: &Path) -> std::io::Result<Meta> {
    #[derive(serde::Deserialize)]
    struct PackageJson {
        name: String,
        version: Option<String>,
        description: Option<String>,
    }

    let source = fs::read(root.join("package.json"))?;
    let package: PackageJson = serde_json::from_slice(&source)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let name = bundle::sanitize_name(&package.name);
    if name.chars().all(|character| character == '.') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "package.json name cannot be empty or only dots",
        ));
    }
    let version = package.version.unwrap_or_else(|| "0.1.0".to_string());
    let valid = |character: char| character.is_ascii_alphanumeric() || ".-+".contains(character);
    if version.is_empty() || !version.chars().all(valid) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("package.json version '{version}' is not a valid version"),
        ));
    }
    Ok(Meta {
        name,
        version,
        description: package
            .description
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "Ferron desktop application".to_string()),
    })
}

fn copy(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::copy(source, destination).map(|_| ())
}

/// Rejects project files that would collide with what the packager creates in `dist`.
fn check_reserved_names(files: &[PathBuf], reserved: &[&str]) -> io::Result<()> {
    for file in files {
        let first = file.iter().next().and_then(|part| part.to_str());
        if first.is_some_and(|first| reserved.iter().any(|name| first.eq_ignore_ascii_case(name))) {
            return Err(io::Error::other(format!(
                "'{}' uses a name reserved by the package: rename it",
                file.display()
            )));
        }
    }
    Ok(())
}

fn copy_files(from: &Path, to: &Path, files: &[PathBuf]) -> io::Result<()> {
    for file in files {
        let destination = to.join(file);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        copy(&from.join(file), &destination)?;
    }
    Ok(())
}

fn build_installer(
    root: &Path,
    manifest: &Path,
    meta: &Meta,
    executable: &str,
    files: &[PathBuf],
    has_config: bool,
) -> std::io::Result<()> {
    if !cfg!(windows) {
        return Err(io::Error::other(
            "the NSIS installer can only be built on Windows",
        ));
    }
    let compiler = manifest.join("tools/nsis/makensis.exe");
    let setup_name = format!("{}-setup.exe", meta.name);
    let file_list = root.join("dist/installer-files.nsh");
    // The BOM makes NSIS read non-ASCII file names as UTF-8.
    fs::write(
        &file_list,
        format!("\u{feff}{}", bundle::nsis_file_macros(files)?),
    )?;
    let mut command = Command::new(&compiler);
    command
        .arg("/V4")
        .arg(format!("/DAPP_EXE_NAME={executable}"))
        .arg(format!("/DSETUP_NAME={setup_name}"))
        .arg(format!("/DAPP_NAME={}", meta.name))
        .arg(format!("/DAPP_VERSION={}", meta.version))
        .arg(format!(
            "/DAPP_VERSION_QUAD={}",
            bundle::windows_version(&meta.version)
        ))
        .current_dir(root);
    // makensis reads its arguments in order: defines must come before the script.
    if has_config {
        command.arg("/DHAS_CONFIG=1");
    }
    command.arg("config/installer.nsi");
    let status = command.status().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("could not start {}: {error}", compiler.display()),
        )
    })?;
    if !status.success() {
        return Err(io::Error::other("NSIS could not create the installer"));
    }
    fs::remove_file(&file_list)?;
    println!(
        "Installer created at {}",
        root.join("dist").join(setup_name).display()
    );
    Ok(())
}
