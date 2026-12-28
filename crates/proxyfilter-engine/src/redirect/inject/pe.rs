//! Find one export of a DLL file on disk. A 64-bit process cannot ask the
//! loader where `LoadLibraryW` is in a 32-bit one, so the address is the
//! module's base there plus the offset read from the file.

/// PE machine values.
pub(crate) const X86: u16 = 0x014c;
pub(crate) const X64: u16 = 0x8664;

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// The offset from the module's base of the exported `name`, when `data` is a
/// DLL for `machine`.
pub(crate) fn export_rva(data: &[u8], machine: u16, name: &str) -> Option<u32> {
    let pe = u32_at(data, 0x3c)? as usize;
    if data.get(pe..pe + 4)? != b"PE\0\0" || u16_at(data, pe + 4)? != machine {
        return None;
    }
    let sections = usize::from(u16_at(data, pe + 6)?);
    let optional_len = usize::from(u16_at(data, pe + 20)?);
    let optional = pe + 24;
    let directories = match u16_at(data, optional)? {
        0x10b => optional + 96,
        0x20b => optional + 112,
        _ => return None,
    };
    let (export_start, export_len) = (u32_at(data, directories)?, u32_at(data, directories + 4)?);
    let table = optional + optional_len;
    let offset = |rva: u32| -> Option<usize> {
        (0..sections).find_map(|i| {
            let header = table + i * 40;
            let size = u32_at(data, header + 16)?;
            let start = u32_at(data, header + 12)?;
            let raw = u32_at(data, header + 20)?;
            (rva >= start && rva - start < size).then(|| (raw + (rva - start)) as usize)
        })
    };
    let directory = offset(export_start)?;
    let names = u32_at(data, directory + 24)? as usize;
    let functions = offset(u32_at(data, directory + 28)?)?;
    let name_table = offset(u32_at(data, directory + 32)?)?;
    let ordinals = offset(u32_at(data, directory + 36)?)?;
    let found = (0..names.min(100_000)).find(|i| {
        u32_at(data, name_table + i * 4)
            .and_then(offset)
            .and_then(|at| data.get(at..at + name.len() + 1))
            .is_some_and(|s| &s[..name.len()] == name.as_bytes() && s[name.len()] == 0)
    })?;
    let ordinal = usize::from(u16_at(data, ordinals + found * 2)?);
    let rva = u32_at(data, functions + ordinal * 4)?;
    // An address inside the export directory forwards to another DLL.
    (rva < export_start || rva - export_start >= export_len).then_some(rva)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A DLL with one section holding one export named `Go`.
    fn image(machine: u16) -> Vec<u8> {
        let mut data = vec![0u8; 0x600];
        let mut put = |at: usize, bytes: &[u8]| data[at..at + bytes.len()].copy_from_slice(bytes);
        put(0x3c, &0x80u32.to_le_bytes());
        put(0x80, b"PE\0\0");
        put(0x84, &machine.to_le_bytes());
        put(0x86, &1u16.to_le_bytes());
        put(0x94, &0xf0u16.to_le_bytes());
        put(0x98, &0x20bu16.to_le_bytes());
        put(0x98 + 112, &0x1000u32.to_le_bytes());
        put(0x98 + 116, &0x100u32.to_le_bytes());
        let header = 0x98 + 0xf0;
        put(header + 12, &0x1000u32.to_le_bytes());
        put(header + 16, &0x200u32.to_le_bytes());
        put(header + 20, &0x400u32.to_le_bytes());
        // Export directory at file 0x400: one name, functions, names, ordinals.
        put(0x400 + 24, &1u32.to_le_bytes());
        put(0x400 + 28, &0x1040u32.to_le_bytes());
        put(0x400 + 32, &0x1050u32.to_le_bytes());
        put(0x400 + 36, &0x1060u32.to_le_bytes());
        put(0x440, &0x5000u32.to_le_bytes());
        put(0x450, &0x1070u32.to_le_bytes());
        put(0x470, b"Go\0");
        data
    }

    #[test]
    fn reads_an_export_only_from_a_matching_machine() {
        assert_eq!(export_rva(&image(X64), X64, "Go"), Some(0x5000));
        assert_eq!(export_rva(&image(X64), X86, "Go"), None);
        assert_eq!(export_rva(&image(X64), X64, "G"), None);
        assert_eq!(export_rva(&image(X64)[..0x440], X64, "Go"), None);
    }
}
