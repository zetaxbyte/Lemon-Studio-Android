// SPDX-License-Identifier: GPL-3.0-or-later
use std::{collections::BTreeSet, env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=catalog.json");
    println!("cargo:rerun-if-changed=../../plugins");
    let catalog: serde_json::Value = serde_json::from_str(&fs::read_to_string("catalog.json").unwrap()).unwrap();
    let plugins = catalog["plugins"].as_array().unwrap();
    let mut crates = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut generated = format!("pub static PLUGINS: [Plugin; {}] = [\n", plugins.len());
    for p in plugins {
        let krate = p["crate"].as_str().unwrap();
        let id = p["id"].as_str().unwrap();
        let name = p["name"].as_str().unwrap();
        let kind = match p["kind"].as_str().unwrap() {
            "instrument" => "Instrument",
            "effect" => "Effect",
            _ => panic!("unknown plugin kind: {krate}"),
        };
        assert!(crates.insert(krate.to_string()), "duplicate plugin crate {krate}");
        assert!(ids.insert(id), "duplicate CLAP id {id}");
        assert!(krate.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        generated.push_str(&format!(
            "Plugin {{ slug: {krate:?}, id: {id:?}, name: {name:?}, kind: Kind::{kind}, entry: || &{}::LINKED_CLAP_ENTRY as *const _ as *const std::ffi::c_void, library: OnceLock::new() }},\n",
            krate.replace('-', "_")
        ));
    }
    // Missing a plugin must fail the build instead of silently shipping an incomplete picker.
    let sources: BTreeSet<String> = fs::read_dir("../../plugins")
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let src = fs::read_to_string(e.path().join("src/lib.rs")).ok()?;
            src.contains("os_plugkit::linked_clap_entry!").then(|| e.file_name().to_str().unwrap().to_owned())
        })
        .collect();
    assert_eq!(crates, sources, "Android vendor catalog must cover every stock plugin factory");
    assert_eq!(plugins.iter().filter(|p| p["kind"] == "instrument").count(), 7);
    assert_eq!(plugins.iter().filter(|p| p["kind"] == "effect").count(), 21);
    generated.push_str("];");
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("registry.rs"), generated).unwrap();
}
