//! Embeds build facts reported by `GET /api/v3/system/status`:
//! the rustc version (`runtimeVersion`), the build time (`buildTime`,
//! from `SOURCE_DATE_EPOCH` for reproducible builds, else now) and the
//! version (`SONARR_BUILD_VERSION`).
//!
//! Version scheme: `<workspace version>.<build number>`, e.g. `4.0.20.0`
//! for a local build. The build number is `SONARR_BUILD_NUMBER` (digits,
//! default 0); CI can set it to a run counter. `SONARR_VERSION`, when it
//! is a dotted number of 2-4 parts, replaces the whole version (e.g. a
//! release tag `4.0.20.15`).

use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    println!("cargo:rerun-if-env-changed=SONARR_VERSION");
    println!("cargo:rerun-if-env-changed=SONARR_BUILD_NUMBER");

    let version = build_version(
        std::env::var("SONARR_VERSION").ok().as_deref(),
        std::env::var("SONARR_BUILD_NUMBER").ok().as_deref(),
        &std::env::var("CARGO_PKG_VERSION").unwrap_or_default(),
    );
    println!("cargo:rustc-env=SONARR_BUILD_VERSION={version}");

    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let version = Command::new(rustc)
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.split_whitespace().nth(1).map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=SONARR_RUSTC_VERSION={version}");

    let epoch = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        });
    println!("cargo:rustc-env=SONARR_BUILD_EPOCH={epoch}");
}

fn is_dotted(v: &str, parts: std::ops::RangeInclusive<usize>) -> bool {
    parts.contains(&v.split('.').count())
        && v.split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// `SONARR_VERSION` when usable, else `<package version>.<build number>`.
fn build_version(explicit: Option<&str>, build_number: Option<&str>, package: &str) -> String {
    if let Some(v) = explicit.map(str::trim).filter(|v| is_dotted(v, 2..=4)) {
        return v.to_string();
    }
    let build = build_number
        .map(str::trim)
        .filter(|b| is_dotted(b, 1..=1))
        .unwrap_or("0");
    if is_dotted(package, 1..=3) {
        format!("{package}.{build}")
    } else {
        // A pre-release suffix or similar: keep the numeric part.
        let numeric: String = package
            .split(['-', '+'])
            .next()
            .unwrap_or_default()
            .to_string();
        if is_dotted(&numeric, 1..=3) {
            format!("{numeric}.{build}")
        } else {
            format!("4.0.0.{build}")
        }
    }
}
