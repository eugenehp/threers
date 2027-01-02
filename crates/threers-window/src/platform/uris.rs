//! `text/uri-list`, which Linux desktops drop files as.

use std::path::PathBuf;

/// The files in a list of URIs; the rest, web addresses say, is left out.
pub(super) fn files(list: &[u8]) -> Vec<PathBuf> {
    list.split(|b| matches!(b, b'\r' | b'\n' | 0))
        .filter_map(|line| {
            let rest = line.strip_prefix(b"file://")?;
            // `file:///path`, or with the machine's name before the path.
            let path = &rest[rest.iter().position(|&b| b == b'/')?..];
            Some(path_of(unescape(path)))
        })
        .collect()
}

pub(super) fn unescape(s: &[u8]) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%'
            && let Some(&[a, b]) = s.get(i + 1..i + 3)
            && let (Some(a), Some(b)) = (hex(a), hex(b))
        {
            out.push(a << 4 | b);
            i += 3;
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    out
}

/// A name is bytes, not always UTF-8.
#[cfg(unix)]
fn path_of(bytes: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(bytes).into()
}
#[cfg(not(unix))]
fn path_of(bytes: Vec<u8>) -> PathBuf {
    String::from_utf8_lossy(&bytes).into_owned().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_list_is_its_files() {
        let list = b"# from a file manager\r\nfile:///tmp/a%20b.txt\r\n\
            file://host/home/%E6%97%A5.png\r\nhttps://threers.dev/x\r\nfile:///100%\r\n";
        assert_eq!(
            files(list),
            ["/tmp/a b.txt", "/home/日.png", "/100%"].map(PathBuf::from)
        );
    }
}
