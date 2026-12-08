pub(crate) use self::common::{FileType, Metadata, Permissions};

mod common;
#[cfg(all(target_os = "linux", any(target_env = "gnu", target_env = "musl")))]
mod statx;
