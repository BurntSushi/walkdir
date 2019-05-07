/// Provides a convenient `Debug` implementation for `&[u16]`.
///
/// This generally works best when the bytes are presumed to be mostly
/// UTF-16, but will work for anything. For any integers that aren't UTF-16,
/// they are emitted as Unicode escapes.
#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct U16s<T>(std::cell::RefCell<T>);

#[cfg(windows)]
impl<T> U16s<T> {
    pub(crate) fn new(t: T) -> U16s<T> {
        U16s(std::cell::RefCell::new(t))
    }
}

#[cfg(windows)]
impl<T: Iterator<Item = u16>> std::fmt::Display for U16s<T> {
    #[inline(never)]
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        use std::fmt::Write;

        for result in char::decode_utf16(&mut *self.0.borrow_mut()) {
            match result {
                Ok(ch) => f.write_char(ch)?,
                Err(err) => {
                    let bad = err.unpaired_surrogate();
                    write!(f, r"\u{{{:X}}}", bad)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
impl<T: Iterator<Item = u16>> core::fmt::Debug for U16s<T> {
    #[inline(never)]
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str("\"")?;
        core::fmt::Display::fmt(self, f)?;
        f.write_str("\"")?;
        Ok(())
    }
}
