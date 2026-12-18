//! Spec 11 criterion 4: `AtlasTerm.exe` carries its icon and application manifest.
//!
//! Reads the PE resource directory of the built binary (no Win32 calls), so it also guards
//! against `build.rs` silently skipping `rc.exe`.

use std::path::{Path, PathBuf};

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_MANIFEST: u32 = 24;
const WIN10_SUPPORTED_OS: &str = "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}";

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn u16_at(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// Minimal PE resource reader: `(type id, data bytes)` for every resource with an integer type.
struct Resources {
    entries: Vec<(u32, Vec<u8>)>,
}

impl Resources {
    fn read(path: &Path) -> Self {
        let b = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        assert_eq!(&b[..2], b"MZ", "not a PE file");
        let pe = u32_at(&b, 0x3C) as usize;
        assert_eq!(&b[pe..pe + 4], b"PE\0\0", "missing PE signature");
        let coff = pe + 4;
        let sections = u16_at(&b, coff + 2) as usize;
        let opt_size = u16_at(&b, coff + 16) as usize;
        let opt = coff + 20;
        let dirs = if u16_at(&b, opt) == 0x20B { opt + 112 } else { opt + 96 };
        let rsrc_rva = u32_at(&b, dirs + 8 * 2);
        assert_ne!(rsrc_rva, 0, "no resource directory");
        let sec_base = opt + opt_size;
        let to_off = |rva: u32| -> usize {
            (0..sections)
                .map(|i| sec_base + 40 * i)
                .find_map(|s| {
                    let va = u32_at(&b, s + 12);
                    let size = u32_at(&b, s + 8).max(u32_at(&b, s + 16));
                    (rva >= va && rva < va + size)
                        .then(|| (rva - va + u32_at(&b, s + 20)) as usize)
                })
                .expect("RVA outside every section")
        };
        let root = to_off(rsrc_rva);
        let dir_entries = |dir: usize| -> Vec<(u32, u32)> {
            let count = u16_at(&b, dir + 12) as usize + u16_at(&b, dir + 14) as usize;
            (0..count)
                .map(|i| (u32_at(&b, dir + 16 + 8 * i), u32_at(&b, dir + 20 + 8 * i)))
                .collect()
        };
        let mut entries = Vec::new();
        for (type_id, type_off) in dir_entries(root) {
            if type_id & 0x8000_0000 != 0 || type_off & 0x8000_0000 == 0 {
                continue;
            }
            for (_, name_off) in dir_entries(root + (type_off & 0x7FFF_FFFF) as usize) {
                for (_, lang_off) in dir_entries(root + (name_off & 0x7FFF_FFFF) as usize) {
                    let data = root + lang_off as usize;
                    let start = to_off(u32_at(&b, data));
                    let size = u32_at(&b, data + 4) as usize;
                    entries.push((type_id, b[start..start + size].to_vec()));
                }
            }
        }
        Self { entries }
    }

    fn of_type(&self, id: u32) -> Vec<&[u8]> {
        self.entries
            .iter()
            .filter(|(t, _)| *t == id)
            .map(|(_, d)| d.as_slice())
            .collect()
    }
}

fn assert_manifest_text(text: &str) {
    assert!(text.contains("<dpiAwareness"), "manifest lacks dpiAwareness");
    assert!(text.contains("PerMonitorV2"), "manifest lacks PerMonitorV2");
    assert!(text.contains("Microsoft.Windows.Common-Controls"));
    assert!(text.contains("version=\"6.0.0.0\""), "Common Controls v6 missing");
    assert!(
        text.to_ascii_lowercase().contains(WIN10_SUPPORTED_OS),
        "Windows 10/11 supportedOS GUID missing"
    );
}

#[test]
fn manifest_source_declares_dpi_os_and_common_controls() {
    let text = std::fs::read_to_string(crate_dir().join("AtlasTerm.manifest")).unwrap();
    assert_manifest_text(&text);
    let rc = std::fs::read_to_string(crate_dir().join("AtlasTerm.rc")).unwrap();
    assert!(rc.contains("ICON \"icons/icon.ico\""));
    assert!(rc.contains("AtlasTerm.manifest"));
    assert!(crate_dir().join("icons").join("icon.ico").is_file());
}

#[cfg(windows)]
#[test]
fn built_exe_embeds_manifest_and_icon_resources() {
    let res = Resources::read(Path::new(env!("CARGO_BIN_EXE_AtlasTerm")));
    let manifests = res.of_type(RT_MANIFEST);
    assert_eq!(manifests.len(), 1, "expected exactly one RT_MANIFEST resource");
    assert_manifest_text(&String::from_utf8_lossy(manifests[0]));
    assert!(!res.of_type(RT_GROUP_ICON).is_empty(), "no RT_GROUP_ICON resource");
    assert!(!res.of_type(RT_ICON).is_empty(), "no RT_ICON image resources");
}

#[test]
fn build_script_embeds_resources_without_a_web_host_step() {
    let build = std::fs::read_to_string(crate_dir().join("build.rs")).unwrap();
    assert!(build.contains("embed_resource::compile(\"AtlasTerm.rc\""));
    let manifest = std::fs::read_to_string(crate_dir().join("Cargo.toml")).unwrap();
    assert!(manifest.contains("embed-resource"));
}

#[test]
fn only_the_icon_source_art_remains() {
    let mut icons: Vec<String> = std::fs::read_dir(crate_dir().join("icons"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    icons.sort();
    assert_eq!(icons, ["icon.ico"]);
    assert!(!crate_dir().join("src").join("pty_protocol.rs").exists());
}
