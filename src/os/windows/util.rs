use std::{
    ffi::{OsStr, OsString},
    io,
    marker::PhantomData,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::Path,
    ptr,
    time::{Duration, SystemTime},
};

use windows_sys::{
    Wdk::Storage::FileSystem::RtlDosPathNameToNtPathName_U_WithStatus,
    Win32::{
        Foundation::{FILETIME, RtlNtStatusToDosError, UNICODE_STRING},
        System::WindowsProgramming::RtlFreeUnicodeString,
    },
};

/// An absolute NT name allocated by ntdll.
///
/// `Dir::open_with` uses `NtCreateFile` with `FILE_DIRECTORY_FILE` so
/// Windows enforces the directory requirement during the open. Checking the
/// handle afterward would let an option like truncation affect a regular
/// file before the check.
///
/// With no parent directory handle, `NtCreateFile` needs a fully qualified
/// NT name such as `\??\C:\work\dir`. An open relative to an existing
/// directory handle can pass the relative name directly.
///
/// `NtPath::new` asks ntdll to convert the Win32 path. For long paths,
/// `to_dos_path` normalizes the absolute path before adding a verbatim prefix
/// (`\\?\` or `\\?\UNC\`). `as_unicode_str` borrows the converted name, and
/// `NtPath` frees the buffer with `RtlFreeUnicodeString` on drop.
pub(crate) struct NtPath(UNICODE_STRING);

impl NtPath {
    pub(crate) fn new(path: &Path) -> io::Result<NtPath> {
        let path = to_dos_path(path)?;
        let mut name = UNICODE_STRING::default();
        // SAFETY: The path is NUL-terminated, name is writable, and the
        // optional and reserved arguments are null.
        let status = unsafe {
            RtlDosPathNameToNtPathName_U_WithStatus(
                path.as_ptr(),
                &mut name,
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if status < 0 {
            // SAFETY: RtlNtStatusToDosError accepts any NTSTATUS value.
            let code = unsafe { RtlNtStatusToDosError(status) };
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        Ok(NtPath(name))
    }

    pub(crate) fn as_unicode_str(&self) -> UnicodeStrRef<'_> {
        UnicodeStrRef { s: self.0, _lifetime: PhantomData }
    }
}

fn to_dos_path(path: &Path) -> io::Result<Vec<u16>> {
    const SEP: u16 = b'\\' as u16;
    const COLON: u16 = b':' as u16;
    const DOT: u16 = b'.' as u16;
    const QUESTION: u16 = b'?' as u16;
    const VERBATIM: &[u16] = &[SEP, SEP, QUESTION, SEP];
    const NT: &[u16] = &[SEP, QUESTION, QUESTION, SEP];
    const LEGACY_LIMIT: usize = 248;

    let wide = to_u16s(path)?;
    if wide == [0]
        || wide.starts_with(VERBATIM)
        || wide.starts_with(NT)
        || (path.is_absolute() && wide.len() < LEGACY_LIMIT)
    {
        return Ok(wide);
    }
    // Normalize before adding a verbatim prefix, just as std does for long
    // directory paths. A short relative path can have a long absolute form.
    let wide = to_u16s(std::path::absolute(path)?)?;
    if wide.len() < LEGACY_LIMIT {
        return Ok(wide);
    }
    let (prefix, suffix) = match wide.as_slice() {
        [_, COLON, SEP, ..] => (r"\\?\", &wide[..]),
        [SEP, SEP, DOT, SEP, rest @ ..] => (r"\\?\", rest),
        [SEP, SEP, rest @ ..] => (r"\\?\UNC\", rest),
        _ => return Ok(wide),
    };
    Ok(prefix.encode_utf16().chain(suffix.iter().copied()).collect())
}

impl Drop for NtPath {
    fn drop(&mut self) {
        // SAFETY: The conversion allocated this name and it is still owned
        // by this NtPath.
        unsafe { RtlFreeUnicodeString(&mut self.0) };
    }
}

/// A wrapper around a UNICODE_STRING that is equivalent to `&[u16]`.
///
/// If the MaximumLength field of the underlying UNICODE_STRING is greater than
/// the Length field then you can test if the string is null terminated by
/// inspecting the u16 directly after the string. You cannot otherwise depend
/// on nul termination.
#[derive(Copy, Clone)]
pub(crate) struct UnicodeStrRef<'a> {
    s: UNICODE_STRING,
    _lifetime: PhantomData<&'a [u16]>,
}

static EMPTY_STRING_NULL_TERMINATED: &[u16] = &[0];

impl UnicodeStrRef<'_> {
    fn new(
        slice: &[u16],
        is_null_terminated: bool,
    ) -> io::Result<UnicodeStrRef<'_>> {
        if slice.len() > usize::from(u16::MAX) / 2 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path exceeds the maximum length of a Windows NT name",
            ));
        }
        let (len, max_len, ptr) = if slice.is_empty() {
            (0, 2, EMPTY_STRING_NULL_TERMINATED.as_ptr().cast_mut())
        } else {
            let len = slice.len() - (is_null_terminated as usize);
            (len * 2, slice.len() * 2, slice.as_ptr().cast_mut())
        };
        Ok(UnicodeStrRef {
            s: UNICODE_STRING {
                Length: len as u16,
                MaximumLength: max_len as u16,
                Buffer: ptr,
            },
            _lifetime: PhantomData,
        })
    }

    #[cfg(test)]
    pub(crate) fn from_slice_with_nul(
        slice: &[u16],
    ) -> io::Result<UnicodeStrRef<'_>> {
        if !slice.is_empty() {
            debug_assert!(slice[slice.len() - 1] == 0);
        }
        UnicodeStrRef::new(slice, true)
    }

    pub(crate) fn from_slice(slice: &[u16]) -> io::Result<UnicodeStrRef<'_>> {
        UnicodeStrRef::new(slice, false)
    }

    pub(crate) const fn as_ptr(&self) -> *const UNICODE_STRING {
        &self.s
    }
}

