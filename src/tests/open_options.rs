use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use crate::{OpenOptions, cursor::Dir, tests::util::TempDir};

#[test]
fn file_options_match_std() {
    check_file_options_match_std(false);
}

#[test]
fn relative_file_options_match_std() {
    check_file_options_match_std(true);
}

fn check_file_options_match_std(relative: bool) {
    let tmpdir = TempDir::new();
    let dir = Dir::open(tmpdir.path()).unwrap();
    for bits in 0..64 {
        for exists in [false, true] {
            let name = format!("ours-{bits}-{exists}");
            let path = tmpdir.join(&name);
            let std_path = tmpdir.join(format!("std-{bits}-{exists}"));
            if exists {
                fs::write(&path, "original").unwrap();
                fs::write(&std_path, "original").unwrap();
            }
            let read = bits & 1 != 0;
            let write = bits & 2 != 0;
            let append = bits & 4 != 0;
            let truncate = bits & 8 != 0;
            let create = bits & 16 != 0;
            let create_new = bits & 32 != 0;

            let mut ours = OpenOptions::new();
            ours.read(read)
                .write(write)
                .append(append)
                .truncate(truncate)
                .create(create)
                .create_new(create_new);

            let mut std = fs::OpenOptions::new();
            std.read(read)
                .write(write)
                .append(append)
                .truncate(truncate)
                .create(create)
                .create_new(create_new);

            let actual = if relative {
                dir.open_file_with(&name, &ours)
            } else {
                ours.open(&path)
            };
            // On WASI, openat can drop write access on a relative open.
            // Compare open results and filesystem effects in those cases.
            let compare_access =
                !(cfg!(all(target_os = "wasi", target_env = "p1"))
                    && relative
                    && (write || append));
            match (actual, std.open(&std_path)) {
                (Ok(mut ours), Ok(mut std)) if compare_access => {
                    let mut actual = String::new();
                    let mut expected = String::new();
                    assert_eq!(
                        ours.read_to_string(&mut actual).map_err(|e| e.kind()),
                        std.read_to_string(&mut expected)
                            .map_err(|e| e.kind()),
                        "read with options {bits}, exists={exists}",
                    );
                    assert_eq!(actual, expected);
                    assert_eq!(
                        ours.write(b"new").map_err(|e| e.kind()),
                        std.write(b"new").map_err(|e| e.kind()),
                        "write with options {bits}, exists={exists}",
                    );
                }
                (Ok(_), Ok(_)) => {}
                (Err(ours), Err(std)) => {
                    assert_eq!(ours.kind(), std.kind(), "{bits}, {exists}");
                }
                result => panic!(
                    "different results for {bits}, {exists}: {result:?}"
                ),
            }
            assert_eq!(
                fs::read(&path).map_err(|e| e.kind()),
                fs::read(&std_path).map_err(|e| e.kind()),
                "{bits}, {exists}",
            );
        }
    }
}

#[test]
fn open_file() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("nested");

    fs::write(tmpdir.join("file"), "contents").unwrap();
    fs::write(tmpdir.join("nested/file"), "contents").unwrap();

    let dir = Dir::open(tmpdir.path()).unwrap();
    for path in [
        PathBuf::from("file"),
        Path::new("nested").join("file"),
        PathBuf::from("nested/file"),
        tmpdir.join("file"),
    ] {
        let mut file = dir.open_file(&path).unwrap();
        let mut contents = String::new();
        file.read_to_string(&mut contents).unwrap();
        assert_eq!(contents, "contents");
        assert!(file.write(b"overwrite").is_err());
    }

    assert_eq!(fs::read(tmpdir.join("file")).unwrap(), b"contents");
    assert_eq!(
        dir.open_file("missing").unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    assert_eq!(
        dir.open_file("fi\0le").unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput
    );
}

