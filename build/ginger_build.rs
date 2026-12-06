// Copied from the ginger repository, crates/ginger-build/src/lib.rs. Keep the copies the same
// until this becomes its own crate.

//! Build-script helper that gives a binary its version from git and records its name and version
//! in an ELF package note.
//!
//! Call [`stamp_package`] from a binary crate's `build.rs`. It:
//!
//! - works out the version (see [`get_version`]) and exposes it to the crate as the compile-time
//!   environment variable [`VERSION_ENV`], for `--version` output;
//! - on Linux and FreeBSD targets, has the linker add a `.note.package` section holding
//!   `{"type":"ginger","name":<package name>,"version":<version>}`. This is the package metadata
//!   note from <https://systemd.io/ELF_PACKAGE_METADATA/>, which `gingervm` reads to record the
//!   software in an image. The linker must support `--package-metadata`: GNU ld 2.39 or later,
//!   lld 15 or later, or mold.
//!
//! The version comes from git, so a build outside a git checkout fails unless
//! [`VERSION_OVERRIDE_ENV`] supplies the version.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The compile-time environment variable holding the version, read with
/// `env!("GINGER_BUILD_VERSION")`.
pub const VERSION_ENV: &str = "GINGER_BUILD_VERSION";

/// Set at build time to use this exact version instead of asking git, for a build from a source
/// tree that is not a git checkout.
pub const VERSION_OVERRIDE_ENV: &str = "GINGER_BUILD_VERSION_OVERRIDE";

/// Number of hexadecimal digits of the commit ID in a version. Fixed, rather than git's default
/// short ID, which grows with the repository so the same commit would print differently over time.
const COMMIT_ID_LENGTH: usize = 12;

/// The state of the git checkout being built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitState {
    /// The full ID of the commit checked out.
    pub commit: String,
    /// The tags pointing at that commit.
    pub tags: Vec<String>,
    /// True when `git status` shows changes, including untracked files that are not ignored.
    pub dirty: bool,
}

/// Works out the version of a build of a package whose `Cargo.toml` says `package_version`.
///
/// - A clean checkout of a commit tagged `package_version` (or `v` followed by it) is that
///   release, and the version is `package_version` unchanged, such as `0.8.14`.
/// - Anything else is the package version, a hyphen, and the first 12 digits of the commit ID,
///   such as `0.8.14-rc-30d0277abcd1`, followed by `+dirty` when the checkout has changes.
///
/// A commit with a release tag but local changes is not that release, so it gets the long form.
pub fn get_version(package_version: &str, git: &GitState) -> String {
    let tagged = git
        .tags
        .iter()
        .any(|tag| tag == package_version || tag.strip_prefix('v') == Some(package_version));
    if tagged && !git.dirty {
        return package_version.to_string();
    }
    let commit = &git.commit[..git.commit.len().min(COMMIT_ID_LENGTH)];
    let dirty = if git.dirty { "+dirty" } else { "" };
    format!("{package_version}-{commit}{dirty}")
}

/// The JSON payload of the package note.
pub fn get_package_metadata(name: &str, version: &str) -> String {
    format!(r#"{{"type":"ginger","name":"{name}","version":"{version}"}}"#)
}

/// Checks that a name or version holds only characters that need no escaping in JSON or on a
/// linker command line, and are expected in a package name or version.
fn check_value(what: &str, value: &str) -> Result<(), String> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+');
    if value.is_empty() || !value.chars().all(allowed) {
        return Err(format!(
            "{what} {value:?} must be non-empty and contain only ASCII letters, digits, '.', '-', \
             '_' and '+'"
        ));
    }
    Ok(())
}

/// Stamps the calling package's binaries with their version. Call from `build.rs`; it panics,
/// failing the build, when the version cannot be worked out.
pub fn stamp_package() {
    if let Err(e) = try_stamp_package() {
        panic!("ginger-build: {e}");
    }
}

fn try_stamp_package() -> Result<(), String> {
    let name = get_env("CARGO_PKG_NAME")?;
    let package_version = get_env("CARGO_PKG_VERSION")?;
    let manifest_dir = PathBuf::from(get_env("CARGO_MANIFEST_DIR")?);

    println!("cargo:rerun-if-env-changed={VERSION_OVERRIDE_ENV}");
    let version = match env::var(VERSION_OVERRIDE_ENV) {
        Ok(version) => version,
        Err(_) => {
            let git = Git::new(&manifest_dir);
            git.watch()?;
            get_version(&package_version, &git.get_state()?)
        }
    };
    check_value("package name", &name)?;
    check_value("version", &version)?;

    println!("cargo:rustc-env={VERSION_ENV}={version}");
    if has_package_notes(&get_env("CARGO_CFG_TARGET_OS")?) {
        // -Xlinker rather than -Wl: -Wl splits its argument at commas, and the JSON has commas.
        println!("cargo:rustc-link-arg-bins=-Xlinker");
        println!(
            "cargo:rustc-link-arg-bins=--package-metadata={}",
            get_package_metadata(&name, &version)
        );
    }
    Ok(())
}

/// ELF targets whose linkers take `--package-metadata`. Others get the version without a note.
fn has_package_notes(target_os: &str) -> bool {
    matches!(target_os, "linux" | "freebsd")
}

