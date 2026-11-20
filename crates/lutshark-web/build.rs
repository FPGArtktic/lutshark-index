// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Embeds the git commit of the build so that the UI can link to the
//! Corresponding Source of the exact running version (AGPL section 13).
//!
//! The commit comes from `LUTSHARK_BUILD_COMMIT` if set (container builds
//! without `.git`), otherwise from `git rev-parse HEAD` of this source tree.
//! This runs git on lutshark-index's own sources, never on indexed
//! repositories.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?;
    Some(s.trim().to_owned())
}

fn is_full_hex(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn main() {
    println!("cargo:rerun-if-env-changed=LUTSHARK_BUILD_COMMIT");
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        println!("cargo:rerun-if-changed={dir}/HEAD");
        println!("cargo:rerun-if-changed={dir}/packed-refs");
        if let Some(head_ref) = git(&["symbolic-ref", "-q", "HEAD"]) {
            println!("cargo:rerun-if-changed={dir}/{head_ref}");
        }
    }
    let commit = std::env::var("LUTSHARK_BUILD_COMMIT")
        .ok()
        .filter(|c| !c.is_empty())
        .or_else(|| git(&["rev-parse", "HEAD"]))
        .filter(|c| is_full_hex(c))
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=LUTSHARK_BUILD_COMMIT={commit}");
}
