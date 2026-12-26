use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = match env::var("OUT_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(_) => return,
    };

    // Locate `<target_dir>/<profile>` reliably across both legacy Cargo
    // (`<profile>/build/<crate>-<hash>/out`) and Cargo 1.100+
    // (`<profile>/build/<crate>/<hash>/out`) directory layouts.
    let Some(profile_dir) = find_profile_dir(&out_dir) else {
        println!(
            "cargo:warning=Could not determine profile directory from OUT_DIR={}",
            out_dir.display()
        );
        return;
    };

    let target_arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") | Ok("arm64ec") => "x64",
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };

    let Some(dll_src) = find_webview2_loader_dll(&profile_dir, target_arch) else {
        println!(
            "cargo:warning=Could not locate WebView2Loader.dll for {target_arch} under {}",
            profile_dir.display()
        );
        return;
    };

    println!("cargo:rerun-if-changed={}", dll_src.display());

    // Copy next to the main executable (`target/{debug,release}/WebView2Loader.dll`)
    // and into `deps/` so `cargo run`, direct `.exe` launch, and tests all resolve it.
    let destinations = [
        profile_dir.join("WebView2Loader.dll"),
        profile_dir.join("deps").join("WebView2Loader.dll"),
    ];

    for dst in destinations {
        if let Some(parent) = dst.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if needs_copy(&dll_src, &dst)
            && let Err(err) = fs::copy(&dll_src, &dst)
        {
            println!(
                "cargo:warning=Failed to copy WebView2Loader.dll to {}: {err}",
                dst.display()
            );
        }
    }
}

fn find_profile_dir(out_dir: &Path) -> Option<PathBuf> {
    for ancestor in out_dir.ancestors() {
        if ancestor.file_name() == Some(OsStr::new("build")) {
            return ancestor.parent().map(Path::to_path_buf);
        }
    }
    out_dir.ancestors().nth(3).map(Path::to_path_buf)
}

fn find_webview2_loader_dll(profile_dir: &Path, arch: &str) -> Option<PathBuf> {
    if let Some(found) = find_in_build_dir(profile_dir, arch) {
        return Some(found);
    }
    find_in_cargo_registry(arch)
}

fn find_in_build_dir(profile_dir: &Path, arch: &str) -> Option<PathBuf> {
    let build_dir = profile_dir.join("build");
    let entries = fs::read_dir(&build_dir).ok()?;

    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut consider = |candidate: PathBuf| {
        if candidate.is_file() {
            let modified = fs::metadata(&candidate)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            match &newest {
                Some((prev_time, _)) if *prev_time >= modified => {}
                _ => newest = Some((modified, candidate)),
            }
        }
    };

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str == "webview2-com-sys" {
            // Cargo 1.100+ layout: build/webview2-com-sys/<hash>/out/<arch>/WebView2Loader.dll
            if let Ok(hashes) = fs::read_dir(entry.path()) {
                for hash_dir in hashes.flatten() {
                    consider(
                        hash_dir
                            .path()
                            .join("out")
                            .join(arch)
                            .join("WebView2Loader.dll"),
                    );
                }
            }
        } else if name_str.starts_with("webview2-com-sys-") {
            // Legacy Cargo layout: build/webview2-com-sys-<hash>/out/<arch>/WebView2Loader.dll
            consider(
                entry
                    .path()
                    .join("out")
                    .join(arch)
                    .join("WebView2Loader.dll"),
            );
        }
    }

    newest.map(|(_, path)| path)
}

fn find_in_cargo_registry(arch: &str) -> Option<PathBuf> {
    let cargo_home = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".cargo")))
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".cargo")))?;

    let src_root = cargo_home.join("registry").join("src");
    let registries = fs::read_dir(&src_root).ok()?;

    let mut best: Option<(String, PathBuf)> = None;
    for registry in registries.flatten() {
        let Ok(crates) = fs::read_dir(registry.path()) else {
            continue;
        };
        for crate_dir in crates.flatten() {
            let name = crate_dir.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if !name_str.starts_with("webview2-com-sys-") {
                continue;
            }
            let candidate = crate_dir.path().join(arch).join("WebView2Loader.dll");
            if candidate.is_file() {
                match &best {
                    Some((prev_name, _)) if prev_name.as_str() >= name_str => {}
                    _ => best = Some((name_str.to_string(), candidate)),
                }
            }
        }
    }

    best.map(|(_, path)| path)
}

fn needs_copy(src: &Path, dst: &Path) -> bool {
    let Ok(src_meta) = fs::metadata(src) else {
        return false;
    };
    let Ok(dst_meta) = fs::metadata(dst) else {
        return true;
    };
    if src_meta.len() != dst_meta.len() {
        return true;
    }
    fs::read(src).ok() != fs::read(dst).ok()
}
