//! Embeds the Win32 resources (`AtlasTerm.rc`: icon + application manifest) into
//! `AtlasTerm.exe` with `rc.exe`, located through the Windows SDK by `embed-resource`.

fn main() {
    println!("cargo:rerun-if-changed=AtlasTerm.rc");
    println!("cargo:rerun-if-changed=AtlasTerm.manifest");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Links the compiled .res into the bin targets only (`rustc-link-arg-bins`).
        embed_resource::compile("AtlasTerm.rc", embed_resource::NONE);
    }
}
