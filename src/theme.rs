use ratatui::style::Color;

/// Todo el diseño es en escala de grises: 0 = negro, 255 = blanco.
pub const fn gray(v: u8) -> Color {
    Color::Rgb(v, v, v)
}

pub const BG: Color = gray(8);
pub const KEY_BG: Color = gray(45);
pub const BORDER: Color = gray(70);

pub const WHITE: Color = gray(245);
pub const TEXT: Color = gray(180);
pub const MUTED: Color = gray(115);
