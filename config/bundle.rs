//! Pure helpers used by `ferron-package` to build platform bundles.
//!
//! Everything here is free of platform-specific calls so it can be unit
//! tested on any operating system.

use std::{
    fs::File,
    io::{self, BufReader, Cursor},
    path::Path,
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
            .chunks_exact(3)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        png::ColorType::Grayscale => buffer
            .iter()
            .flat_map(|&value| [value, value, value, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buffer
            .chunks_exact(2)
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
