use std::fs;

#[cfg(unix)]
use std::{
    fs::{File, FileTimes},
    io::Write,
    os::unix::fs::MetadataExt as StdMetadataExt,
    time::{Duration, SystemTime},
};

#[cfg(unix)]
use crate::{Metadata, os::unix::MetadataExt};
use crate::{cursor::Dir, tests::util::TempDir};

#[test]
fn absolute_metadata_paths() {
    let tmpdir = TempDir::new();
    let path = tmpdir.join("file");
    fs::write(&path, b"contents").unwrap();

    let dir = Dir::open(tmpdir.path()).unwrap();
    for metadata in [dir.metadata(&path), dir.symlink_metadata(&path)] {
        let metadata = metadata.unwrap();
        assert!(metadata.is_file());
        assert_eq!(metadata.len(), 8);
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn linux_creation_time() {
    let tmpdir = TempDir::new();
    let path = tmpdir.join("file");
    fs::write(&path, b"").unwrap();

    let entry =
        crate::WalkDir::new(&path).into_iter().next().unwrap().unwrap();
    let metadata = entry.metadata().unwrap();
    assert!(metadata.is_file());
    // Some kernels and filesystems cannot report birth time.
    if let Ok(expected) = fs::metadata(&path).unwrap().created() {
        assert_eq!(metadata.created().unwrap(), expected);
    }
}

#[cfg(unix)]
#[test]
fn unix_metadata_ext() {
    let tmpdir = TempDir::new();
    tmpdir.mkdirp("directory");
    let path = tmpdir.join("file");
    let mut file = File::create(&path).unwrap();
    file.write_all(&[0; 1025]).unwrap();
    let offset = Duration::new(12345, 234567890);
    let accessed = if cfg!(target_os = "dragonfly") {
        // DragonFly BSD rejects file timestamps before the Unix epoch.
        SystemTime::UNIX_EPOCH + offset
    } else {
        SystemTime::UNIX_EPOCH - offset
    };
    let modified = SystemTime::UNIX_EPOCH + Duration::new(87654, 987654321);
    let times = FileTimes::new().set_accessed(accessed).set_modified(modified);
    file.set_times(times).unwrap();
    drop(file);

    let root = Dir::open(tmpdir.path()).unwrap();
    for name in ["file", "directory"] {
        let path = tmpdir.join(name);
        let expected = fs::metadata(&path).unwrap();
        assert_matches_std(&crate::metadata(&path).unwrap(), &expected);
        assert_matches_std(&root.metadata(name).unwrap(), &expected);
    }

    let expected = fs::metadata(tmpdir.join("directory")).unwrap();
    let directory = root.open_dir("directory").unwrap();
    assert_matches_std(&directory.self_metadata().unwrap(), &expected);
    let mut buffer = crate::cursor::ReadDirBuffer::new();
    let read = directory.read_dir(&mut buffer).unwrap();
    assert_matches_std(&read.dir().self_metadata().unwrap(), &expected);
}

#[cfg(unix)]
fn assert_matches_std(actual: &Metadata, expected: &fs::Metadata) {
    // Haiku's BFS reports the current time as atime on each stat call.
    if !cfg!(target_os = "haiku") {
        assert_eq!(actual.accessed().unwrap(), expected.accessed().unwrap());
        assert_eq!(actual.atime(), expected.atime(), "atime");
        assert_eq!(actual.atime_nsec(), expected.atime_nsec(), "atime_nsec");
    }
    assert_eq!(actual.modified().unwrap(), expected.modified().unwrap());
    assert_eq!(actual.dev(), expected.dev(), "dev");
    assert_eq!(actual.ino(), expected.ino(), "ino");
    assert_eq!(actual.mode(), expected.mode(), "mode");
    assert_eq!(actual.nlink(), expected.nlink(), "nlink");
    assert_eq!(actual.uid(), expected.uid(), "uid");
    assert_eq!(actual.gid(), expected.gid(), "gid");
    assert_eq!(actual.rdev(), expected.rdev(), "rdev");
    assert_eq!(actual.size(), expected.size(), "size");
    assert_eq!(actual.mtime(), expected.mtime(), "mtime");
    assert_eq!(actual.mtime_nsec(), expected.mtime_nsec(), "mtime_nsec");
    assert_eq!(actual.ctime(), expected.ctime(), "ctime");
    assert_eq!(actual.ctime_nsec(), expected.ctime_nsec(), "ctime_nsec");
    assert_eq!(actual.blksize(), expected.blksize(), "blksize");
    assert_eq!(actual.blocks(), expected.blocks(), "blocks");
    #[cfg(target_os = "vxworks")]
    assert_eq!(actual.attrib(), expected.attrib(), "attrib");
}

#[cfg(windows)]
#[test]
fn windows_file_type_ext() {
    use crate::os::windows::FileTypeExt;

    skip_if_no_symlinks!();

    let tmpdir = TempDir::new();
    tmpdir.mkdirp("directory");
    tmpdir.touch("file");
    tmpdir.symlink_dir("directory", "directory-link");
    tmpdir.symlink_file("file", "file-link");

    let dir = Dir::open(tmpdir.path()).unwrap();
    for (name, is_dir, is_file) in [
        ("directory", false, false),
        ("file", false, false),
        ("directory-link", true, false),
        ("file-link", false, true),
    ] {
        let path = tmpdir.join(name);
        for metadata in
            [crate::symlink_metadata(&path), dir.symlink_metadata(&path)]
        {
            let file_type = metadata.unwrap().file_type();
            assert_eq!(file_type.is_symlink_dir(), is_dir, "{name}");
            assert_eq!(file_type.is_symlink_file(), is_file, "{name}");
        }
        assert!(!dir.metadata(&path).unwrap().file_type().is_symlink());
    }
}
