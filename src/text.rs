//! Campo de texto con cursor: moverse, borrar e insertar en cualquier lugar.
//!
//! Teclas: ←→ un carácter, Ctrl+←→ una palabra, Inicio/Fin, Retroceso y
//! Supr, Ctrl+W borra la palabra anterior, Ctrl+L o Ctrl+U limpia todo.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextInput {
    chars: Vec<char>,
    /// Posición del cursor, en caracteres (0 = antes del primero).
    cursor: usize,
}

impl TextInput {
    pub fn new(value: &str) -> Self {
        let chars: Vec<char> = value.chars().collect();
        Self {
            cursor: chars.len(),
            chars,
        }
    }

    pub fn value(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    #[cfg(test)]
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn clear(&mut self) {
        self.chars.clear();
        self.cursor = 0;
    }

    pub fn set(&mut self, value: &str) {
        *self = Self::new(value);
    }

    /// Inserta en el cursor (sin caracteres de control).
    pub fn insert_str(&mut self, text: &str) {
        for c in text.chars().filter(|c| !c.is_control()) {
            self.chars.insert(self.cursor, c);
            self.cursor += 1;
        }
    }

    fn word_left(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && !self.chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
        while i > 0 && self.chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
        i
    }

    fn word_right(&self) -> usize {
        let mut i = self.cursor;
        let n = self.chars.len();
        while i < n && !self.chars[i].is_alphanumeric() {
            i += 1;
        }
        while i < n && self.chars[i].is_alphanumeric() {
            i += 1;
        }
        i
    }

    /// Aplica una tecla de edición; `false` si no era una de ellas.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Left if ctrl => self.cursor = self.word_left(),
            KeyCode::Right if ctrl => self.cursor = self.word_right(),
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.chars.len()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.chars.len(),
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = self.chars.len(),
            KeyCode::Backspace if ctrl => {
                let start = self.word_left();
                self.chars.drain(start..self.cursor);
                self.cursor = start;
            }
            KeyCode::Char('w') if ctrl => {
                let start = self.word_left();
                self.chars.drain(start..self.cursor);
                self.cursor = start;
            }
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.chars.remove(self.cursor);
                }
            }
            KeyCode::Delete => {
                if self.cursor < self.chars.len() {
                    self.chars.remove(self.cursor);
                }
            }
            KeyCode::Char('l') | KeyCode::Char('u') if ctrl => self.clear(),
            KeyCode::Char(c) if !ctrl => self.insert_str(&c.to_string()),
            _ => return false,
        }
        true
    }

    /// Lo que se ve en `width` columnas y dónde va el cursor dentro de eso.
    /// Si no entra todo, la ventana sigue al cursor.
    pub fn view(&self, width: usize) -> (String, usize) {
        let width = width.max(1);
        if self.chars.len() < width {
            return (self.value(), self.cursor);
        }
        // Deja el cursor a la vista, con un poco de contexto a la derecha.
        let start = self
            .cursor
            .saturating_sub(width.saturating_sub(4))
            .min(self.chars.len() + 1 - width);
        let shown: String = self.chars[start..(start + width).min(self.chars.len())]
            .iter()
            .collect();
        (shown, self.cursor - start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(input: &mut TextInput, code: KeyCode, ctrl: bool) {
        let modifiers = if ctrl {
            KeyModifiers::CONTROL
        } else {
            KeyModifiers::NONE
        };
        input.handle_key(KeyEvent::new(code, modifiers));
    }

    #[test]
    fn edits_anywhere() {
        let mut input = TextInput::new("mundo");
        key(&mut input, KeyCode::Home, false);
        input.insert_str("Hola ");
        assert_eq!(input.value(), "Hola mundo");
        key(&mut input, KeyCode::End, false);
        key(&mut input, KeyCode::Left, true);
        assert_eq!(input.cursor(), 5);
        key(&mut input, KeyCode::Delete, false);
        assert_eq!(input.value(), "Hola undo");
        key(&mut input, KeyCode::Backspace, true);
        assert_eq!(input.value(), "undo");
        key(&mut input, KeyCode::Char('l'), true);
        assert!(input.is_empty());
    }

    #[test]
    fn window_follows_the_cursor() {
        let mut input = TextInput::new("abcdefghijklmnopqrstuvwxyz");
        // Con el cursor al final queda una columna libre para él.
        assert_eq!(input.view(10), ("rstuvwxyz".to_string(), 9));
        key(&mut input, KeyCode::Home, false);
        assert_eq!(input.view(10), ("abcdefghij".to_string(), 0));
    }
}
