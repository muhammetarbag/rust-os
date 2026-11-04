use crate::boot;

const BLOCK: usize = 512;

/// Limine'in yüklediği initrd.tar (ustar) içinde isimle dosya bulur.
pub fn find(name: &str) -> Option<&'static [u8]> {
    let tar = boot::initrd()?;
    let mut offset = 0;
    while offset + BLOCK <= tar.len() {
        let header = &tar[offset..offset + BLOCK];
        if header.iter().all(|&byte| byte == 0) {
            return None;
        }
        let entry_name = field_str(&header[0..100]);
        let size = parse_octal(&header[124..136])?;
        let kind = header[156];
        let data_start = offset + BLOCK;
        let data_end = data_start.checked_add(size)?;
        if data_end > tar.len() {
            return None;
        }
        let normalized = entry_name.trim_start_matches("./").trim_start_matches('/');
        if (kind == b'0' || kind == 0) && normalized == name {
            return Some(&tar[data_start..data_end]);
        }
        offset = data_start + size.div_ceil(BLOCK) * BLOCK;
    }
    None
}

fn field_str(field: &[u8]) -> &str {
    let end = field.iter().position(|&byte| byte == 0).unwrap_or(field.len());
    core::str::from_utf8(&field[..end]).unwrap_or("")
}

fn parse_octal(field: &[u8]) -> Option<usize> {
    let mut value = 0usize;
    for &byte in field {
        match byte {
            b'0'..=b'7' => value = value.checked_mul(8)?.checked_add((byte - b'0') as usize)?,
            0 | b' ' => break,
            _ => return None,
        }
    }
    Some(value)
}
