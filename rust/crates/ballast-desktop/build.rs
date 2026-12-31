//! Windows keeps the icon, the version and the manifest inside the program.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/windows");
    #[cfg(windows)]
    {
        let version = env!("CARGO_PKG_VERSION");
        let numbers = format!("VERSION_NUMBERS={},0", version.replace('.', ","));
        let text = format!("VERSION_TEXT=\"{version}\"");
        embed_resource::compile("packaging/windows/ballast.rc", [numbers, text]).manifest_required().unwrap();
    }
}
