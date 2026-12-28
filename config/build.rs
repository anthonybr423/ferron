fn main() {
    println!("cargo:rerun-if-changed=icon.ico");

    // `app::version()`: empty without a package.json, which the updater refuses.
    println!("cargo:rerun-if-changed=../package.json");
    let version = std::fs::read("../package.json")
        .ok()
        .and_then(|source| serde_json::from_slice::<serde_json::Value>(&source).ok())
        .map(|package| package["version"].as_str().unwrap_or("0.1.0").to_string())
        .filter(|version| !version.chars().any(char::is_control))
        .unwrap_or_default();
    println!("cargo:rustc-env=FERRON_APP_VERSION={version}");

    #[cfg(windows)]
    {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("icon.ico");
        resource
            .compile()
            .expect("could not embed config/icon.ico into the application");
    }
}
