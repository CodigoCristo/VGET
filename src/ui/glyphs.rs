//! Símbolos para la consola clásica de Windows.
//!
//! Su letra (Consolas) no trae todos los que usa vget y, a diferencia de las
//! terminales modernas, no los busca en otra: salen como "?" en un cuadro.
//! Ahí se cambian por parecidos que sí trae, con el cuadro ya dibujado. En
//! Linux, macOS y Windows Terminal no se toca nada.

use ratatui::buffer::Buffer;
use std::sync::OnceLock;

/// vget corre en la consola clásica de Windows.
pub fn classic_console() -> bool {
    static CLASSIC: OnceLock<bool> = OnceLock::new();
    *CLASSIC.get_or_init(|| {
        cfg!(windows)
            && ![
                "WT_SESSION",
                "TERM_PROGRAM",
                "WEZTERM_EXECUTABLE",
                "ALACRITTY_WINDOW_ID",
                "ConEmuPID",
            ]
            .iter()
            .any(|name| std::env::var_os(name).is_some())
    })
}

/// Cambia lo que Consolas no tiene. Todos ocupan una columna, como el original.
pub fn simplify(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        if let Some(plain) = plain(cell.symbol()) {
            cell.set_symbol(plain);
        }
    }
}

fn plain(symbol: &str) -> Option<&'static str> {
    Some(match symbol {
        // Animación de espera: un punto que late.
        "⠋" | "⠙" | "⠏" => "·",
        "⠹" | "⠸" | "⠧" | "⠇" => "•",
        "⠼" | "⠴" | "⠦" => "●",
        // Onda y mapa de la lista: solo hay medio bloque y bloque entero.
        "▁" | "▂" => "_",
        "▃" | "▅" => "▄",
        "▆" | "▇" => "█",
        "✓" => "√",
        "✕" => "×",
        "✦" => "♦",
        "◐" => "○",
        "⟳" => "»",
        // Los emojis de los títulos no se pueden mostrar.
        s if s.chars().next().is_some_and(crate::media::is_emoji) => " ",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    #[test]
    fn replaces_only_what_the_font_lacks() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 14, 1));
        buffer.set_string(0, 0, "✓ ⠋ ▂ ▄ → 🔥 Sí", ratatui::style::Style::new());
        simplify(&mut buffer);
        let text: String = buffer.content.iter().map(|c| c.symbol()).collect();
        assert_eq!(text, "√ · _ ▄ →    S");
    }
}
