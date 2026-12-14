//! Pantalla de Ajustes, al estilo de yt-dlp-tui: secciones (Descargas, Red,
//! Motor de descarga, GPU y Apariencia), ayuda de la fila enfocada debajo y
//! un borrador que se guarda con Ctrl+S.

use crate::i18n::tr;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};
use ratatui::Frame;

use super::options::{chooser_popup, editor_popup};
use super::{centered, dim, ellipsis, glow_border, key_line, wrap};
use crate::app::{App, Hit};
use crate::settings::{Control, Key, SettingsForm, Tone};
use crate::theme::*;

const ROW_BG: Color = gray(30);
const LABEL_W: usize = 25;
const MAX_W: u16 = 110;

/// Una línea de pantalla; `key` si es la fila principal de un ajuste.
struct Visual {
    line: Line<'static>,
    key: Option<Key>,
}

pub fn draw(frame: &mut Frame, area: Rect, app: &App, t: f64) {
    let Some(form) = app.settings.as_ref() else {
        return;
    };
    let (w, h) = (area.width, area.height);
    let width = MAX_W.min(w.saturating_sub(2));
    let gap = u16::from(h >= 20);
    let box_h = h.saturating_sub(1 + 2 * gap);
    let box_area = centered(area, width, area.y + gap, box_h);
    if box_h >= 3 {
        draw_rows(frame, box_area, app, form, t);
    }
    draw_keys(
        frame,
        centered(area, w.saturating_sub(2), box_area.bottom() + gap, 1),
        form,
    );

    if form.chooser.is_some() || form.editing.is_some() {
        dim(frame);
    }
    if let Some((key, text)) = form.editing.as_ref() {
        editor_popup(
            frame,
            area,
            app,
            &form.label(*key),
            text,
            &form.text_help(*key),
        );
    }
    if let Some(chooser) = form.chooser {
        let (options, chosen) = form.options(chooser.key);
        chooser_popup(
            frame,
            area,
            app,
            &form.label(chooser.key),
            &options,
            chosen,
            chooser.cursor,
        );
    }
}

