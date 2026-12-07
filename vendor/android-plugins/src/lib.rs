// SPDX-License-Identifier: GPL-3.0-or-later
//! All stock plugins, linked into the APK. The catalog generates actual factory references, so Cargo and the linker
//! cannot silently omit a plugin. JSON files identify these linked factories; they are not dynamic CLAP modules.
#![cfg(target_os = "android")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use os_host::{Descriptor, Format, Kind};

pub const CATALOG: &str = include_str!("../catalog.json");

pub struct Plugin {
    pub slug: &'static str,
    pub id: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    entry: fn() -> *const std::ffi::c_void,
    library: OnceLock<Result<Arc<os_clap::Library>, String>>,
}

include!(concat!(env!("OUT_DIR"), "/registry.rs"));

/// Writable metadata in the app's private vendor folder. DSP and editors execute from the APK's native library.
pub fn directory() -> PathBuf {
    os_paths::user_file("vendor/plugins").expect("initialize Android app paths before loading the vendor pack")
}

impl Plugin {
    pub fn path(&self) -> PathBuf {
        directory().join(format!("{}.json", self.slug))
    }

    pub fn library(&self) -> Result<Arc<os_clap::Library>, String> {
        self.library
            .get_or_init(|| {
                // SAFETY: the generated registry references only static linked CLAP entry tables.
                let lib = unsafe { os_clap::Library::from_entry((self.entry)(), &self.path()) }?;
                if lib.plugins.len() != 1
                    || !lib.plugins.iter().any(|d| d.id == self.id && d.name == self.name && d.kind == self.kind)
                {
                    return Err(format!("{}: bundled factory does not match the vendor catalog", self.name));
                }
                Ok(lib)
            })
            .clone()
    }
}

/// Called before opening any project. Metadata is refreshed on update without touching projects or user presets.
pub fn install() -> Result<(), String> {
    let dir = directory();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    write_changed(&dir.join("catalog.json"), CATALOG.as_bytes())?;
    let catalog: serde_json::Value = serde_json::from_str(CATALOG).map_err(|e| e.to_string())?;
    for (plugin, metadata) in PLUGINS.iter().zip(catalog["plugins"].as_array().unwrap()) {
        let mut metadata = metadata.clone();
        metadata["loading"] = catalog["loading"].clone();
        metadata["native_library"] = catalog["native_library"].clone();
        let bytes = serde_json::to_vec_pretty(&metadata).map_err(|e| e.to_string())?;
        write_changed(&plugin.path(), &bytes)?;
    }
    Ok(())
}

fn write_changed(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if std::fs::read(path).ok().as_deref() == Some(bytes) {
        return Ok(());
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Android processes start in app_process, so current_exe() does not identify a plugin's library.
pub fn is_builtin(d: &Descriptor) -> bool {
    d.format == Format::Clap && PLUGINS.iter().any(|p| p.id == d.id && p.path() == d.path)
}

/// Read descriptor tables only; instances and editors are created when the user selects a plugin.
pub fn libraries(kind: Kind) -> Vec<Arc<os_clap::Library>> {
    PLUGINS
        .iter()
        .filter(|p| p.kind == kind)
        .filter_map(|p| match p.library() {
            Ok(lib) => Some(lib),
            Err(e) => {
                eprintln!("Android vendor plugin: {e}");
                None
            }
        })
        .collect()
}
