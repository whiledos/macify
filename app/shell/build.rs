//! The icon, version information and manifest of `macify.exe`.

fn main() {
    println!("cargo:rerun-if-changed=../icons/icon.ico");
    println!("cargo:rerun-if-changed=macify.manifest");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let mut resource = tauri_winres::WindowsResource::new();
    resource
        .set_icon("../icons/icon.ico")
        .set("ProductName", "Macify")
        .set("FileDescription", "Macify")
        .set_manifest_file("macify.manifest");
    resource.compile().expect("could not build the resources of macify.exe");
}
