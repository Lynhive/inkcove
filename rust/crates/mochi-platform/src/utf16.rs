//! NUL-terminated strings for Win32 APIs. Embedded NULs are preserved.
/// Encode Unicode text, appending exactly one terminating NUL.
pub fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Encode a Windows OS string without losing unpaired UTF-16 surrogates.
#[cfg(windows)]
pub fn os_wide_null(value: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    value
        .as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminator_keeps_supplementary_text_and_embedded_nuls() {
        assert_eq!(
            wide_null("墨😀\0x"),
            vec![0x58a8, 0xd83d, 0xde00, 0, 120, 0]
        );
        assert_eq!(wide_null(""), vec![0]);
    }

    #[cfg(windows)]
    #[test]
    fn os_strings_preserve_unpaired_surrogates() {
        use std::os::windows::ffi::OsStringExt;
        let value = std::ffi::OsString::from_wide(&[0xd800, 97]);
        assert_eq!(os_wide_null(value), vec![0xd800, 97, 0]);
    }
}