fn get_env(name: &str) -> Result<String, String> {
    env::var(name).map_err(|_| format!("{name} is not set; call stamp_package from build.rs"))
}

/// Runs git in the package's directory.
struct Git<'a> {
    dir: &'a Path,
}

impl<'a> Git<'a> {
    fn new(dir: &'a Path) -> Self {
        Git { dir }
    }

    fn run(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(self.dir)
            .args(args)
            .output()
            .map_err(|e| {
                format!(
                    "could not run git to work out the version ({e}); set {VERSION_OVERRIDE_ENV} \
                     to build without git"
                )
            })?;
        if !output.status.success() {
            return Err(format!(
                "`git {}` failed: {}; set {VERSION_OVERRIDE_ENV} to build outside a git checkout",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        String::from_utf8(output.stdout)
            .map(|s| s.trim_end().to_string())
            .map_err(|_| {
                format!(
                    "`git {}` printed something other than UTF-8",
                    args.join(" ")
                )
            })
    }

    fn get_state(&self) -> Result<GitState, String> {
        let commit = self.run(&["rev-parse", "HEAD"])?;
        let tags = self.run(&["tag", "--points-at", "HEAD"])?;
        // Without --no-optional-locks, status rewrites the index to refresh its cached file
        // times, and the index is one of the files watched, so every build would run again.
        let status = self.run(&["--no-optional-locks", "status", "--porcelain"])?;
        Ok(GitState {
            commit,
            tags: tags.lines().map(str::to_string).collect(),
            dirty: !status.is_empty(),
        })
    }

    /// Tells Cargo to run the build script again when the answer could change: a new commit, a
    /// checkout, a new tag, or an edit to any file in the repository.
    fn watch(&self) -> Result<(), String> {
        let git_dir = PathBuf::from(self.run(&["rev-parse", "--absolute-git-dir"])?);
        let common_dir = PathBuf::from(self.run(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
        ])?);
        for path in [
            git_dir.join("HEAD"),
            git_dir.join("index"),
            common_dir.join("packed-refs"),
            common_dir.join("refs"),
        ] {
            println!("cargo:rerun-if-changed={}", path.display());
        }
        // Every top-level entry git tracks, rather than the repository directory itself, which
        // would include `target/` and so change on every build.
        let top = PathBuf::from(self.run(&["rev-parse", "--show-toplevel"])?);
        let entries = self.run(&["ls-tree", "--full-tree", "--name-only", "HEAD"])?;
        for entry in entries.lines() {
            println!("cargo:rerun-if-changed={}", top.join(entry).display());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMIT: &str = "30d0277abcd1ef0123456789abcdef0123456789";

    fn get_state(tags: &[&str], dirty: bool) -> GitState {
        GitState {
            commit: COMMIT.to_string(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            dirty,
        }
    }

    #[test]
    fn test_clean_release_tag_gives_the_package_version() {
        assert_eq!(
            "0.8.14",
            get_version("0.8.14", &get_state(&["0.8.14"], false))
        );
    }

    #[test]
    fn test_release_tag_may_start_with_v() {
        assert_eq!(
            "0.5.3",
            get_version("0.5.3", &get_state(&["v0.5.3"], false))
        );
    }

    #[test]
    fn test_untagged_commit_gets_the_commit_id() {
        assert_eq!(
            "0.8.14-rc-30d0277abcd1",
            get_version("0.8.14-rc", &get_state(&[], false))
        );
    }

    #[test]
    fn test_changes_add_dirty() {
        assert_eq!(
            "0.8.14-rc-30d0277abcd1+dirty",
            get_version("0.8.14-rc", &get_state(&[], true))
        );
    }

    #[test]
    fn test_release_tag_with_changes_is_not_the_release() {
        assert_eq!(
            "0.8.14-30d0277abcd1+dirty",
            get_version("0.8.14", &get_state(&["0.8.14"], true))
        );
    }

    #[test]
    fn test_tag_for_another_version_is_ignored() {
        // gadminui is released under the workspace's tag but keeps its own package version.
        assert_eq!(
            "0.1.5-30d0277abcd1",
            get_version("0.1.5", &get_state(&["0.8.14", "v0.8.14"], false))
        );
    }

    #[test]
    fn test_package_metadata() {
        assert_eq!(
            r#"{"type":"ginger","name":"appraiserd","version":"0.8.14-rc-30d0277abcd1+dirty"}"#,
            get_package_metadata("appraiserd", "0.8.14-rc-30d0277abcd1+dirty")
        );
    }

    #[test]
    fn test_check_value_refuses_characters_that_need_escaping() {
        assert!(check_value("version", "0.8.14-rc-30d0277abcd1+dirty").is_ok());
        for value in ["", "1.0\"", "1,0", "1.0 beta", "1.0\\", "(devel)"] {
            assert!(check_value("version", value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn test_package_notes_only_on_elf_targets_with_support() {
        assert!(has_package_notes("linux"));
        assert!(has_package_notes("freebsd"));
        assert!(!has_package_notes("macos"));
        assert!(!has_package_notes("windows"));
    }
}
