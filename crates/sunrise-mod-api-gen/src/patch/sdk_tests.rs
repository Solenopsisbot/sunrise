//! Patch crates of an SDK's source, whose layout its marker names.
use super::*;
use crate::functions::{CrateModules, FunctionIndex, ModuleFile, sha256};

const MODULE_FILE: &str = "crates/sunrise-mod-render/src/render.rs";

fn write(root: &Path, path: &str, text: &str) -> Vec<ModuleFile> {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    vec![ModuleFile {
        path: path.into(),
        cfg: Vec::new(),
        sha256: sha256(text.as_bytes()),
        include_cfg: None,
    }]
}

/// A split source with one lower crate, and the index of it.
fn split_source(root: &Path) -> FunctionIndex {
    write(root, crate::source::MARKER, "split\n");
    let library = write(
        root,
        "crates/sunrise-mod-render/src/lib.rs",
        "pub mod render;\n",
    );
    let module = write(root, MODULE_FILE, "pub struct Frame { pub count: u32 }\n");
    FunctionIndex {
        crates: BTreeMap::from([(
            "sunrise_mod_render".into(),
            CrateModules {
                library: "mod_render".into(),
                modules: BTreeMap::from([
                    ("sunrise_mod_render".into(), library),
                    ("sunrise_mod_render::render".into(), module),
                ]),
            },
        )]),
        ..FunctionIndex::default()
    }
}

fn support() -> SupportModule {
    SupportModule {
        id: "support".into(),
        file: MODULE_FILE.into(),
        name: "test_support".into(),
        text: "pub fn helper() {}".into(),
        public: false,
    }
}

#[test]
fn indexed_lower_module_and_bridge_use_the_lower_patch_crate() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let index = split_source(root);
    let extras = Extras {
        modules: vec![support()],
        bridges: vec![Bridge {
            id: "count".into(),
            method: "frame_count".into(),
            kind: "GET_MUT".into(),
            target: "sunrise_mod_render::render::Frame".into(),
            member: Some("count".into()),
        }],
        ..Extras::default()
    };
    for generated in [
        generate(root, "sunrise_patch", &[], &extras, &index),
        generate_for_sdk(root, "sunrise_patch", &[], &extras, &index, false),
    ] {
        let generated = generated.unwrap();
        let [(name, body)] = generated.libs.as_slice() else {
            panic!("expected one patch crate");
        };
        assert_eq!(
            generated.owners.get(name).map(String::as_str),
            Some("sunrise_mod_render")
        );
        let tokens = body.replace(char::is_whitespace, "");
        assert!(tokens.contains("pubuse::mod_render::render::Frame;"));
        assert!(tokens.contains("modtest_support{pubfnhelper()"));
        assert!(tokens.contains("pubusecrate::render::__Fnr_Bridge_frame_count;"));
    }
}

#[test]
fn a_module_without_targets_keeps_the_mirrors_error() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let index = split_source(root);
    write(root, MODULE_FILE, "pub struct Changed;\n");
    let extras = Extras {
        modules: vec![support()],
        ..Extras::default()
    };
    let refused = generate_for_sdk(root, "sunrise_patch", &[], &extras, &index, false).unwrap_err();
    let [refusal] = refused.as_slice() else {
        panic!("expected one refusal, got {refused:?}");
    };
    assert_eq!(refusal.code, "E_MIXIN_SOURCE");
    assert_eq!(refusal.target, root.display().to_string());
    assert!(
        refusal.why.contains("render.rs differs from"),
        "{}",
        refusal.why
    );
}
