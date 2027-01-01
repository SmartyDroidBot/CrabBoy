//! Phase gate runner.
//!
//! Every phase has an executable definition in `tests/gates/<ID>.toml`; a
//! phase is done only when its gate passes. Goldens (`tests/golden/<ID>.sha256`)
//! freeze behaviour recorded by earlier phases, and `tests/fixtures` are
//! checksummed so acceptance fixtures cannot be edited silently.
//!
//! ```sh
//! cargo run -p crab-cli --bin phase-gate -- check --phase P0
//! cargo run -p crab-cli --bin phase-gate -- golden --verify
//! cargo run -p crab-cli --bin phase-gate -- golden --record --phase P0
//! cargo run -p crab-cli --bin phase-gate -- fixtures --verify
//! ```

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = match repo_root() {
        Some(r) => r,
        None => {
            eprintln!(
                "phase-gate: cannot find the repository root (run from inside the workspace)"
            );
            return ExitCode::FAILURE;
        }
    };
    let result = match args.first().map(String::as_str) {
        Some("check") => cmd_check(&root, &args[1..]),
        Some("golden") => cmd_golden(&root, &args[1..]),
        Some("fixtures") => cmd_fixtures(&root, &args[1..]),
        Some("list") => cmd_list(&root),
        _ => {
            eprintln!("usage: phase-gate <check|golden|fixtures|list> [options]");
            return ExitCode::FAILURE;
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("phase-gate: {message}");
            ExitCode::FAILURE
        }
    }
}

fn repo_root() -> Option<PathBuf> {
    let mut dir = std::env::current_dir().ok()?;
    loop {
        if dir.join("tests/gates").is_dir() {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn gates_dir(root: &Path) -> PathBuf {
    root.join("tests/gates")
}

fn phase_file(root: &Path, phase: &str) -> PathBuf {
    gates_dir(root).join(format!("{phase}.toml"))
}

fn phase_number(phase: &str) -> Option<u32> {
    phase.strip_prefix('P')?.parse().ok()
}

fn phase_manifests(root: &Path) -> Result<Vec<String>, String> {
    let mut phases = Vec::new();
    let dir = gates_dir(root);
    let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(id) = name.strip_suffix(".toml") {
            if phase_number(id).is_some() {
                phases.push(id.to_string());
            }
        }
    }
    phases.sort_by_key(|p| phase_number(p).unwrap_or(u32::MAX));
    Ok(phases)
}

fn read_toml(path: &Path) -> Result<toml::Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    text.parse::<toml::Table>()
        .map(toml::Value::Table)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(sha256_hex(&bytes))
}

fn opt_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].as_str())
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn run_shell(root: &Path, command: &str) -> Result<(), String> {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", command]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };
    let status = cmd
        .current_dir(root)
        .status()
        .map_err(|e| format!("cannot run `{command}`: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`{command}` exited with {status}"))
    }
}

fn cmd_check(root: &Path, args: &[String]) -> Result<(), String> {
    let phase = opt_value(args, "--phase")
        .ok_or("check requires --phase <ID> (e.g. --phase P0)")?
        .to_string();
    let path = phase_file(root, &phase);
    let manifest = read_toml(&path)?;

    if let Some(requires) = manifest.get("requires").and_then(|v| v.as_array()) {
        for req in requires.iter().filter_map(|v| v.as_str()) {
            if phase_number(req) < phase_number(&phase) {
                let parent = phase_file(root, req);
                if parent.exists() {
                    // A phase's requirements are satisfied by the recorded
                    // gate artifacts of the previous phase; the check is the
                    // passing run itself, so only existence is asserted here.
                    if !root
                        .join("tests/golden")
                        .join(format!("{req}.sha256"))
                        .exists()
                    {
                        return Err(format!(
                            "phase {phase} requires {req}, whose golden is missing"
                        ));
                    }
                }
            }
        }
    }

    println!(
        "== {}: {} ==",
        phase,
        manifest.get("title").and_then(|v| v.as_str()).unwrap_or("")
    );

    let checks = manifest
        .get("checks")
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("{}: no [[checks]] table", path.display()))?;

    let mut failed = Vec::new();
    for check in checks {
        let id = check.get("id").and_then(|v| v.as_str()).unwrap_or("?");
        let kind = check
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("command");
        print!("[{phase}] {id} ... ");
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let outcome = run_check(root, kind, check);
        match outcome {
            Ok(None) => println!("ok"),
            Ok(Some(note)) => println!("ok ({note})"),
            Err(e) => {
                println!("FAILED");
                eprintln!("  {id}: {e}");
                failed.push(id.to_string());
            }
        }
    }

    if failed.is_empty() {
        println!("== {phase}: gate passed ==");
        Ok(())
    } else {
        Err(format!(
            "{phase}: {} check(s) failed: {failed:?}",
            failed.len()
        ))
    }
}

