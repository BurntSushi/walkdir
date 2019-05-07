/*!
Efficient, cross-platform recursive directory traversal.

[`WalkDir`] builds an iterator that yields owned [`DirEntry`] values.
It can follow symbolic links, limit open file descriptors and skip
entire directories. [`Error`] provides context such as the path where an
I/O error or symbolic link loop occurred.

Use [`cursor::Cursor`] to borrow entries and access parent directory handles
during traversal.

This crate is robust with respect to long path names and
Time-Of-Check-Time-Of-Use (TOCTOU) errors.

# Installation

To add `walkdir` to your project, add this to your `Cargo.toml`:

```text
[dependencies]
walkdir = "3"
```

Or run `cargo add walkdir`. Once installed, basic usage for just recursively
walking a directory is simple:

```no_run
use walkdir::WalkDir;

for result in WalkDir::new("path/to/directory") {
    let entry = result?;
    println!("{}", entry.path().display());
}

# Ok::<(), walkdir::Error>(())
```

# When to use `walkdir`?

Using just [`std::fs::read_dir`], it's not that difficult to implement your own
recursive directory traversal (without actually using recursion):

```
use std::{io, path::{Path, PathBuf}};

fn list_files_recursively(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut res = Vec::new();
    let mut work = vec![dir.to_path_buf()];
    while let Some(dir) = work.pop() {
        for entry in dir.read_dir()? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                work.push(entry.path())
            } else if file_type.is_file() {
                res.push(entry.path())
            }
        }
    }
    Ok(res)
}
```

There are a few different issues with this implementation that walkdir solves:

* The above does a _breadth first_ traversal where as walkdir always does a
_depth first_ traversal. A breadth first traversal will typically use more
memory because directory trees tend to be wider than they are deeper.
* walkdir supports many more configuration options to change the behavior of
traversal. For example, the above code will not follow symbolic links---as
walkdir also does not do by default---but switching walkdir to follow symbolic
links is a simple configuration switch via [`WalkDir::follow_links`]. Adjusting
the above code to do this is non-trivial because symbolic links can form a
loop. walkdir will automatically do loop detection for you and yield an error
if it occurs.
* The above code is not robust with respect to renaming of directories (at any
depth) during traversal. walkdir is by using APIs such as `openat` on Unix and
the analogous routines on Windows.

In summary, if you don't need the robustness and customization offered by
walkdir, then a simple solution like that above may work. But if you need to
do much beyond or that, or want to be as efficient and robust as possible,
then walkdir is likely a better fit.

# Types

One word of caution while using this crate: its implementation needs to
rebuild a good chunk of the standard library's own `std::fs` implementation.
And in particular, `walkdir` provides its _own_ copies of types like
[`OpenOptions`], [`Metadata`] and [`FileType`].

# Examples

Throughout the docs of this crate, we use internal helper routines `setup_tree`
and `output_tree` to, respectively, create a directory structure and to output
a directory structure read from a `WalkDir` iterator.

## Example: walk a directory tree in depth-first order

```
# mod doctest_helper {
#     include!(concat!(
#         env!("CARGO_MANIFEST_DIR"),
#         "/src/tests/doctest_helper.rs",
#     ));
# }
# use doctest_helper::{output_tree, setup_tree};
use walkdir::WalkDir;

let layout = "\
project/
  src/
    lib.rs
";
let tree = setup_tree(layout)?;
let walk = WalkDir::new(tree.path().join("project"));
assert_eq!(output_tree(walk), layout);
# Ok::<(), anyhow::Error>(())
```

# Example: follow symbolic links

Enable [`WalkDir::follow_links`] to traverse symbolic links. Here, `docs`
points to `shared`, and `readme.txt` is visited under the link's path.

```
# mod doctest_helper {
#     include!(concat!(
#         env!("CARGO_MANIFEST_DIR"),
#         "/src/tests/doctest_helper.rs",
#     ));
# }
# use doctest_helper::{output_tree, setup_tree};
use walkdir::WalkDir;

let tree = setup_tree("
shared/
  readme.txt
project/
  docs -> ../shared/
");
# if tree.as_ref().is_err_and(doctest_helper::symlinks_unavailable) {
#     return Ok(());
# }
let tree = tree?;

let walk = WalkDir::new(tree.path().join("project")).follow_links(true);
assert_eq!(output_tree(walk), "\
project/
  docs/
    readme.txt
");
# Ok::<(), anyhow::Error>(())
```

# Example: ignoring errors

Ignore errors with [`Iterator::filter_map`]. Following `broken` yields an
error because its target is missing. The output contains the entries the
walk visited successfully.

```
# mod doctest_helper {
#     include!(concat!(
#         env!("CARGO_MANIFEST_DIR"),
#         "/src/tests/doctest_helper.rs",
#     ));
# }
# use doctest_helper::{output_tree, setup_tree};
use walkdir::WalkDir;

let tree = setup_tree("
project/
  broken -> ../missing/
  src/
    lib.rs
");
# if tree.as_ref().is_err_and(doctest_helper::symlinks_unavailable) {
#     return Ok(());
# }
let tree = tree?;

let project = tree.path().join("project");
# let error = WalkDir::new(&project)
#     .follow_links(true)
#     .into_iter()
#     .find_map(Result::err)
#     .unwrap();
# assert_eq!(error.path(), Some(project.join("broken").as_path()));
let entries = WalkDir::new(&project)
    .follow_links(true)
    .sort_by_file_name()
    .into_iter()
    .filter_map(Result::ok);
assert_eq!(output_tree(entries.map(Ok)), "\
project/
  src/
    lib.rs
");
# Ok::<(), anyhow::Error>(())
```

# Example: skip hidden files and directories

Use [`IntoIter::filter_entry`] and [`DirEntry::is_hidden`] to skip hidden files
and prune hidden directories. The output skips `.env` and the `.cache` subtree.

```
# mod doctest_helper {
#     include!(concat!(
#         env!("CARGO_MANIFEST_DIR"),
#         "/src/tests/doctest_helper.rs",
#     ));
# }
# use doctest_helper::{output_tree, setup_tree};
use walkdir::WalkDir;

let tree = setup_tree("
project/
  .env
  .cache/
    index.txt
  src/
    lib.rs
")?;

let walk = WalkDir::new(tree.path().join("project"))
    .into_iter()
    .filter_entry(|entry| !entry.is_hidden());
assert_eq!(output_tree(walk), "\
project/
  src/
    lib.rs
");
# Ok::<(), anyhow::Error>(())
```
*/

#![deny(missing_docs)]
#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(doctest)]
doc_comment::doctest!("../README.md");

pub use crate::{
    error::Error,
    metadata::{
        FileType, Metadata, OpenOptions, Permissions, metadata,
        symlink_metadata,
    },
    walk::{DirEntry, FilterEntry, IntoIter, TryFilterEntry, WalkDir},
};

#[macro_use]
mod macros;

pub mod cursor;
mod error;
mod metadata;
pub mod os;
#[cfg(test)]
mod tests;
mod util;
mod walk;
