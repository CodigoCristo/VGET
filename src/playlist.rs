//! Selector de videos de una lista de reproducción: qué videos trae, cuáles
//! se marcan, búsqueda, orden y el `--playlist-items` que sale de lo marcado.

use crate::i18n::{tf, tr};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;

use crate::media::format_duration;

/// Cuántos videos de una lista se leen al analizarla.
pub const LIMIT: usize = 200;

/// Un video de la lista, tal como lo da `yt-dlp --flat-playlist`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// Posición en la lista, desde 1 (lo que entiende `--playlist-items`).
    pub index: u64,
    pub title: String,
    pub duration: Option<f64>,
    pub views: Option<u64>,
    pub channel: Option<String>,
    /// Falso para videos privados o borrados: no se pueden bajar.
    pub available: bool,
}

impl Entry {
    pub fn duration_text(&self) -> String {
        self.duration.map(format_duration).unwrap_or_default()
    }

    pub fn views_text(&self) -> String {
        self.views.map(compact).unwrap_or_default()
    }
}

/// Lee los videos de la lista del JSON de yt-dlp.
pub fn entries(value: &Value) -> Vec<Entry> {
    let Some(list) = value.get("entries").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .enumerate()
        .map(|(i, e)| {
            let title = e
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .unwrap_or(tr("(sin título)"))
                .to_string();
            let hidden = matches!(
                e.get("availability").and_then(Value::as_str),
                Some("private" | "needs_auth" | "premium_only" | "subscriber_only")
            );
            let removed = title.starts_with('[')
                && title.ends_with(']')
                && ["private", "deleted", "unavailable"]
                    .iter()
                    .any(|w| title.to_lowercase().contains(w));
            Entry {
                index: e
                    .get("playlist_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(i as u64 + 1),
                duration: e
                    .get("duration")
                    .and_then(Value::as_f64)
                    .filter(|d| *d > 0.0),
                views: e.get("view_count").and_then(Value::as_u64),
                channel: ["channel", "uploader"]
                    .iter()
                    .find_map(|k| e.get(*k).and_then(Value::as_str))
                    .map(str::to_string),
                available: !hidden && !removed,
                title,
            }
        })
        .collect()
}

/// 1234 → "1.2 K", 2400000 → "2.4 M".
pub fn compact(n: u64) -> String {
    let n = n as f64;
    let (value, unit) = if n >= 1e9 {
        (n / 1e9, " B")
    } else if n >= 1e6 {
        (n / 1e6, " M")
    } else if n >= 1e3 {
        (n / 1e3, " K")
    } else {
        return format!("{n}");
    };
    let text = if value >= 100.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}").replace(".0", "")
    };
    format!("{text}{unit}")
}

/// Orden en que se muestran (no cambia el orden de descarga).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sort {
    #[default]
    List,
    Views,
    Longest,
    Shortest,
    Title,
}

impl Sort {
    const ALL: [Sort; 5] = [
        Sort::List,
        Sort::Views,
        Sort::Longest,
        Sort::Shortest,
        Sort::Title,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Sort::List => tr("como en la lista"),
            Sort::Views => tr("más vistos"),
            Sort::Longest => tr("más largos"),
            Sort::Shortest => tr("más cortos"),
            Sort::Title => tr("por título"),
        }
    }

    fn next(self) -> Sort {
        let i = Sort::ALL.iter().position(|s| *s == self).unwrap_or(0);
        Sort::ALL[(i + 1) % Sort::ALL.len()]
    }
}

/// Lo marcado de la lista. Vive en el formulario aunque el selector esté cerrado.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    pub entries: Vec<Entry>,
    pub marked: Vec<bool>,
    /// La lista tiene más videos de los que se leyeron.
    pub partial: bool,
}

impl Selection {
    /// Todos los disponibles marcados.
    pub fn new(entries: Vec<Entry>, partial: bool) -> Self {
        let marked = entries.iter().map(|e| e.available).collect();
        Self {
            entries,
            marked,
            partial,
        }
    }

    pub fn count(&self) -> usize {
        self.marked.iter().filter(|m| **m).count()
    }

