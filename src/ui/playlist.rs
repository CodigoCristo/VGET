//! Selector de videos de una lista: tabla con casillas, búsqueda, orden y un
//! mapa de la lista que muestra de un vistazo qué partes se van a bajar.

use crate::i18n::{tf, tr};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::options::popup;
use crate::app::{App, Hit};
use crate::form::Form;
use crate::media::format_duration;
use crate::playlist::{Picker, Selection, Sort};
use crate::theme::*;

const ROW_BG: Color = gray(30);
const DURATION_W: usize = 9;
const VIEWS_W: usize = 9;

pub fn draw(frame: &mut Frame, screen: Rect, app: &App, form: &Form) {
    let Some(picker) = form.picker.as_ref() else {
        return;
    };
    let list = &form.list;
    let view = picker.view(list);

    let width = screen.width.saturating_sub(4).min(124);
    let height = (list.entries.len() as u16 + 8).clamp(12, screen.height.saturating_sub(4));
    draw_keys(frame, screen, picker);
    let right = tf!(" {0} de {1} ", 0 = list.count(), 1 = list.entries.len());
    let inner = popup(frame, screen, width, height, &form.title, right);
    app.hit(
        Rect::new(inner.x - 1, inner.y - 1, inner.width + 2, inner.height + 2),
        Hit::Popup,
    );
    if inner.height < 6 || inner.width < 30 {
        return;
    }
    let w = usize::from(inner.width);
    let mut y = inner.y;

    draw_search(frame, Rect::new(inner.x, y, inner.width, 1), picker);
    y += 1;
    draw_map(
        frame,
        Rect::new(inner.x + 1, y, inner.width - 2, 1),
        list,
        &view,
        picker,
    );
    y += 2;

    // Encabezado de la tabla.
    let digits = list
        .entries
        .last()
        .map_or(1, |e| e.index.to_string().len())
        .max(1);
    // Una columna libre a la derecha para la barra de desplazamiento.
    let title_w = w.saturating_sub(digits + DURATION_W + VIEWS_W + 10);
    let header = format!(
        "       {:>digits$}  {}{:>DURATION_W$}{:>VIEWS_W$}",
        "#",
        fit(tr("Título"), title_w),
        tr("Duración"),
        tr("Vistas"),
    );
    frame.render_widget(
        Paragraph::new(header.fg(MUTED)),
        Rect::new(inner.x, y, inner.width, 1),
    );
    y += 1;

    let footer_y = inner.bottom() - 1;
    let rows = usize::from(footer_y.saturating_sub(y + 1));
    if view.is_empty() {
        frame.render_widget(
            Paragraph::new(tr("   Ningún video coincide con la búsqueda").fg(MUTED)),
            Rect::new(inner.x, y, inner.width, 1),
        );
    }
    let cursor = picker.cursor.min(view.len().saturating_sub(1));
    // El cursor queda a unas filas del borde mientras se pueda.
    let offset = cursor
        .saturating_sub(rows.saturating_sub(3))
        .min(view.len().saturating_sub(rows));
    for (pos, &i) in view.iter().enumerate().skip(offset).take(rows) {
        let row = Rect::new(inner.x, y + (pos - offset) as u16, inner.width, 1);
        app.hit(row, Hit::Option(pos));
        let entry = &list.entries[i];
        let marked = list.marked[i];
        let on = pos == cursor;
        if on {
            frame.buffer_mut().set_style(row, Style::new().bg(ROW_BG));
        }
        let (mark, mark_color) = match (entry.available, marked) {
            (false, _) => (" ─── ", BORDER),
            (true, true) => (" [x] ", WHITE),
            (true, false) => (" [ ] ", MUTED),
        };
        let pointer = if on { "▸" } else { " " };
        let title_color = match (entry.available, marked, on) {
            (false, _, _) => BORDER,
            (_, _, true) => WHITE,
            (_, true, _) => TEXT,
            (_, false, _) => MUTED,
        };
        let title = if entry.available {
            entry.title.clone()
        } else {
            tf!("{0} · no disponible", 0 = entry.title)
        };
        let mut title_span = Span::from(fit(&title, title_w)).fg(title_color);
        if on {
            title_span = title_span.bold();
        }
        let line = Line::from(vec![
            pointer.fg(WHITE),
            mark.fg(mark_color),
            format!("{:>digits$}  ", entry.index).fg(MUTED),
            title_span,
            format!("{:>DURATION_W$}", entry.duration_text()).fg(TEXT),
            format!("{:>VIEWS_W$}", entry.views_text()).fg(MUTED),
        ]);
        frame.render_widget(Paragraph::new(line), row);
    }
    // Barra de desplazamiento a la derecha si no entra todo.
    if view.len() > rows && rows > 0 {
        let x = inner.right() - 1;
        let size = (rows * rows / view.len()).max(1);
        let start = (offset * rows) / view.len();
        for r in 0..rows {
            let c = if (start..start + size).contains(&r) {
                "┃"
            } else {
                "│"
            };
            let color = if c == "┃" { gray(150) } else { gray(45) };
            frame.render_widget(
                Paragraph::new(c.fg(color)),
                Rect::new(x, y + r as u16, 1, 1),
            );
        }
    }

    draw_footer(
        frame,
        Rect::new(inner.x, footer_y, inner.width, 1),
        list,
        picker,
        view.len(),
    );
}