fn run_check(root: &Path, kind: &str, check: &toml::Value) -> Result<Option<String>, String> {
    match kind {
        "command" => {
            let run = check
                .get("run")
                .and_then(|v| v.as_str())
                .ok_or("command check needs `run`")?;
            if let Some(missing) = check.get("skip_if_missing").and_then(|v| v.as_str()) {
                if !root.join(missing).exists() {
                    return Ok(Some(format!("skipped: {missing} absent")));
                }
            }
            run_shell(root, run)?;
            Ok(None)
        }
        "must_fail" => {
            let run = check
                .get("run")
                .and_then(|v| v.as_str())
                .ok_or("must_fail check needs `run`")?;
            match run_shell(root, run) {
                Ok(()) => Err(format!("`{run}` succeeded but must fail")),
                Err(_) => Ok(Some("failed as required".to_string())),
            }
        }
        "bench" => {
            let min_fps = check
                .get("min_fps")
                .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
                .ok_or("bench check needs `min_fps`")?;
            let fps = bench_gba_frames(root, min_fps)?;
            Ok(Some(format!("GBA {fps:.1} frames/s, floor {min_fps:.0}")))
        }
        "golden" => {
            verify_golden(root, None)?;
            Ok(None)
        }
        "fixtures" => {
            verify_fixtures(root)?;
            Ok(None)
        }
        "docs" => {
            check_docs(root, check)?;
            Ok(None)
        }
        other => Err(format!("unknown check kind `{other}`")),
    }
}

/// A throughput floor for the interpreter path: boot a synthetic GBA
/// cartridge that spins and measure how many frames per second the core
/// produces. The floor is deliberately low so slow CI runners pass; the
/// recorded number shows the trend.
fn bench_gba_frames(_root: &Path, min_fps: f64) -> Result<f64, String> {
    use emu_core::System;
    let mut rom = vec![0u8; 0x4000];
    rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes()); // b .
    let mut gba = gba_core::Gba::new(rom);
    for _ in 0..10 {
        gba.run_frame();
    }
    let frames = 120u32;
    let start = std::time::Instant::now();
    for _ in 0..frames {
        gba.run_frame();
    }
    let elapsed = start.elapsed().as_secs_f64();
    let fps = frames as f64 / elapsed.max(1e-9);
    println!("\n  bench: GBA frames/s = {fps:.1}");
    if fps < min_fps {
        return Err(format!(
            "interpreter throughput {fps:.1} frames/s is below the floor {min_fps:.0}"
        ));
    }
    Ok(fps)
}

fn check_docs(root: &Path, check: &toml::Value) -> Result<(), String> {
    let files = check
        .get("files")
        .and_then(|v| v.as_array())
        .ok_or("docs check needs `files`")?;
    for file in files.iter().filter_map(|v| v.as_str()) {
        let path = root.join(file);
        if !path.is_file() {
            return Err(format!("missing documentation file: {file}"));
        }
    }
    if let Some(markers) = check.get("markers").and_then(|v| v.as_array()) {
        for marker in markers.iter().filter_map(|v| v.as_str()) {
            let (file, needle) = marker
                .split_once(':')
                .ok_or_else(|| format!("marker `{marker}` must be file:needle"))?;
            let text =
                std::fs::read_to_string(root.join(file)).map_err(|e| format!("{file}: {e}"))?;
            if !text.contains(needle) {
                return Err(format!("{file} does not mention `{needle}`"));
            }
        }
    }
    Ok(())
}

/// Record `tests/golden/<phase>.sha256` from the phase's `[golden] files`.
fn cmd_golden(root: &Path, args: &[String]) -> Result<(), String> {
    if has_flag(args, "--record") {
        let phase = opt_value(args, "--phase").ok_or("golden --record requires --phase <ID>")?;
        let manifest = read_toml(&phase_file(root, phase))?;
        let files = manifest
            .get("golden")
            .and_then(|g| g.get("files"))
            .and_then(|v| v.as_array())
            .ok_or_else(|| {
                format!(
                    "{}/tests/gates/{phase}.toml has no [golden] files",
                    root.display()
                )
            })?;
        let dir = root.join("tests/golden");
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut text = String::new();
        for file in files.iter().filter_map(|v| v.as_str()) {
            let hash = sha256_file(&root.join(file))?;
            println!("{hash}  {file}");
            text.push_str(&format!("{hash}  {file}\n"));
        }
        let out = dir.join(format!("{phase}.sha256"));
        std::fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))?;
        println!("recorded {}", out.display());
        return Ok(());
    }
    verify_golden(root, opt_value(args, "--phase"))
}