fn draw_rows(frame: &mut Frame, area: Rect, app: &App, form: &SettingsForm, t: f64) {
    let lines = layout(form, usize::from(area.width.saturating_sub(4)));
    let view = usize::from(area.height.saturating_sub(2));

    // Desplaza lo justo para que la fila enfocada y su ayuda se vean.
    let focus_line = lines
        .iter()
        .position(|v| v.key == Some(form.focus))
        .unwrap_or(0);
    let focus_end = lines
        .iter()
        .enumerate()
        .skip(focus_line + 1)
        .find(|(_, v)| v.key.is_some() || v.line.spans.is_empty())
        .map(|(i, _)| i)
        .unwrap_or(lines.len());
    let mut scroll = form.scroll.get().min(lines.len().saturating_sub(view));
    if focus_line < scroll + 2 {
        scroll = focus_line.saturating_sub(2);
    } else if focus_end + 1 > scroll + view {
        scroll = (focus_end + 1).saturating_sub(view);
    }
    scroll = scroll.min(lines.len().saturating_sub(view));
    form.scroll.set(scroll);

    let arrows = match (scroll > 0, scroll + view < lines.len()) {
        (true, true) => tr(" ↑↓ hay más "),
        (true, false) => tr(" ↑ hay más "),
        (false, true) => tr(" ↓ hay más "),
        _ => "",
    };
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BORDER))
        .title(Line::from(format!(" {} ", tr("Ajustes")).fg(WHITE).bold()));
    if form.dirty() {
        block = block.title(Line::from(tr(" ● sin guardar · Ctrl+S ").fg(WHITE)).right_aligned());
    }
    if !arrows.is_empty() {
        block = block.title_bottom(Line::from(arrows.fg(MUTED)).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if form.chooser.is_none() && form.editing.is_none() {
        glow_border(frame, area, t);
    }

    for (i, visual) in lines.iter().skip(scroll).take(view).enumerate() {
        let y = inner.y + i as u16;
        let row = Rect::new(inner.x, y, inner.width, 1);
        if visual.key.is_some() && visual.key == Some(form.focus) && form.chooser.is_none() {
            frame.buffer_mut().set_style(row, Style::new().bg(ROW_BG));
        }
        frame.render_widget(
            Paragraph::new(visual.line.clone()),
            Rect::new(inner.x + 2, y, inner.width.saturating_sub(4), 1),
        );
        if let Some(key) = visual.key {
            app.hit(row, Hit::Setting(key));
        }
    }
}

/// Filas del formulario convertidas en líneas de pantalla.
fn layout(form: &SettingsForm, width: usize) -> Vec<Visual> {
    let value_w = width.saturating_sub(LABEL_W).max(10);
    let pad = " ".repeat(LABEL_W);
    let mut out: Vec<Visual> = Vec::new();
    let note = |out: &mut Vec<Visual>, text: &str, span: fn(String) -> Span<'static>| {
        for piece in wrap(text, value_w.saturating_sub(2), 4) {
            out.push(Visual {
                line: Line::from(vec![format!("{pad}  ").into(), span(piece)]),
                key: None,
            });
        }
    };
    for row in form.rows() {
        let focused = row.key.is_some() && row.key == Some(form.focus);
        let label_text = format!("{}{}", if row.indent { "  " } else { "" }, row.label);
        let label = format!("{:<LABEL_W$}", ellipsis(&label_text, LABEL_W - 1));
        let label_span = if row.disabled {
            label.fg(BORDER)
        } else if focused {
            label.fg(WHITE).bold()
        } else {
            label.fg(TEXT)
        };
        let dim = row.disabled;
        let value_color = if dim {
            BORDER
        } else if focused {
            WHITE
        } else {
            TEXT
        };
        let mut spans: Vec<Span<'static>> = vec![label_span];
        match &row.control {
            Control::Section => {
                if !out.is_empty() {
                    out.push(Visual {
                        line: Line::default(),
                        key: None,
                    });
                }
                out.push(Visual {
                    line: Line::from(row.label.clone().fg(WHITE).bold()),
                    key: None,
                });
                continue;
            }
            Control::Choice(options, index) => {
                let text = options
                    .get(*index)
                    .map(|o| o.label.clone())
                    .unwrap_or_default();
                let text = ellipsis(&text, value_w.saturating_sub(4));
                if focused && options.len() > 1 {
                    spans.extend(["‹ ".fg(WHITE).bold(), text.fg(WHITE), " ›".fg(WHITE).bold()]);
                } else {
                    spans.push(format!("  {text}").fg(value_color));
                }
            }
            Control::Toggle(text, on) => {
                let mark = if *on { "[x] " } else { "[ ] " };
                spans.push(format!("  {mark}").fg(if *on && !dim { WHITE } else { value_color }));
                spans.push(ellipsis(text, value_w.saturating_sub(6)).fg(value_color));
            }
            Control::Text(value, placeholder) => {
                if value.is_empty() {
                    spans.push(format!("  {placeholder}").fg(BORDER).italic());
                } else {
                    spans.push(
                        format!("  {}", ellipsis(value, value_w.saturating_sub(2))).fg(value_color),
                    );
                }
            }
            Control::Button(text) => {
                let span = format!("  [ {text} ]");
                spans.push(if dim {
                    span.fg(BORDER)
                } else if focused {
                    span.fg(WHITE).bold()
                } else {
                    span.fg(TEXT)
                });
            }
            Control::Info(parts) => {
                spans.push("  ".into());
                for (text, tone) in parts {
                    spans.push(match tone {
                        Tone::Strong => text.clone().fg(WHITE).bold(),
                        Tone::Normal => text.clone().fg(TEXT),
                        Tone::Muted => text.clone().fg(MUTED),
                    });
                }
            }
        }
        out.push(Visual {
            line: Line::from(spans),
            key: row.key,
        });
        // Lo que siempre se ve (rutas, avisos) y la ayuda de la fila enfocada.
        for help in &row.help {
            note(&mut out, help, |s| s.fg(MUTED));
        }
        if let Some(error) = &row.error {
            note(&mut out, &format!("✕ {error}"), |s| s.fg(WHITE).bold());
        }
        if focused {
            if let Some(hint) = &row.hint {
                note(&mut out, hint, |s| s.fg(MUTED));
            }
        }
    }
    out
}

fn draw_keys(frame: &mut Frame, area: Rect, form: &SettingsForm) {
    let line = if let Some(notice) = &form.notice {
        Line::from(
            ellipsis(&format!("▸ {notice}"), usize::from(area.width))
                .fg(WHITE)
                .bold(),
        )
    } else if form.chooser.is_some() {
        key_line(
            &[
                ("↑↓", tr("mover")),
                ("Enter", tr("elegir")),
                ("Esc", tr("cerrar")),
            ],
            area.width,
        )
    } else if form.editing.is_some() {
        key_line(
            &[
                ("Enter", tr("listo")),
                ("Esc", tr("cancelar")),
                (tr("←→ Inicio Fin"), tr("mover")),
                ("Ctrl+Y", tr("copiar")),
                ("Ctrl+L", tr("limpiar")),
            ],
            area.width,
        )
    } else {
        let control = form
            .rows()
            .into_iter()
            .find(|r| r.key == Some(form.focus))
            .map(|r| r.control);
        let mut keys: Vec<(&str, &str)> = vec![("↑↓", tr("mover"))];
        match control {
            Some(Control::Choice(..)) => {
                keys.extend([("←→", tr("cambiar")), (tr("Espacio"), tr("opciones"))])
            }
            Some(Control::Toggle(..)) => keys.push((tr("Espacio"), tr("marcar"))),
            Some(Control::Text(..)) => {
                keys.extend([("Enter", tr("editar")), ("Ctrl+Y", tr("copiar"))])
            }
            Some(Control::Button(_)) => keys.push(("Enter", tr("pulsar"))),
            _ => {}
        }
        keys.extend([("Ctrl+S", tr("guardar")), ("Esc", tr("volver"))]);
        key_line(&keys, area.width)
    };
    frame.render_widget(Paragraph::new(line).centered(), area);
}