/// Teclas del selector en la última línea de la pantalla, debajo de la ventana.
fn draw_keys(frame: &mut Frame, screen: Rect, picker: &Picker) {
    let keys: &[(&str, &str)] = if picker.searching {
        &[
            ("Enter", tr("listo")),
            ("Esc", tr("borrar búsqueda")),
            ("↑↓", tr("mover")),
        ]
    } else {
        &[
            (tr("Espacio"), tr("marcar")),
            ("Enter", tr("listo")),
            ("Esc", tr("deshacer")),
            ("/", tr("buscar")),
            ("a", tr("todos")),
            ("n", tr("ninguno")),
            ("i", tr("invertir")),
            ("s", tr("ordenar")),
            ("Shift+↑↓", tr("marcar tramo")),
        ]
    };
    let area = Rect::new(screen.x, screen.bottom().saturating_sub(1), screen.width, 1);
    frame.render_widget(ratatui::widgets::Clear, area);
    frame.render_widget(
        Paragraph::new(super::key_line(keys, area.width.saturating_sub(2))).centered(),
        area,
    );
}

/// "Buscar: …" a la izquierda y el orden a la derecha.
fn draw_search(frame: &mut Frame, area: Rect, picker: &Picker) {
    let mut spans = vec![tr(" Buscar: ").fg(MUTED)];
    if picker.filter.is_empty() && !picker.searching {
        spans.push(tr("presiona / para buscar por título, canal o número").fg(BORDER));
    } else {
        spans.push(picker.filter.clone().fg(WHITE));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
    let sort = tf!("Orden: {0} ", 0 = picker.sort.label());
    let color = if picker.sort == Sort::List {
        MUTED
    } else {
        WHITE
    };
    frame.render_widget(Paragraph::new(sort.fg(color)).right_aligned(), area);
    if picker.searching {
        let x = area.x + 9 + picker.filter.width() as u16;
        frame.set_cursor_position(Position::new(x.min(area.right() - 1), area.y));
    }
}

/// Mapa de toda la lista en una línea: blanco lo marcado, gris lo que no,
/// y la posición del cursor resaltada. Se ve de un vistazo qué tramos bajan.
fn draw_map(frame: &mut Frame, area: Rect, list: &Selection, view: &[usize], picker: &Picker) {
    let n = list.entries.len();
    let cells = usize::from(area.width);
    if n == 0 || cells == 0 {
        return;
    }
    let current = view.get(picker.cursor).copied();
    let used = cells;
    let spans: Vec<Span> = (0..used)
        .map(|c| {
            let from = c * n / used;
            let to = ((c + 1) * n / used).max(from + 1).min(n);
            let range = from..to;
            let marked = range.clone().filter(|i| list.marked[*i]).count();
            let available = range.clone().filter(|i| list.entries[*i].available).count();
            let here = current.is_some_and(|i| range.contains(&i));
            let (glyph, color) = if available == 0 {
                ("·", BORDER)
            } else if marked == 0 {
                ("▁", gray(60))
            } else if marked * 2 < available {
                ("▄", gray(150))
            } else {
                ("█", gray(215))
            };
            let span = Span::from(glyph).fg(if here { WHITE } else { color });
            if here {
                span.bg(gray(90))
            } else {
                span
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_footer(frame: &mut Frame, area: Rect, list: &Selection, picker: &Picker, shown: usize) {
    let (secs, unknown) = list.duration();
    let mut parts = vec![tf!("{0} marcados", 0 = list.count())];
    if secs > 0.0 {
        parts.push(tf!(
            "{0}{1} en total",
            0 = if unknown { tr("más de ") } else { "" },
            1 = format_duration(secs)
        ));
    }
    let hidden = list.entries.len() - list.available();
    if hidden > 0 {
        parts.push(tf!("{hidden} no disponibles", hidden = hidden));
    }
    if !picker.filter.is_empty() {
        parts.push(tf!("{shown} coinciden", shown = shown));
    }
    if list.partial {
        parts.push(tf!("primeros {0} de la lista", 0 = list.entries.len()));
    }
    frame.render_widget(
        Paragraph::new(format!(" {}", parts.join(" · ")).fg(TEXT)),
        area,
    );
}

/// Corta o rellena el texto a `width` columnas de pantalla (los caracteres
/// chinos, coreanos y los emojis ocupan dos).
fn fit(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    if text.width() > width {
        for c in text.chars() {
            let cw = c.width().unwrap_or(0);
            if used + cw + 1 > width {
                break;
            }
            out.push(c);
            used += cw;
        }
        out.push('…');
        used += 1;
    } else {
        out.push_str(text);
        used = text.width();
    }
    out.push_str(&" ".repeat(width.saturating_sub(used)));
    out
}

#[cfg(test)]
mod tests {
    use super::fit;
    use crate::app::{App, Screen};
    use crate::form::{Field, Form};
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    use ratatui::Terminal;
    use unicode_width::UnicodeWidthStr;

    fn screen_text(terminal: &Terminal<TestBackend>) -> String {
        let buffer = terminal.backend().buffer();
        let width = usize::from(buffer.area.width);
        let mut out = String::new();
        for (i, cell) in buffer.content.iter().enumerate() {
            out.push_str(cell.symbol());
            if (i + 1) % width == 0 {
                out.push('\n');
            }
        }
        out
    }

    /// Dibuja el selector abierto. Con VGET_PLAYLIST_JSON usa una lista real
    /// (salida de `yt-dlp --flat-playlist --dump-single-json`); se ve con --nocapture.
    #[test]
    fn draws_the_picker() {
        let json = std::env::var("VGET_PLAYLIST_JSON")
            .ok()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_else(|| {
                r#"{"title":"Worlds","entries":[
                {"title":"Sacrifice ft. G.E.M. (鄧紫棋) (Official Music Video)","duration":251,"view_count":4100000},
                {"title":"GODS ft. NewJeans (뉴진스) (Official Music Video)","duration":255,"view_count":290000000},
                {"title":"[Private video]"}]}"#
                    .into()
            });
        let info = crate::media::parse("https://www.youtube.com/playlist?list=PL1", &json).unwrap();
        let mut app = App::for_tests();
        let mut form = Form::new(info, Default::default(), true);
        form.focus = Field::PlaylistItems;
        {
            let mut app = App::for_tests();
            let mut terminal = Terminal::new(TestBackend::new(120, 44)).unwrap();
            app.form = Some(Form::new(form.info.clone(), Default::default(), true));
            app.screen = Screen::Options(std::time::Instant::now());
            terminal.draw(|f| super::super::draw(f, &app, 5.0)).unwrap();
            println!("{}", screen_text(&terminal));
        }
        let before = Form::rows(&form)
            .iter()
            .filter_map(|r| r.field)
            .any(|f| f == Field::PlaylistItems);
        assert!(before, "la fila Videos aparece");
        for code in [KeyCode::Char(' '), KeyCode::Down, KeyCode::Char(' ')] {
            form.on_key(KeyEvent::from(code));
        }
        assert!(form.picker.is_some());
        app.form = Some(form);
        app.screen = Screen::Options(std::time::Instant::now());
        let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();
        terminal.draw(|f| super::super::draw(f, &app, 5.0)).unwrap();
        let text = screen_text(&terminal);
        println!("{text}");
        assert!(text.contains("Buscar"));
        assert!(text.contains("marcados"));
    }

    #[test]
    fn fit_counts_wide_characters() {
        assert_eq!(fit("abc", 5), "abc  ");
        let cut = fit("GODS ft. NewJeans (뉴진스)", 14);
        assert_eq!(cut.width(), 14);
        assert!(cut.ends_with('…'));
        assert_eq!(fit("鄧紫棋鄧紫棋", 7).width(), 7);
    }
}
