//! Architecture tests: cores stay platform-independent and wasm never gets
//! the native JIT. These read the manifests so the rule is enforced in CI
//! without a second build.

use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Every crate that ships inside a core or platform-independent library.
const CORE_CRATES: &[&str] = &[
    "emu-core",
    "gb-core",
    "gba-core",
    "softfloat",
    "arm-core",
    "arm-jit",
    "teak-dsp",
    "pica",
    "ctr-crypto",
    "ctr-fs",
    "ctr-core",
    "ctr-hle",
    "gdb-stub",
    "crab-systems",
];

/// Crates that must only be depended on by frontends (`platforms/`).
const PLATFORM_ONLY: &[&str] = &[
    "wgpu",
    "naga",
    "winit",
    "egui",
    "eframe",
    "rodio",
    "cpal",
    "wasm-bindgen",
    "web-sys",
    "js-sys",
    "gpu-wgpu",
];

fn dependency_keys(text: &str) -> Vec<String> {
    let mut in_deps = false;
    let mut keys = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_deps = line.starts_with("[dependencies")
                || line.starts_with("[dev-dependencies")
                || line.starts_with("[build-dependencies")
                || line.starts_with("[target");
            continue;
        }
        if !in_deps || line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, _)) = line.split_once('=') {
            keys.push(key.trim().to_string());
        } else if line.starts_with('[') {
            // A target-specific dependency table ends the current block.
        }
    }
    keys
}

fn manifest(crate_name: &str) -> (PathBuf, String) {
    let root = workspace_root();
    let candidates = [
        root.join("crates").join(crate_name),
        root.join("platforms").join(crate_name),
    ];
    let dir = candidates
        .iter()
        .find(|p| p.is_dir())
        .unwrap_or_else(|| panic!("crate {crate_name} not found"));
    let text = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
    (dir.clone(), text)
}

#[test]
fn cores_never_depend_on_platform_crates() {
    for &name in CORE_CRATES {
        let (_, text) = manifest(name);
        for key in dependency_keys(&text) {
            assert!(
                !PLATFORM_ONLY.contains(&key.as_str()),
                "core crate {name} depends on platform crate {key}"
            );
        }
        assert!(
            !text.contains("path = \"../../platforms") && !text.contains("path = \"../platforms"),
            "core crate {name} references platforms/"
        );
    }
}

#[test]
fn jit_is_optional_and_never_compiled_for_wasm() {
    let (_, systems) = manifest("crab-systems");
    assert!(
        systems.contains("arm-jit = { workspace = true, optional = true }"),
        "arm-jit must be an optional dependency of crab-systems"
    );
    assert!(
        systems.contains("jit = [\"dep:arm-jit\"]"),
        "the jit feature must gate arm-jit"
    );
    let (_, jit) = manifest("arm-jit");
    assert!(jit.contains("cranelift"), "arm-jit uses Cranelift");
    let (dir, _) = manifest("arm-jit");
    let source = std::fs::read_to_string(dir.join("src/lib.rs")).unwrap();
    assert!(
        source.contains("target_arch = \"wasm32\"") && source.contains("compile_error!"),
        "arm-jit must refuse to compile for wasm32"
    );
}

#[test]
fn wgpu_renderer_lives_in_platforms() {
    let (dir, text) = manifest("gpu-wgpu");
    assert!(dir.ends_with("platforms/gpu-wgpu"));
    assert!(text.contains("wgpu"));
    let (_, emu) = manifest("emu-core");
    assert!(
        !emu.contains("wgpu") && !emu.contains("naga"),
        "emu-core must not know about wgpu/naga"
    );
}
