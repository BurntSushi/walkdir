# CHANGELOG

3.1.1 (2026-12-12)
==================
Bug fixes:

* [#235](https://github.com/BurntSushi/walkdir/issues/235):
Relax windows-sys dependency version constraints.


3.1.0 (2026-12-08)
==================
Enhancements:

* [10863c9](https://github.com/BurntSushi/walkdir/commit/10863c94e0a8f3ca8d9693db762c13dd5999d99c):
Add new shallow directory cursor API.

Bug fixes:

* [#229](https://github.com/BurntSushi/walkdir/issues/229), [#230](https://github.com/BurntSushi/walkdir/issues/230):
Build on `i686-linux-android` and `armv7-linux-androideabi`.
* [#228](https://github.com/BurntSushi/walkdir/issues/228):
Add support for `statx` on Linux.


3.0.0 (2026-12-07)
==================
This release of walkdir corresponds to a complete
[rewrite of the crate](https://github.com/BurntSushi/walkdir/pull/226).

This rewrite was principally motivated by walkdir's susceptibility to some
cases of Time-Of-Check-Time-Of-Use (TOCTOU) errors. For example, in walkdir
2, if a directory was renamed while descending into it, traversal could
fail because all of its system calls were done using file paths. Similarly,
if directories were replaced by symbolic links at the right moment, it was
possible to get walkdir to follow those symbolic links even when the setting to
follow symbolic links was disabled.

In walkdir 3, all of these problems are fixed. This is done by using routines
like `openat` and `fstatat` to open files relative to a parent directory
file descriptor. (Analogous routines are used on Windows too.) This not only
makes directory traversal more secure (which might matter in trusted contexts),
but it also leads to a modest performance improvement as well.

In addition to the walkdir 3 top-level API _mostly_ staying the same as walkdir
2, walkdir 3 also introduces a new sub-module called `cursor` with a lower
level API. The principal difference is that it returns borrowed directory
entries along with the corresponding parent file descriptor. The following
example shows how to use this new lower level API and how to query a directory
entry's metadata in a way that is robust with respect to renames, removals and
so on:

```rust
use walkdir::cursor::Cursor;

// We skip the root entry here because it has
// no parent file descriptor.
let mut cursor = Cursor::builder().min_depth(1).build("src");
while let Some(result) = cursor.next() {
    let entry = result?;
    let parent = entry.parent().expect("parent file descriptor");
    let dir_entry = entry.dir_entry();
    println!(
        "{} {} (size: {} bytes)",
        "--".repeat(dir_entry.depth()),
        dir_entry.path().display(),
        parent.metadata(dir_entry.file_name())?.len(),
    );
}
```

The trade-off is that this lower level API is a bit more annoying to use. Since
the directory entry is borrowed right from the cursor, you get less allocation
but lack the nicer `Iterator` interface that the higher level API supports.

While I've tried to minimize changes to the top-level API to keep migration
smooth, there are some worth highlighting:

* In order to support being robust with respect to TOCTOU errors, walkdir had
to become master of its own destiny. Specifically, walkdir defines its own
`Metadata`, `FileType`, `Permissions` and `OpenOptions` types that are meant to
be mirrors of the corresponding types in `std::fs`. This may cause problems
for upgrading if you were relying on walkdir to return the `std:fs` types.
There is no way to convert between std's types and walkdir's types, so if you
must need both, you may need to introduce your own abstraction such as a trait
or an enum.
* The top-level `walkdir::Result` alias has been removed.
* `WalkDir::max_open` no longer defaults to a small but reasonable number.
Instead, it defaults to no effective limit at all. This is because closing
parent directory descriptors is fundamentally incompatible with returning
parent directory descriptors in order to be robust with respect to TOCTOU
errors.

Note that I've tried my best to support as many platforms as possible, but it's
likely that support is not as good as Rust's standard library. I'm open to
adding more support, but the real solution is to stabilize `std::fs::Dir`.
That should allow a lot of code in `walkdir` to be deleted.
