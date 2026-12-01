//! The icon, version information and manifest of `macify-apps.exe`.

fn main() {
    println!("cargo:rerun-if-changed=../icons/icon.ico");
    println!("cargo:rerun-if-changed=../shell/macify.manifest");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let mut resource = tauri_winres::WindowsResource::new();
    resource
        .set_icon("../icons/icon.ico")
        .set("ProductName", "Macify")
        .set("FileDescription", "Macify Apps")
        .set_manifest_file("../shell/macify.manifest");
    resource.compile().expect("could not build the resources of macify-apps.exe");
}
