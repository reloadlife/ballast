//! Windows keeps the icon, the version and the manifest inside the program.
//! They are the ones of the app this takes over from.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../ballast-desktop/packaging/windows");
    #[cfg(windows)]
    {
        let version = env!("CARGO_PKG_VERSION");
        let numbers = format!("VERSION_NUMBERS={},0", version.replace('.', ","));
        let text = format!("VERSION_TEXT=\"{version}\"");
        let file = "../ballast-desktop/packaging/windows/ballast.rc";
        embed_resource::compile(file, [numbers, text]).manifest_required().unwrap();
    }
}