    pub fn available(&self) -> usize {
        self.entries.iter().filter(|e| e.available).count()
    }

    /// Todos los videos que se pueden bajar están marcados.
    pub fn all(&self) -> bool {
        self.entries
            .iter()
            .zip(&self.marked)
            .all(|(e, m)| *m || !e.available)
    }

    /// Duración total de lo marcado (y si a alguno le falta el dato).
    pub fn duration(&self) -> (f64, bool) {
        let mut total = 0.0;
        let mut unknown = false;
        for (entry, _) in self.entries.iter().zip(&self.marked).filter(|(_, m)| **m) {
            match entry.duration {
                Some(d) => total += d,
                None => unknown = true,
            }
        }
        (total, unknown)
    }

    /// "12 de 24 videos · 47:10"
    pub fn summary(&self) -> String {
        let total = if self.partial {
            format!("{}+", self.entries.len())
        } else {
            self.entries.len().to_string()
        };
        let mut text = if self.all() && self.available() == self.entries.len() {
            tf!("Todos, {total} videos", total = total)
        } else {
            tf!("{0} de {total} videos", 0 = self.count(), total = total)
        };
        let (secs, unknown) = self.duration();
        if secs > 0.0 {
            text.push_str(&format!(
                " · {}{}",
                if unknown { tr("más de ") } else { "" },
                format_duration(secs)
            ));
        }
        text
    }

    /// Para `--playlist-items`: vacío baja la lista entera.
    pub fn spec(&self) -> String {
        if self.all() && self.available() == self.entries.len() {
            return String::new();
        }
        let indexes: Vec<u64> = self
            .entries
            .iter()
            .zip(&self.marked)
            .filter(|(_, m)| **m)
            .map(|(e, _)| e.index)
            .collect();
        let mut parts = ranges(&indexes);
        // Todo lo disponible marcado en una lista cortada: también lo que no se leyó.
        if self.partial && self.all() {
            if let Some(last) = self.entries.last() {
                parts.push(format!("{}:", last.index + 1));
            }
        }
        parts.join(",")
    }
}

/// [1,2,3,5,7,8] → ["1:3", "5", "7:8"]
fn ranges(indexes: &[u64]) -> Vec<String> {
    let mut parts = Vec::new();
    let mut i = 0;
    while i < indexes.len() {
        let start = indexes[i];
        let mut end = start;
        while i + 1 < indexes.len() && indexes[i + 1] == end + 1 {
            i += 1;
            end = indexes[i];
        }
        parts.push(if start == end {
            start.to_string()
        } else {
            format!("{start}:{end}")
        });
        i += 1;
    }
    parts
}

/// Qué hacer después de una tecla en el selector.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Stay,
    /// Cerrar guardando lo marcado.
    Done,
    /// Cerrar y volver a como estaba al abrir.
    Cancel,
}

/// El selector abierto.
#[derive(Clone, Debug, Default)]
pub struct Picker {
    /// Posición en la vista (después de filtrar y ordenar).
    pub cursor: usize,
    pub filter: String,
    /// Escribiendo en la búsqueda.
    pub searching: bool,
    pub sort: Sort,
    /// Lo marcado al abrir, para Esc.
    pub backup: Vec<bool>,
}

impl Picker {
    pub fn open(selection: &Selection) -> Self {
        Self {
            backup: selection.marked.clone(),
            ..Default::default()
        }
    }

