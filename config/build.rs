fn main() {
    println!("cargo:rerun-if-changed=icon.ico");

    #[cfg(windows)]
    {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("icon.ico");
        resource
            .compile()
            .expect("could not embed config/icon.ico into the application");
    }
}
