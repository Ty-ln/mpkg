//! `mpkg self-update`: replace mpkg and mpkg-vm with the latest release.
//!
//! Same trust chain as install.sh: GitHub release over HTTPS plus SHA-256 checksum.
//! Files are swapped with rename, so an interruption never leaves a broken mpkg.

use crate::backend::run as run_cmd;
use crate::setup::{Release, latest_release};
use anyhow::{Context, Result, bail};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const RELEASES_API: &str = "https://api.github.com/repos/Ty-ln/mpkg/releases/latest";
const ASSET: &str = "mpkg-macos-universal.tar.gz";
const CHECKSUM: &str = "mpkg-macos-universal.tar.gz.sha256";
/// Replaced in this order: if mpkg-vm fails, the old mpkg still runs.
const BINARIES: [&str; 2] = ["mpkg-vm", "mpkg"];

fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let mut parts = v.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

/// bin directory of an install.sh installation (MPKG_HOME, as in install.sh).
fn install_bin_dir() -> Result<PathBuf> {
    let home = match std::env::var_os("MPKG_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".mpkg"),
    };
    Ok(home.join("bin"))
}

fn asset_url<'a>(release: &'a Release, name: &str) -> Result<&'a str> {
    release
        .assets
        .iter()
        .find(|a| a.name == name)
        .map(|a| a.browser_download_url.as_str())
        .with_context(|| format!("release {} has no {name}", release.tag_name))
}

fn sha256(file: &Path) -> Result<String> {
    let out = Command::new("shasum")
        .args(["-a", "256"])
        .arg(file)
        .output()
        .context("`shasum` failed")?;
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .context("`shasum` returned nothing")
}

fn path_str(p: &Path) -> Result<&str> {
    p.to_str().context("invalid temp path")
}

/// Download, verify and unpack the release into `tmp`.
fn download(release: &Release, tmp: &Path) -> Result<()> {
    let archive = tmp.join(ASSET);
    let checksum = tmp.join(CHECKSUM);
    run_cmd(
        "curl",
        &[
            "-fL",
            "--retry",
            "3",
            "--progress-bar",
            "-o",
            path_str(&archive)?,
            asset_url(release, ASSET)?,
        ],
        false,
    )?;
    run_cmd(
        "curl",
        &[
            "-fsSL",
            "-o",
            path_str(&checksum)?,
            asset_url(release, CHECKSUM)?,
        ],
        false,
    )?;
    let expected = std::fs::read_to_string(&checksum)?;
    if expected.split_whitespace().next() != Some(sha256(&archive)?.as_str()) {
        bail!("Checksum mismatch – download corrupted or tampered with. Nothing was changed.");
    }
    println!("✓ Checksum verified");
    // Only the two named files: nothing else from the archive lands anywhere.
    run_cmd(
        "tar",
        &[
            "-xzf",
            path_str(&archive)?,
            "-C",
            path_str(tmp)?,
            BINARIES[0],
            BINARIES[1],
        ],
        false,
    )
}

fn replace_binaries(tmp: &Path, bin_dir: &Path) -> Result<()> {
    for name in BINARIES {
        let staged = bin_dir.join(format!(".{name}.new"));
        std::fs::copy(tmp.join(name), &staged)
            .with_context(|| format!("cannot write {}", staged.display()))?;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&staged, bin_dir.join(name))
            .with_context(|| format!("cannot replace {}", bin_dir.join(name).display()))?;
    }
    Ok(())
}

pub fn run(dry_run: bool) -> Result<()> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let bin_dir = install_bin_dir()?;
    if exe.parent() != bin_dir.canonicalize().ok().as_deref() {
        bail!(
            "This mpkg ({}) was not installed with install.sh – update it the way you installed it.",
            exe.display()
        );
    }

    let current = env!("CARGO_PKG_VERSION");
    let release = latest_release(RELEASES_API)?;
    let latest = parse_version(&release.tag_name)
        .with_context(|| format!("unknown release version `{}`", release.tag_name))?;
    if parse_version(current).is_some_and(|now| latest <= now) {
        println!("✓ mpkg {current} is up to date.");
        return Ok(());
    }
    println!("Updating mpkg {current} → {} …", release.tag_name);
    if dry_run {
        println!("→ would download {}", asset_url(&release, ASSET)?);
        println!("→ would replace mpkg and mpkg-vm in {}", bin_dir.display());
        return Ok(());
    }

    let tmp = std::env::temp_dir().join(format!("mpkg-update-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let result = download(&release, &tmp).and_then(|()| replace_binaries(&tmp, &bin_dir));
    let _ = std::fs::remove_dir_all(&tmp);
    result?;
    println!("✓ mpkg updated to {}", release.tag_name);
    println!("  A running VM keeps the old helper until its next start.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_version;

    #[test]
    fn compares_release_versions() {
        assert_eq!(parse_version("v0.8.0"), Some((0, 8, 0)));
        assert_eq!(parse_version("0.10.2"), Some((0, 10, 2)));
        assert!(parse_version("v0.10.0") > parse_version("v0.9.9"));
        assert_eq!(parse_version("v1.2"), None);
        assert_eq!(parse_version("latest"), None);
    }
}