#[test]
fn relative_file_options_after_rename() {
    if !Dir::supports_relative() {
        return;
    }
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("parent");

    fs::write(tmpdir.join("parent/file"), "original").unwrap();

    let dir = Dir::open(tmpdir.join("parent")).unwrap();
    fs::rename(tmpdir.join("parent"), tmpdir.join("renamed")).unwrap();
    tmpdir.mkdirp("parent");

    fs::write(tmpdir.join("parent/file"), "replacement").unwrap();
    let mut contents = String::new();
    dir.open_file("file").unwrap().read_to_string(&mut contents).unwrap();
    assert_eq!(contents, "original");

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    dir.open_file_with("created", &opts)
        .unwrap()
        .write_all(b"new contents")
        .unwrap();
    assert_eq!(
        fs::read(tmpdir.join("renamed/created")).unwrap(),
        b"new contents"
    );
    assert!(!tmpdir.join("parent/created").exists());
    assert_eq!(fs::read(tmpdir.join("parent/file")).unwrap(), b"replacement");
}

#[test]
fn directory_options() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child");
    tmpdir.touch("child/leaf");

    let mut opts = OpenOptions::new();
    opts.read(true);
    let root = Dir::open_with(tmpdir.path(), &opts).unwrap();
    let child = root.open_dir_with("child", &opts).unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().non_recursive(child),
        @r#"file "leaf""#,
    );

    let child = opts.clone().open_dir(tmpdir.join("child")).unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().non_recursive(child),
        @r#"file "leaf""#,
    );

    let child = root.open_dir_with(tmpdir.join("child"), &opts).unwrap();
    insta::assert_snapshot!(
        tmpdir.snapshot().non_recursive(child),
        @r#"file "leaf""#,
    );
}

#[cfg(unix)]
#[test]
fn unix_options() {
    use crate::os::unix::OpenOptionsExt;
    use std::os::unix::fs::{
        MetadataExt, OpenOptionsExt as StdOpenOptionsExt,
    };

    let tmpdir = TempDir::new();
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true).mode(0o600);
    opts.open(tmpdir.join("ours")).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(tmpdir.join("std"))
        .unwrap();
    assert_eq!(
        fs::metadata(tmpdir.join("ours")).unwrap().mode(),
        fs::metadata(tmpdir.join("std")).unwrap().mode(),
    );

    let root = Dir::open(tmpdir.path()).unwrap();
    root.open_file_with("relative", &opts).unwrap();
    assert_eq!(
        fs::metadata(tmpdir.join("relative")).unwrap().mode(),
        fs::metadata(tmpdir.join("std")).unwrap().mode(),
    );

    let mut opts = OpenOptions::new();
    opts.read(true).custom_flags(libc::O_WRONLY);

    let mut text = String::new();
    opts.open(tmpdir.join("ours")).unwrap().read_to_string(&mut text).unwrap();

    let root = opts.open_dir(tmpdir.path()).unwrap();
    root.open_dir_with(".", &opts).unwrap();
    root.open_file_with("ours", &opts)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
}

#[cfg(unix)]
#[test]
fn unix_directory_no_follow() {
    use crate::os::unix::OpenOptionsExt;

    if !Dir::supports_relative() {
        return;
    }
    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child");
    tmpdir.touch("file");
    tmpdir.symlink_dir("child", "link");
    tmpdir.symlink_file("file", "file-link");

    let root = Dir::open(tmpdir.path()).unwrap();
    let mut opts = OpenOptions::new();
    opts.read(true).custom_flags(libc::O_NOFOLLOW);
    assert!(Dir::open_with(tmpdir.join("link"), &opts).is_err());
    assert!(root.open_dir_with("link", &opts).is_err());
    assert!(root.open_file_with("file-link", &opts).is_err());

    opts.custom_flags(0);
    opts.open_dir(tmpdir.join("link")).unwrap();
    root.open_dir_with("link", &opts).unwrap();
    root.open_file_with("file-link", &opts).unwrap();
    root.open_file("file-link").unwrap();
}

#[test]
fn open_dir_rejects_regular_files() {
    let tmpdir = TempDir::new();
    tmpdir.touch("file");
    let path = tmpdir.join("file");
    let dir = Dir::open(tmpdir.path()).unwrap();

    for result in [Dir::open(&path), dir.open_dir(&path), dir.open_dir("file")]
    {
        assert_eq!(
            result.unwrap_err().kind(),
            std::io::ErrorKind::NotADirectory,
        );
    }
}

