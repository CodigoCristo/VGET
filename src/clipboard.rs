//! Portapapeles del sistema (X11, Wayland, macOS, Windows). Si no hay acceso
//! directo, se copia con la secuencia OSC 52, que entienden la mayoría de
//! terminales modernas (Kitty, WezTerm, Alacritty, Windows Terminal…).

use std::io::Write;
use std::sync::Mutex;

/// Se mantiene abierto: en Linux lo copiado vive mientras vget lo tenga.
static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut arboard::Clipboard) -> Option<T>) -> Option<T> {
    let mut slot = CLIPBOARD.lock().ok()?;
    if slot.is_none() {
        *slot = arboard::Clipboard::new().ok();
    }
    slot.as_mut().and_then(f)
}

pub fn copy(text: &str) {
    if with(|c| c.set_text(text.to_string()).ok()).is_some() {
        return;
    }
    let encoded = base64(text.as_bytes());
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]52;c;{encoded}\x07");
    let _ = out.flush();
}

pub fn paste() -> Option<String> {
    with(|c| c.get_text().ok())
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn encodes_base64() {
        assert_eq!(super::base64(b"hola"), "aG9sYQ==");
        assert_eq!(super::base64(b"vget"), "dmdldA==");
    }
}
