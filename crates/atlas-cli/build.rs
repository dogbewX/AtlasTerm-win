//! Hybrid CRT for `atlas.exe`: link the VC++ runtime statically and keep the Universal CRT
//! (part of Windows 10+) dynamic, so the CLI needs no VC++ redistributable.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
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
