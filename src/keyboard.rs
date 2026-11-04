use core::sync::atomic::{AtomicBool, Ordering};

const SCANCODE_LEFT_SHIFT: u8 = 0x2A;
const SCANCODE_RIGHT_SHIFT: u8 = 0x36;
const SCANCODE_CTRL: u8 = 0x1D;
const RELEASE: u8 = 0x80;
const EXTENDED_PREFIX: u8 = 0xE0;

static SHIFT: AtomicBool = AtomicBool::new(false);
static CTRL: AtomicBool = AtomicBool::new(false);
static EXTENDED: AtomicBool = AtomicBool::new(false);

// Scancode set 1, ABD (US) düzeni; indeks = tuş kodu. 0 = karakter üretmeyen tuş.
const NORMAL: [u8; 0x3A] = [
    0, 0x1B, b'1', b'2', b'3', b'4', b'5', b'6', b'7', b'8', b'9', b'0', b'-', b'=', 0x08, b'\t', //
    b'q', b'w', b'e', b'r', b't', b'y', b'u', b'i', b'o', b'p', b'[', b']', b'\n', 0, b'a', b's', //
    b'd', b'f', b'g', b'h', b'j', b'k', b'l', b';', b'\'', b'`', 0, b'\\', b'z', b'x', b'c', b'v', //
    b'b', b'n', b'm', b',', b'.', b'/', 0, b'*', 0, b' ',
];

const SHIFTED: [u8; 0x3A] = [
    0, 0x1B, b'!', b'@', b'#', b'$', b'%', b'^', b'&', b'*', b'(', b')', b'_', b'+', 0x08, b'\t', //
    b'Q', b'W', b'E', b'R', b'T', b'Y', b'U', b'I', b'O', b'P', b'{', b'}', b'\n', 0, b'A', b'S', //
    b'D', b'F', b'G', b'H', b'J', b'K', b'L', b':', b'"', b'~', 0, b'|', b'Z', b'X', b'C', b'V', //
    b'B', b'N', b'M', b'<', b'>', b'?', 0, b'*', 0, b' ',
];

/// Ham bir PS/2 tarama kodunu karaktere çevirir. Değiştirici tuşların durumunu izler;
/// Ctrl ile harf, ASCII kontrol karakteri verir (ör. Ctrl-D = 0x04).
pub fn translate(scancode: u8) -> Option<u8> {
    if scancode == EXTENDED_PREFIX {
        EXTENDED.store(true, Ordering::Relaxed);
        return None;
    }
    // Genişletilmiş tuşlar (ok tuşları vb.) şimdilik yok sayılır.
    if EXTENDED.swap(false, Ordering::Relaxed) {
        return None;
    }

    let released = scancode & RELEASE != 0;
    let code = scancode & !RELEASE;
    match code {
        SCANCODE_LEFT_SHIFT | SCANCODE_RIGHT_SHIFT => {
            SHIFT.store(!released, Ordering::Relaxed);
            return None;
        }
        SCANCODE_CTRL => {
            CTRL.store(!released, Ordering::Relaxed);
            return None;
        }
        _ => {}
    }
    if released {
        return None;
    }

    let table = if SHIFT.load(Ordering::Relaxed) { &SHIFTED } else { &NORMAL };
    let character = *table.get(code as usize)?;
    if character == 0 {
        return None;
    }
    if CTRL.load(Ordering::Relaxed) && character.is_ascii_alphabetic() {
        return Some(character.to_ascii_lowercase() & 0x1F);
    }
    Some(character)
}
