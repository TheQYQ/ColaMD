//! Build script: embed the window icon into the Windows executable.

fn main() {
    #[cfg(windows)]
    {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let icon_path = format!("{manifest_dir}/../../assets/icons/icon.ico");
        let icon_path = std::path::Path::new(&icon_path)
            .canonicalize()
            .unwrap_or_else(|e| panic!("icon.ico not found at {icon_path}: {e}"));
        let icon_str = icon_path.to_str().expect("path should be UTF-8");
        println!("cargo:rerun-if-changed={icon_str}");

        let mut res = winresource::WindowsResource::new();
        res.set_icon(icon_str);
        res.compile().unwrap();
    }
}
