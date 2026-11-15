//! Copy and Cut put real files on the Windows clipboard (`CF_HDROP` plus "Preferred DropEffect"),
//! so they paste into Explorer and back. The encoding is pure and tested; the clipboard calls
//! themselves are not exercised by the tests (they would overwrite the user's clipboard).

use std::path::PathBuf;

use windows::Win32::{
    Foundation::{HANDLE, HGLOBAL},
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData},
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
    },
};
use windows::core::w;

const CF_HDROP: u32 = 15;
const DROPEFFECT_COPY: u32 = 1;
const DROPEFFECT_MOVE: u32 = 2;
const HEADER: usize = 20; // sizeof(DROPFILES)

/// A `DROPFILES` block: header, then each path as UTF-16 ending in NUL, then one more NUL.
pub fn encode_drop(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = vec![0u8; HEADER];
    out[0..4].copy_from_slice(&(HEADER as u32).to_le_bytes()); // pFiles: where the names start
    out[16..20].copy_from_slice(&1u32.to_le_bytes()); // fWide
    for path in paths {
        for unit in path.as_os_str().to_string_lossy().encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&[0, 0]);
    }
    out.extend_from_slice(&[0, 0]);
    out
}

pub fn decode_drop(bytes: &[u8]) -> Vec<PathBuf> {
    if bytes.len() < HEADER {
        return Vec::new();
    }
    let start = u32::from_le_bytes(bytes[0..4].try_into().expect("four bytes")) as usize;
    let wide = u32::from_le_bytes(bytes[16..20].try_into().expect("four bytes")) != 0;
    let Some(body) = bytes.get(start..) else { return Vec::new() };
    if !wide {
        return body.split(|b| *b == 0).take_while(|name| !name.is_empty()).map(|name| PathBuf::from(String::from_utf8_lossy(name).into_owned())).collect();
    }
    let units: Vec<u16> = body.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
    units.split(|unit| *unit == 0).take_while(|name| !name.is_empty()).map(|name| PathBuf::from(String::from_utf16_lossy(name))).collect()
}

unsafe fn put(format: u32, bytes: &[u8]) -> Result<(), String> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(|error| error.message())?;
        let target = GlobalLock(memory) as *mut u8;
        if target.is_null() {
            return Err("could not lock clipboard memory".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
        let _ = GlobalUnlock(memory);
        // The clipboard owns the memory after a successful SetClipboardData.
        SetClipboardData(format, Some(HANDLE(memory.0))).map(|_| ()).map_err(|error| error.message())
    }
}

/// Put `paths` on the clipboard as files to copy, or (`cut`) to move when pasted.
pub fn set_files(paths: &[PathBuf], cut: bool) -> Result<(), String> {
    unsafe {
        OpenClipboard(None).map_err(|error| error.message())?;
        let result = (|| {
            EmptyClipboard().map_err(|error| error.message())?;
            put(CF_HDROP, &encode_drop(paths))?;
            let effect = RegisterClipboardFormatW(w!("Preferred DropEffect"));
            put(effect, &(if cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY }).to_le_bytes())
        })();
        let _ = CloseClipboard();
        result
    }
}

/// The files on the clipboard and whether they were cut, or `None` when it holds no files.
pub fn get_files() -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        OpenClipboard(None).ok()?;
        let read = |format: u32| -> Option<Vec<u8>> {
            let handle = GetClipboardData(format).ok()?;
            let memory = HGLOBAL(handle.0);
            let size = GlobalSize(memory);
            let source = GlobalLock(memory) as *const u8;
            if source.is_null() || size == 0 {
                return None;
            }
            let bytes = std::slice::from_raw_parts(source, size).to_vec();
            let _ = GlobalUnlock(memory);
            Some(bytes)
        };
        let files = read(CF_HDROP).map(|bytes| decode_drop(&bytes));
        let effect = RegisterClipboardFormatW(w!("Preferred DropEffect"));
        let cut = read(effect).is_some_and(|bytes| bytes.len() >= 4 && u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) & DROPEFFECT_MOVE != 0);
        let _ = CloseClipboard();
        files.filter(|files| !files.is_empty()).map(|files| (files, cut))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_list_survives_the_clipboard_encoding() {
        let paths = vec![PathBuf::from(r"C:\Users\me\a b.txt"), PathBuf::from(r"D:\Фото\снимок.png")];
        let bytes = encode_drop(&paths);
        assert_eq!(&bytes[0..4], &20u32.to_le_bytes());
        assert_eq!(&bytes[bytes.len() - 4..], &[0, 0, 0, 0], "the list ends with a double NUL");
        assert_eq!(decode_drop(&bytes), paths);
    }

    #[test]
    fn ansi_lists_and_garbage_decode_safely() {
        let mut ansi = vec![0u8; HEADER];
        ansi[0] = HEADER as u8;
        ansi.extend_from_slice(b"C:\\one.txt\0C:\\two.txt\0\0");
        assert_eq!(decode_drop(&ansi), [PathBuf::from(r"C:\one.txt"), PathBuf::from(r"C:\two.txt")]);
        assert!(decode_drop(&[1, 2, 3]).is_empty());
        let mut far = vec![0u8; HEADER];
        far[0] = 200; // points past the end
        assert!(decode_drop(&far).is_empty());
    }
}
