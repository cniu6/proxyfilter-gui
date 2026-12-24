//! `FileDescription` from the version resource of an executable, in the
//! system's display language where the file carries it.
use std::ffi::c_void;
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VerQueryValueW, FILE_VER_GET_LOCALISED,
};

/// Version resources are a few KiB; anything far beyond that is not read.
const MAX_BLOCK: u32 = 1024 * 1024;

pub(super) fn description(path: &str) -> Option<String> {
    // A network share that has gone away would hold the window up.
    if path.starts_with(r"\\") {
        return None;
    }
    let file = wide(path);
    let mut unused = 0;
    let size =
        unsafe { GetFileVersionInfoSizeExW(FILE_VER_GET_LOCALISED, file.as_ptr(), &mut unused) };
    if size == 0 || size > MAX_BLOCK {
        return None;
    }
    let mut block = vec![0u8; size as usize];
    let read = unsafe {
        GetFileVersionInfoExW(
            FILE_VER_GET_LOCALISED,
            file.as_ptr(),
            0,
            size,
            block.as_mut_ptr().cast(),
        )
    };
    if read == 0 {
        return None;
    }
    // Pairs of language and code page; English stands in when none is listed.
    let listed: Vec<u16> = query(&block, r"\VarFileInfo\Translation", 1)
        .map(units)
        .unwrap_or_default();
    listed
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[language, page]| (language, page))
        .chain([(0x0409, 0x04b0), (0x0409, 0x04e4)])
        .find_map(|(language, page)| {
            let key = format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription");
            let text = units(query(&block, &key, 2)?);
            let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
            let text = String::from_utf16_lossy(&text[..end]);
            (!text.trim().is_empty()).then(|| text.trim().to_owned())
        })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn units(bytes: &[u8]) -> Vec<u16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect()
}

/// The value at `key`, as the part of `block` it occupies. `unit` is the size
/// of what the reported length counts: bytes, or UTF-16 units for a string.
fn query<'a>(block: &'a [u8], key: &str, unit: usize) -> Option<&'a [u8]> {
    let key = wide(key);
    let mut value: *mut c_void = std::ptr::null_mut();
    let mut length = 0u32;
    let found =
        unsafe { VerQueryValueW(block.as_ptr().cast(), key.as_ptr(), &mut value, &mut length) };
    if found == 0 || value.is_null() {
        return None;
    }
    let start = (value as usize).checked_sub(block.as_ptr() as usize)?;
    let end = start.checked_add((length as usize).checked_mul(unit)?)?;
    block.get(start..end.min(block.len()))
}
