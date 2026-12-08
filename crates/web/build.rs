//! Generate the V8 bindings from `webidl/*.webidl` (see `crates/web-bindgen`).

use std::collections::BTreeMap;
use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let idl_dir = root.join("webidl");
    let impl_dir = root.join("src/bindings");
    println!("cargo:rerun-if-changed={}", idl_dir.display());
    println!("cargo:rerun-if-changed={}", impl_dir.display());

    let mut sources = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(&idl_dir)
        .expect("read webidl/")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "webidl"))
        .collect();
    names.sort();
    for path in names {
        println!("cargo:rerun-if-changed={}", path.display());
        let text = std::fs::read_to_string(&path).expect("read a webidl file");
        sources.push((
            path.file_name().unwrap().to_string_lossy().into_owned(),
            text,
        ));
    }

    // An interface whose `src/bindings/<snake name>.rs` exists is implemented
    // there; every other interface gets the defaults.
    let mut impl_files = BTreeMap::new();
    for entry in std::fs::read_dir(&impl_dir).expect("read src/bindings/") {
        let path = entry.expect("list src/bindings/").path();
        let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
            continue;
        };
        if path.extension().is_some_and(|x| x == "rs") && stem != "mod" {
            impl_files.insert(stem, path.display().to_string());
        }
    }

    let out = ircord_web_bindgen::generate(&sources, &impl_files)
        .unwrap_or_else(|e| panic!("WebIDL: {e}"));
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    std::fs::write(Path::new(&out_dir).join("bindings.rs"), out.bindings).expect("write bindings");
    std::fs::write(Path::new(&out_dir).join("binding_modules.rs"), out.modules)
        .expect("write binding modules");
}
