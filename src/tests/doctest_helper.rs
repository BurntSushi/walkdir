/*
This module contains helper routines for unit tests and doctests.

Most of the goop necessary to use this module is hidden in each doctest that
uses it. But we do expose `setup_tree` and `output_tree` to the reader.

These are useful to make doctests actually executable, and as a way to show how
different options impact traversal.
*/

use std::{
    fs::{self, File},
    io,
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, ensure};

#[cfg(test)]
use crate as walkdir;

#[cfg(unix)]
pub(super) use std::os::unix::fs::symlink as symlink_dir;
#[cfg(windows)]
pub(super) use std::os::windows::fs::symlink_dir;

pub(super) fn tempdir() -> io::Result<tempfile::TempDir> {
    // A leading dot would cause hidden-entry filters to skip the fixture root.
    const PREFIX: &str = "rust-walkdir-";
    if cfg!(target_os = "wasi") {
        // WASI has no std::env::temp_dir. The test runner preopens /tmp.
        tempfile::TempDir::with_prefix_in(PREFIX, "/tmp")
    } else {
        tempfile::TempDir::with_prefix(PREFIX)
    }
}

/// Create a temporary tree from names indented by two spaces per level.
/// Directories end in `/` and bare names create empty files. A line like
/// `alias -> ../target/` creates a directory symlink.
pub(super) fn setup_tree(spec: &str) -> anyhow::Result<tempfile::TempDir> {
    let root = tempdir()?;
    let mut path = root.path().to_path_buf();
    let mut parent_depth = 0;
    for line in spec.lines().map(str::trim_end).filter(|s| !s.is_empty()) {
        let name = line.trim_start_matches(' ');
        let indent = line.len() - name.len();
        let depth = indent / 2;
        ensure!(
            indent % 2 == 0
                && depth <= parent_depth
                && !name.starts_with('\t'),
            "invalid tree indentation: {line:?}",
        );
        for _ in depth..parent_depth {
            path.pop();
        }
        parent_depth = depth;

        let (name, target) = match name.split_once(" -> ") {
            Some((name, target)) => {
                let target = target
                    .strip_suffix('/')
                    .context("directory symlink target must end in `/`")?;
                (name, Some(target))
            }
            None => (name, None),
        };
        let is_dir = name.ends_with('/');
        let name = Path::new(name.strip_suffix('/').unwrap_or(name));
        ensure!(
            matches!(name.components().next(), Some(Component::Normal(part))
                if part == name.as_os_str()),
            "expected a single file name: {line:?}",
        );
        path.push(name);
        if let Some(target) = target {
            // Use native separators in the symlink target.
            let target = Path::new(target).components().collect::<PathBuf>();
            symlink_dir(&target, &path).with_context(|| {
                format!(
                    "failed to symlink {} to {}",
                    path.display(),
                    target.display()
                )
            })?;
            path.pop();
        } else if is_dir {
            fs::create_dir(&path).with_context(|| {
                format!("failed to create {}", path.display())
            })?;
            parent_depth += 1;
        } else {
            File::create_new(&path).with_context(|| {
                format!("failed to create {}", path.display())
            })?;
            path.pop();
        }
    }
    Ok(root)
}

#[cfg(not(any(unix, windows)))]
pub(super) fn symlink_dir(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Whether the filesystem or environment lacks directory symlink support.
#[cfg(not(test))]
pub(super) fn symlinks_unavailable(err: &anyhow::Error) -> bool {
    let Some(err) = err.downcast_ref::<io::Error>() else { return false };
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            ERROR_CALL_NOT_IMPLEMENTED, ERROR_PRIVILEGE_NOT_HELD,
        };

        if matches!(
            err.raw_os_error().map(|code| code as u32),
            Some(ERROR_CALL_NOT_IMPLEMENTED | ERROR_PRIVILEGE_NOT_HELD),
        ) {
            return true;
        }
    }
    err.kind() == io::ErrorKind::Unsupported
}

/// Render entries in traversal order, with two spaces per level.
pub(super) fn output_tree(
    entries: impl IntoIterator<Item = Result<walkdir::DirEntry, walkdir::Error>>,
) -> String {
    use std::fmt::Write;

    let mut output = String::new();
    for entry in entries {
        let entry = entry.expect("failed to walk fixture tree");
        let indent = "  ".repeat(entry.depth());
        let name = entry.file_name().to_string_lossy();
        let suffix = if entry.file_type().is_dir() { "/" } else { "" };
        writeln!(output, "{indent}{name}{suffix}").unwrap();
    }
    output
}
