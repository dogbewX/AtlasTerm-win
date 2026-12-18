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
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // Hybrid CRT: link the VC++ runtime statically and keep the Universal CRT (part of
        // Windows 10+) dynamic, so AtlasTerm.exe needs no VC++ redistributable.
        for arg in [
            "/NODEFAULTLIB:vcruntime.lib",
            "/NODEFAULTLIB:msvcrt.lib",
            "/DEFAULTLIB:libvcruntime.lib",
            "/DEFAULTLIB:libcmt.lib",
            "/NODEFAULTLIB:libucrt.lib",
            "/DEFAULTLIB:ucrt.lib",
        ] {
            println!("cargo:rustc-link-arg-bins={arg}");
        }
    }
}