/// Decode a wide string into reusable storage, preserving unpaired surrogates.
pub(crate) fn from_wide_into(wide: &[u16], dst: &mut OsString) {
    dst.clear();
    dst.reserve(wide.len());
    let mut utf8 = [0; 4];
    let mut offset = 0;
    for decoded in char::decode_utf16(wide.iter().copied()) {
        match decoded {
            Ok(ch) => {
                dst.push(ch.encode_utf8(&mut utf8));
                offset += ch.len_utf16();
            }
            // There is no safe std API for appending a surrogate directly.
            // Preserve the remaining input with one temporary conversion.
            Err(_) => {
                dst.push(OsString::from_wide(&wide[offset..]));
                break;
            }
        }
    }
}

/// Returns a conventionally UTF-16 nul-terminated buffer.
pub(crate) fn to_u16s<S: AsRef<OsStr>>(s: S) -> io::Result<Vec<u16>> {
    fn inner(s: &OsStr) -> io::Result<Vec<u16>> {
        if s.as_encoded_bytes().contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "strings passed to WinAPI cannot contain NULs",
            ));
        }

        // Most paths are ASCII, so reserve capacity for as much as there are
        // bytes in the OsStr plus one for the null-terminating character. We
        // are not wasting bytes here as paths created by this function are
        // primarily used in an ephemeral fashion.
        let mut maybe_result = Vec::with_capacity(s.len() + 1);
        maybe_result.extend(s.encode_wide());
        maybe_result.push(0);
        Ok(maybe_result)
    }
    inner(s.as_ref())
}

/// Returns a conventionally UTF-16 buffer without a NUL terminator.
pub(crate) fn to_u16s_without_nul(path: &Path) -> io::Result<Vec<u16>> {
    let mut path = to_u16s(path)?;
    path.pop();
    Ok(path)
}