#[cfg(windows)]
#[test]
fn windows_relative_lookup_ignores_case() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("Mixed");
    fs::write(tmpdir.join("Mixed/File"), b"contents").unwrap();

    let root = Dir::open(tmpdir.path()).unwrap();
    let child = root.open_dir("mIxEd").unwrap();
    let mut contents = String::new();
    child.open_file("fIlE").unwrap().read_to_string(&mut contents).unwrap();
    assert_eq!(contents, "contents");
    assert!(root.metadata("mixed/file").unwrap().file_type().is_file());
    assert!(
        root.symlink_metadata("MIXED/FILE").unwrap().file_type().is_file()
    );
}

#[cfg(windows)]
#[test]
fn windows_open_dir_preserves_regular_files_on_error() {
    use crate::os::windows::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;

    let tmpdir = TempDir::new();
    let path = tmpdir.join("file");
    fs::write(&path, b"original").unwrap();
    let dir = Dir::open(tmpdir.path()).unwrap();

    let mut opts = OpenOptions::new();
    opts.write(true).truncate(true);
    assert!(opts.open_dir(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"original");

    opts.truncate(false).custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
    assert!(dir.open_dir_with(&path, &opts).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"original");
}

#[cfg(windows)]
#[test]
fn windows_open_dir_long_path() {
    let tmpdir = TempDir::new();
    let component = "a".repeat(100);
    let relative = Path::new(&component).join(&component).join(&component);
    tmpdir.mkdirp(&relative);
    Dir::open(tmpdir.join(relative)).unwrap();
}

#[cfg(windows)]
#[test]
fn windows_file_directory_options() {
    use crate::os::windows::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child");
    let dir = Dir::open(tmpdir.path()).unwrap();
    assert!(dir.open_file("child").is_err());

    let mut opts = OpenOptions::new();
    opts.read(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    let file = dir.open_file_with("child", &opts).unwrap();
    assert!(file.metadata().unwrap().is_dir());
    let file = dir.open_file_with(tmpdir.join("child"), &opts).unwrap();
    assert!(file.metadata().unwrap().is_dir());
}

#[cfg(windows)]
#[test]
fn windows_directory_sharing() {
    use crate::os::windows::OpenOptionsExt;

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child");

    let root = Dir::open(tmpdir.path()).unwrap();
    let mut opts = OpenOptions::new();
    opts.read(true).share_mode(0);
    let child = root.open_dir_with("child", &opts).unwrap();
    assert!(Dir::open(tmpdir.join("child")).is_err());
    drop(child);

    let child = opts.open_dir(tmpdir.join("child")).unwrap();
    assert!(root.open_dir("child").is_err());
    drop(child);
    root.open_dir("child").unwrap();
}

#[cfg(windows)]
#[test]
fn windows_directory_delete_on_close() {
    use crate::os::windows::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("absolute");
    tmpdir.mkdirp("relative");

    let root = Dir::open(tmpdir.path()).unwrap();
    let mut opts = OpenOptions::new();
    opts.read(true).custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
    let dir = opts.open_dir(tmpdir.join("absolute")).unwrap();
    drop(dir);
    assert!(!tmpdir.join("absolute").exists());

    let dir = root.open_dir_with("relative", &opts).unwrap();
    drop(dir);
    assert!(!tmpdir.join("relative").exists());
}

#[cfg(windows)]
#[test]
fn windows_directory_access() {
    use crate::os::windows::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_READ_ATTRIBUTES;

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("child");

    let mut opts = OpenOptions::new();
    opts.access_mode(FILE_READ_ATTRIBUTES);

    let root = opts.open_dir(tmpdir.path()).unwrap();
    root.file_system_id().unwrap();

    let child = root.open_dir_with("child", &opts).unwrap();
    child.file_system_id().unwrap();

    let mut cursor = child.into_cursor().unwrap();
    let mut buffer = crate::cursor::dir::DirCursorBuffer::new();
    assert!(cursor.advance(&mut buffer).is_err());
    assert!(!cursor.advance(&mut buffer).unwrap());
}
