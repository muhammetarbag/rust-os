use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::boot;

const BLOCK: usize = 512;

pub struct TarEntry {
    pub name: String,
    pub data: &'static [u8],
    pub is_dir: bool,
}

/// Limine'in yüklediği initrd.tar (ustar) içindeki dosya ve dizin girişlerini listeler.
pub fn entries() -> Vec<TarEntry> {
    let mut entries = Vec::new();
    let Some(tar) = boot::initrd() else {
        return entries;
    };
    let mut offset = 0;
    while offset + BLOCK <= tar.len() {
        let header = &tar[offset..offset + BLOCK];
        if header.iter().all(|&byte| byte == 0) {
            break;
        }
        let Some(size) = parse_octal(&header[124..136]) else {
            break;
        };
        let kind = header[156];
        let data_start = offset + BLOCK;
        let Some(data_end) = data_start.checked_add(size).filter(|&end| end <= tar.len()) else {
            break;
        };
        let name = field_str(&header[0..100]).trim_start_matches("./").trim_start_matches('/');
        let is_regular = kind == b'0' || kind == 0;
        if (is_regular || kind == b'5') && !name.is_empty() {
            entries.push(TarEntry {
                name: name.to_string(),
                data: &tar[data_start..data_end],
                is_dir: kind == b'5',
            });
        }
        offset = data_start + size.div_ceil(BLOCK) * BLOCK;
    }
    entries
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
