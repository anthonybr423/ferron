use std::{fs, path::Path};

#[cfg(windows)]
use std::{io, process::Command};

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
    let project_name = project_name(root)?;
    let executable = format!("{project_name}{}", std::env::consts::EXE_SUFFIX);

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
    copy(&root.join("index.html"), &dist.join("index.html"))?;
    let config = root.join("config.toml");
    if config.is_file() {
        copy(&config, &dist.join("config.toml"))?;
    }
    copy(&manifest.join("icon.ico"), &dist.join("icon.ico"))?;

    #[cfg(windows)]
    build_installer(root, manifest, &project_name, &executable, config.is_file())?;

    println!("Application packaged in {}", dist.display());
    println!("Run {}", dist.join(executable).display());
    Ok(())
}

fn project_name(root: &Path) -> std::io::Result<String> {
    #[derive(serde::Deserialize)]
    struct PackageJson {
        name: String,
    }

    let source = fs::read(root.join("package.json"))?;
    let package: PackageJson = serde_json::from_slice(&source)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let name: String = package
        .name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '-'
            }
        })
        .collect();
    if name.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "package.json name cannot be empty",
        ));
    }
    Ok(name)
}

fn copy(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::copy(source, destination).map(|_| ())
}

#[cfg(windows)]
fn build_installer(
    root: &Path,
    manifest: &Path,
    project_name: &str,
    executable: &str,
    has_config: bool,
) -> std::io::Result<()> {
    let compiler = manifest.join("tools/nsis/makensis.exe");
    let setup_name = format!("{project_name}-setup.exe");
    let mut command = Command::new(&compiler);
    command
        .arg("/V4")
        .arg(format!("/DAPP_EXE_NAME={executable}"))
        .arg(format!("/DSETUP_NAME={setup_name}"))
        .arg("config/installer.nsi")
        .current_dir(root);
    if has_config {
        command.arg("/DHAS_CONFIG=1");
    }
    let status = command.status().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("could not start {}: {error}", compiler.display()),
        )
    })?;
    if !status.success() {
        return Err(io::Error::other("NSIS could not create the installer"));
    }
    println!(
        "Installer created at {}",
        root.join("dist").join(setup_name).display()
    );
    Ok(())
}