pub(crate) fn time_as_u64(time: &FILETIME) -> u64 {
    (time.dwHighDateTime as u64) << 32 | time.dwLowDateTime as u64
}

pub(crate) fn intervals_to_system_time(
    intervals: u64,
) -> io::Result<SystemTime> {
    const INTERVALS_PER_SECOND: u64 = 10_000_000;
    const UNIX_EPOCH: u64 = 11_644_473_600 * INTERVALS_PER_SECOND;

    let offset = intervals.abs_diff(UNIX_EPOCH);
    let duration = Duration::new(
        offset / INTERVALS_PER_SECOND,
        (offset % INTERVALS_PER_SECOND) as u32 * 100,
    );
    let time = if intervals < UNIX_EPOCH {
        SystemTime::UNIX_EPOCH.checked_sub(duration)
    } else {
        SystemTime::UNIX_EPOCH.checked_add(duration)
    };
    time.ok_or_else(|| io::Error::other("timestamp out of range"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filetime_preserves_fractional_seconds() {
        let epoch = SystemTime::UNIX_EPOCH;
        let epoch_ticks = 116_444_736_000_000_000;
        let duration = Duration::new(1, 234_567_800);
        assert_eq!(intervals_to_system_time(epoch_ticks).unwrap(), epoch);
        assert_eq!(
            intervals_to_system_time(epoch_ticks + 12_345_678).unwrap(),
            epoch + duration,
        );
        assert_eq!(
            intervals_to_system_time(epoch_ticks - 12_345_678).unwrap(),
            epoch - duration,
        );
    }

    #[test]
    fn unicode_string_length_limit() {
        let max_units = usize::from(u16::MAX) / 2;
        let wide = vec![0; max_units + 1];
        let name = UnicodeStrRef::from_slice(&wide[..max_units]).unwrap();
        assert_eq!(name.s.Length, u16::MAX - 1);
        assert_eq!(name.s.MaximumLength, u16::MAX - 1);
        let name =
            UnicodeStrRef::from_slice_with_nul(&wide[..max_units]).unwrap();
        assert_eq!(name.s.Length, u16::MAX - 3);
        assert_eq!(name.s.MaximumLength, u16::MAX - 1);
        for result in [
            UnicodeStrRef::from_slice(&wide),
            UnicodeStrRef::from_slice_with_nul(&wide),
        ] {
            assert_eq!(
                result.err().unwrap().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }

    #[test]
    fn from_wide_into_lossless() {
        let cases: &[&[u16]] = &[
            &[],
            &[0x0061, 0x0062, 0x0063],
            &[0x00E9, 0x6C34, 0xD83D, 0xDE80],
            &[0xD800],
            &[0xDC00],
            &[0xD800, 0x0061, 0xDC00],
            &[0xD800, 0xD801, 0xDC01, 0xDC00],
            &[0xDC00, 0xD800, 0xDC00, 0xD800],
            &[0x0000, 0x0061, 0x0000],
        ];
        let mut dst = OsString::new();
        for &wide in cases {
            from_wide_into(wide, &mut dst);
            assert_eq!(dst, OsString::from_wide(wide));
            assert_eq!(dst.encode_wide().collect::<Vec<_>>(), wide);
        }
    }

    #[test]
    fn from_wide_into_reuses_allocation() {
        let mut dst = OsString::with_capacity(128);
        let capacity = dst.capacity();
        let allocation = dst.as_encoded_bytes().as_ptr();
        let cases: &[&[u16]] = &[
            &[0x0061, 0x0062, 0x0063],
            &[0x00E9, 0x6C34, 0xD83D, 0xDE80],
            &[0xD800, 0x0061, 0xDC00],
            &[],
            &[0x0061],
        ];
        for &wide in cases {
            from_wide_into(wide, &mut dst);
            assert_eq!(dst.capacity(), capacity);
            assert_eq!(dst.as_encoded_bytes().as_ptr(), allocation);
        }
    }
}