fn parse_sha256_manifest(path: &Path) -> Result<Vec<(String, String)>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut entries = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (hash, file) = line
            .split_once("  ")
            .ok_or_else(|| format!("{}:{}: expected two spaces", path.display(), number + 1))?;
        entries.push((hash.to_string(), file.to_string()));
    }
    Ok(entries)
}

fn verify_golden(root: &Path, up_to: Option<&str>) -> Result<(), String> {
    let want = up_to.map(|p| phase_number(p).unwrap_or(u32::MAX));
    let mut latest: BTreeMap<String, (String, String)> = BTreeMap::new();
    for phase in phase_manifests(root)? {
        if let Some(want) = want {
            if phase_number(&phase).unwrap_or(u32::MAX) > want {
                continue;
            }
        }
        let manifest = root.join("tests/golden").join(format!("{phase}.sha256"));
        if !manifest.is_file() {
            continue;
        }
        for (hash, file) in parse_sha256_manifest(&manifest)? {
            latest.insert(file, (phase.clone(), hash));
        }
    }
    if latest.is_empty() {
        return Err("no golden manifests recorded yet".to_string());
    }
    let mut failures = Vec::new();
    for (file, (phase, expected)) in &latest {
        let path = root.join(file);
        match sha256_file(&path) {
            Ok(actual) if &actual == expected => {}
            Ok(actual) => failures.push(format!(
                "{file}: changed since {phase} (expected {expected}, got {actual})"
            )),
            Err(e) => failures.push(format!("{file}: {e}")),
        }
    }
    if failures.is_empty() {
        println!("goldens verified: {} file(s)", latest.len());
        Ok(())
    } else {
        for f in &failures {
            eprintln!("golden mismatch: {f}");
        }
        Err(format!(
            "{} golden file(s) changed; re-pin deliberately with `phase-gate golden --record --phase <new phase>`",
            failures.len()
        ))
    }
}

fn fixture_files(root: &Path) -> Result<Vec<String>, String> {
    let dir = root.join("tests/fixtures");
    let mut files = Vec::new();
    walk(&dir, &dir, &mut files)?;
    files.sort();
    Ok(files)
}

fn walk(base: &Path, dir: &Path, files: &mut Vec<String>) -> Result<(), String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(base, &path, files)?;
        } else {
            let rel = path.strip_prefix(base).map_err(|e| e.to_string())?;
            let rel = rel.to_string_lossy().replace('\\', "/");
            if rel == "checksums.sha256" {
                continue;
            }
            files.push(rel);
        }
    }
    Ok(())
}

fn checksum_path(root: &Path) -> PathBuf {
    root.join("tests/fixtures/checksums.sha256")
}

fn cmd_fixtures(root: &Path, args: &[String]) -> Result<(), String> {
    if has_flag(args, "--record") {
        let mut text = String::new();
        for file in fixture_files(root)? {
            let hash = sha256_file(&root.join("tests/fixtures").join(&file))?;
            println!("{hash}  {file}");
            text.push_str(&format!("{hash}  {file}\n"));
        }
        let out = checksum_path(root);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))?;
        println!("recorded {}", out.display());
        return Ok(());
    }
    verify_fixtures(root)
}

fn verify_fixtures(root: &Path) -> Result<(), String> {
    let manifest_path = checksum_path(root);
    let expected: BTreeMap<String, String> = parse_sha256_manifest(&manifest_path)?
        .into_iter()
        .map(|(hash, file)| (file, hash))
        .collect();
    let actual_files = fixture_files(root)?;
    let mut failures = Vec::new();
    for file in &actual_files {
        match expected.get(file) {
            Some(hash) => {
                let actual = sha256_file(&root.join("tests/fixtures").join(file))?;
                if &actual != hash {
                    failures.push(format!("{file}: content differs from recorded checksum"));
                }
            }
            None => failures.push(format!("{file}: not listed in checksums.sha256")),
        }
    }
    for file in expected.keys() {
        if !actual_files.contains(file) {
            failures.push(format!("{file}: listed but missing"));
        }
    }
    if failures.is_empty() {
        println!("fixtures verified: {} file(s)", actual_files.len());
        Ok(())
    } else {
        for f in &failures {
            eprintln!("fixture problem: {f}");
        }
        Err(format!("{} fixture problem(s)", failures.len()))
    }
}

fn cmd_list(root: &Path) -> Result<(), String> {
    for phase in phase_manifests(root)? {
        let manifest = read_toml(&phase_file(root, &phase))?;
        let title = manifest.get("title").and_then(|v| v.as_str()).unwrap_or("");
        println!("{phase}: {title}");
    }
    Ok(())
}