    /// Posiciones en `entries`, filtradas y ordenadas.
    pub fn view(&self, selection: &Selection) -> Vec<usize> {
        let words: Vec<String> = self
            .filter
            .to_lowercase()
            .split_whitespace()
            .map(String::from)
            .collect();
        let mut view: Vec<usize> = selection
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                let haystack = format!(
                    "{} {} {}",
                    e.index,
                    e.title.to_lowercase(),
                    e.channel.as_deref().unwrap_or("").to_lowercase()
                );
                words.iter().all(|w| haystack.contains(w.as_str()))
            })
            .map(|(i, _)| i)
            .collect();
        let entries = &selection.entries;
        match self.sort {
            Sort::List => {}
            Sort::Views => view.sort_by_key(|i| std::cmp::Reverse(entries[*i].views)),
            Sort::Longest => view.sort_by(|a, b| {
                entries[*b]
                    .duration
                    .unwrap_or(0.0)
                    .total_cmp(&entries[*a].duration.unwrap_or(0.0))
            }),
            Sort::Shortest => view.sort_by(|a, b| {
                entries[*a]
                    .duration
                    .unwrap_or(f64::MAX)
                    .total_cmp(&entries[*b].duration.unwrap_or(f64::MAX))
            }),
            Sort::Title => {
                view.sort_by_key(|i| entries[*i].title.to_lowercase());
            }
        }
        view
    }

    pub fn on_key(&mut self, key: KeyEvent, selection: &mut Selection) -> Outcome {
        let view = self.view(selection);
        let count = view.len();
        let last = count.saturating_sub(1);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        // Escribiendo en la búsqueda: las letras van al filtro.
        if self.searching {
            match key.code {
                KeyCode::Esc => {
                    self.searching = false;
                    self.filter.clear();
                    self.cursor = 0;
                }
                KeyCode::Enter => self.searching = false,
                KeyCode::Backspace => {
                    self.filter.pop();
                    self.cursor = 0;
                }
                KeyCode::Up => self.cursor = self.cursor.saturating_sub(1),
                KeyCode::Down => self.cursor = (self.cursor + 1).min(last),
                KeyCode::Char(c) if !ctrl => {
                    self.filter.push(c);
                    self.cursor = 0;
                }
                _ => {}
            }
            return Outcome::Stay;
        }

        let toggle_at = |selection: &mut Selection, pos: usize, on: Option<bool>| {
            if let Some(&i) = view.get(pos) {
                if selection.entries[i].available {
                    selection.marked[i] = on.unwrap_or(!selection.marked[i]);
                }
            }
        };
        match key.code {
            KeyCode::Esc => {
                selection.marked = self.backup.clone();
                return Outcome::Cancel;
            }
            KeyCode::Enter => return Outcome::Done,
            // Shift+↑↓ marca mientras se mueve, para elegir un tramo.
            KeyCode::Up | KeyCode::Char('k') | KeyCode::Char('K') => {
                if shift {
                    toggle_at(selection, self.cursor, Some(true));
                }
                self.cursor = self.cursor.saturating_sub(1);
                if shift {
                    toggle_at(selection, self.cursor, Some(true));
                }
            }
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Char('J') | KeyCode::Tab => {
                if shift {
                    toggle_at(selection, self.cursor, Some(true));
                }
                self.cursor = (self.cursor + 1).min(last);
                if shift {
                    toggle_at(selection, self.cursor, Some(true));
                }
            }
            KeyCode::PageUp => self.cursor = self.cursor.saturating_sub(10),
            KeyCode::PageDown => self.cursor = (self.cursor + 10).min(last),
            KeyCode::Home | KeyCode::Char('g') => self.cursor = 0,
            KeyCode::End | KeyCode::Char('G') => self.cursor = last,
            // Espacio marca y baja, para ir marcando de corrido.
            KeyCode::Char(' ') => {
                toggle_at(selection, self.cursor, None);
                self.cursor = (self.cursor + 1).min(last);
            }
            KeyCode::Char('a') => view.iter().for_each(|&i| {
                selection.marked[i] = selection.entries[i].available;
            }),
            KeyCode::Char('n') => view.iter().for_each(|&i| selection.marked[i] = false),
            KeyCode::Char('i') => view.iter().for_each(|&i| {
                if selection.entries[i].available {
                    selection.marked[i] = !selection.marked[i];
                }
            }),
            KeyCode::Char('s') => {
                // Al ordenar, el cursor sigue en el mismo video.
                let current = view.get(self.cursor).copied();
                self.sort = self.sort.next();
                let view = self.view(selection);
                self.cursor = current
                    .and_then(|c| view.iter().position(|i| *i == c))
                    .unwrap_or(0);
            }
            KeyCode::Char('/') => self.searching = true,
            _ => {}
        }
        Outcome::Stay
    }

    /// Clic en una fila de la vista: la marca o desmarca.
    pub fn click(&mut self, pos: usize, selection: &mut Selection) {
        self.cursor = pos;
        if let Some(&i) = self.view(selection).get(pos) {
            if selection.entries[i].available {
                selection.marked[i] = !selection.marked[i];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(index: u64, title: &str, secs: f64, views: u64) -> Entry {
        Entry {
            index,
            title: title.into(),
            duration: Some(secs),
            views: Some(views),
            channel: None,
            available: true,
        }
    }

    fn selection() -> Selection {
        let mut entries: Vec<Entry> = (1..=8)
            .map(|i| entry(i, &format!("Video {i}"), 60.0 * i as f64, 100 * i))
            .collect();
        entries[5].title = "[Private video]".into();
        entries[5].available = false;
        Selection::new(entries, false)
    }

    fn press(picker: &mut Picker, s: &mut Selection, code: KeyCode) -> Outcome {
        picker.on_key(KeyEvent::from(code), s)
    }

    #[test]
    fn reads_flat_entries() {
        let json: Value = serde_json::from_str(
            r#"{"entries":[
                {"title":"Uno","duration":59,"view_count":1300000},
                {"title":"[Deleted video]"},
                {"title":"Tres","availability":"private"}]}"#,
        )
        .unwrap();
        let list = entries(&json);
        assert_eq!(list.len(), 3);
        assert_eq!((list[0].index, list[0].views_text()), (1, "1.3 M".into()));
        assert!(list[0].available && !list[1].available && !list[2].available);
    }

    #[test]
    fn compact_numbers() {
        assert_eq!(compact(950), "950");
        assert_eq!(compact(4500), "4.5 K");
        assert_eq!(compact(2_000_000), "2 M");
        assert_eq!(compact(179_000), "179 K");
    }

    #[test]
    fn unavailable_start_unmarked_and_spec_skips_them() {
        let s = selection();
        assert_eq!(s.count(), 7);
        assert!(s.all());
        assert_eq!(s.spec(), "1:5,7:8");
    }

    #[test]
    fn full_list_downloads_everything() {
        let mut s = selection();
        s.entries[5].available = true;
        s.marked[5] = true;
        assert_eq!(s.spec(), "");
        assert_eq!(s.summary(), "Todos, 8 videos · 36:00");
    }

    #[test]
    fn partial_list_keeps_the_rest() {
        let mut s = selection();
        s.partial = true;
        assert_eq!(s.spec(), "1:5,7:8,9:");
        s.marked[0] = false;
        assert_eq!(s.spec(), "2:5,7:8");
    }

    #[test]
    fn keys_mark_search_and_sort() {
        let mut s = selection();
        let mut p = Picker::open(&s);
        press(&mut p, &mut s, KeyCode::Char('n'));
        assert_eq!(s.count(), 0);
        press(&mut p, &mut s, KeyCode::Char(' ')); // marca el 1 y baja
        assert_eq!((s.count(), p.cursor), (1, 1));
        p.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT), &mut s);
        assert_eq!(s.spec(), "1:3");

        press(&mut p, &mut s, KeyCode::Char('/'));
        for c in "video 7".chars() {
            press(&mut p, &mut s, KeyCode::Char(c));
        }
        assert_eq!(p.view(&s), vec![6]);
        press(&mut p, &mut s, KeyCode::Enter);
        press(&mut p, &mut s, KeyCode::Char('a'));
        assert_eq!(s.spec(), "1:3,7");

        press(&mut p, &mut s, KeyCode::Char('/'));
        press(&mut p, &mut s, KeyCode::Esc);
        press(&mut p, &mut s, KeyCode::Char('s')); // más vistos
        assert_eq!(p.view(&s)[0], 7);
        assert_eq!(press(&mut p, &mut s, KeyCode::Esc), Outcome::Cancel);
        assert_eq!(s.count(), 7, "Esc vuelve a como estaba");
    }

    #[test]
    fn private_videos_cannot_be_marked() {
        let mut s = selection();
        let mut p = Picker::open(&s);
        p.click(5, &mut s);
        assert!(!s.marked[5]);
        press(&mut p, &mut s, KeyCode::Char('i'));
        assert_eq!(s.count(), 0);
        assert!(!s.marked[5]);
    }
}
