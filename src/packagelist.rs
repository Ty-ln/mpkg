//! `mpkg export` / `mpkg import`: save the package list and restore it on another Mac.
//!
//! Format (TOML): canonical name → backend it was installed with.
//!   [packages]
//!   ripgrep = "homebrew"
//!   firefox = "homebrew-cask"
//! On import only apps keep their backend; everything else is chosen anew, so a list from
//! an Apple Silicon Mac (Homebrew) also works on an Intel Mac (MacPorts).

use crate::resolver::Resolver;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const CASK: &str = "homebrew-cask";
/// A package list is a few KB; anything far bigger is not one.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_NAME_LEN: usize = 100;

#[derive(Serialize, Deserialize)]
struct PackageList {
    #[serde(default)]
    packages: BTreeMap<String, String>,
}

pub fn export(resolver: &Resolver) -> Result<()> {
    let list = PackageList {
        packages: resolver.installed(),
    };
    print!(
        "# mpkg package list – restore with `mpkg import <file>`\n{}",
        toml::to_string(&list)?
    );
    Ok(())
}

/// The file may come from anywhere: names end up as arguments to brew/port, so a name
/// must not look like an option ("--force") or contain anything unusual.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+@/-".contains(c))
}

fn read_list(file: &Path) -> Result<PackageList> {
    let size = std::fs::metadata(file)
        .with_context(|| format!("cannot read {}", file.display()))?
        .len();
    if size > MAX_FILE_BYTES {
        bail!("{} is too big for a package list", file.display());
    }
    let text =
        std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
    let list: PackageList = toml::from_str(&text)
        .with_context(|| format!("{} is not a package list", file.display()))?;
    if let Some(bad) = list.packages.keys().find(|n| !valid_name(n)) {
        bail!("invalid package name `{bad}` in {}", file.display());
    }
    Ok(list)
}

pub fn import(resolver: &Resolver, file: &Path, dry_run: bool) -> Result<()> {
    let list = read_list(file)?;
    resolver.ensure_any_ready()?;
    println!("{} packages in {}:\n", list.packages.len(), file.display());

    // Keep going after a failure: one missing package should not block the others.
    let failed: Vec<(String, String)> = list
        .packages
        .iter()
        .filter_map(|(name, backend)| {
            let forced = (backend == CASK).then_some(CASK);
            resolver
                .install(std::slice::from_ref(name), forced, dry_run)
                .err()
                .map(|e| (name.clone(), format!("{e:#}")))
        })
        .collect();

    if failed.is_empty() {
        println!("\n✓ All packages are installed.");
        return Ok(());
    }
    println!("\n✗ {} packages could not be installed:", failed.len());
    for (name, err) in &failed {
        println!("  {name}: {}", err.lines().next().unwrap_or_default());
    }
    bail!("import incomplete")
}

#[cfg(test)]
mod tests {
    use super::{PackageList, valid_name};

    #[test]
    fn accepts_package_names_only() {
        for ok in [
            "ripgrep",
            "python@3.12",
            "gtk+3",
            "supabase/tap/supabase",
            "py314-tkinter",
        ] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "",
            "--force",
            "-v",
            "a b",
            "x;rm",
            "$(id)",
            &"a".repeat(101),
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn export_format_roundtrips() {
        let list = PackageList {
            packages: [("firefox", "homebrew-cask"), ("ripgrep", "homebrew")]
                .into_iter()
                .map(|(n, b)| (n.to_owned(), b.to_owned()))
                .collect(),
        };
        let text = toml::to_string(&list).unwrap();
        assert!(text.contains("[packages]"));
        let back: PackageList = toml::from_str(&text).unwrap();
        assert_eq!(back.packages["firefox"], "homebrew-cask");
    }
}
