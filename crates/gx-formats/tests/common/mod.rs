#![allow(dead_code)]

use std::path::{Path, PathBuf};

fn env_path(var: &str) -> Option<PathBuf> {
    match std::env::var_os(var) {
        Some(p) => Some(PathBuf::from(p)),
        None if std::env::var_os("GX_REQUIRE_RETAIL").is_some() => {
            panic!("{var} must be set when GX_REQUIRE_RETAIL is set")
        }
        None => {
            eprintln!("{var} not set; skipping retail test");
            None
        }
    }
}

/// Root of an extracted GFZE01 `files/` directory.
pub fn retail_files() -> Option<PathBuf> {
    env_path("GX_RETAIL_FILES")
}

/// Path to a plain (not CISO) GFZE01 ISO.
pub fn retail_iso() -> Option<PathBuf> {
    env_path("GX_RETAIL_ISO")
}

/// All files under `dir` (recursive) whose name ends with `suffix`, sorted.
pub fn walk(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.to_string_lossy().ends_with(suffix) {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}
