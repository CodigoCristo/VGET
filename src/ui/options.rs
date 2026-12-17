//! Pantalla "Nueva descarga": datos del video y el formulario de opciones.

use crate::i18n::{tf, tr};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use ratatui::Frame;

use super::{centered, dim, ellipsis, glow_border, key_line, wrap};
use crate::app::{App, Hit};
use crate::form::{Control, Field, Form, Tone};
use crate::theme::*;

/// Fondo de la fila enfocada.
const ROW_BG: Color = gray(30);
const LABEL_W: usize = 20;
const MAX_W: u16 = 104;

pub fn draw(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    form: &Form,
    rows: &[&str],
    elapsed: f64,
    t: f64,
) {
    let (w, h) = (area.width, area.height);
    let width = MAX_W.min(w.saturating_sub(2));
    // Título, datos, enlace; el tamaño y el aviso de yt-dlp si los hay.
    let info_h =
        5 + u16::from(form.size_line().is_some()) + u16::from(!form.info.warnings.is_empty());

    // El formulario mide lo que necesita; si no entra, se desplaza.
    let content_h = layout(form, usize::from(width.saturating_sub(2))).len() as u16 + 2;
    let gap = u16::from(h >= 24);
    let fixed = info_h + gap + gap + 1;
    let form_h = content_h.min(h.saturating_sub(fixed + 2 * gap));
    let used = fixed + form_h;
    // Con espacio de sobra, el logo arriba.
    let logo_w = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0) as u16;
    let spare = h.saturating_sub(used);
    let logo_h = if spare >= rows.len() as u16 + 4 && w >= logo_w + 4 {
        rows.len() as u16 + 2
    } else {
        0
    };
    let mut y = area.y + h.saturating_sub(used + logo_h) / 2;

    if logo_h > 0 {
        super::draw_logo(frame, centered(area, w, y, logo_h - 2), rows, t + 10.0);
        super::draw_credit(frame, centered(area, w, y + logo_h - 2, 1));
        y += logo_h;
    }
    draw_info(frame, centered(area, width, y, info_h), form, elapsed);
    y += info_h + gap;
    let form_area = centered(area, width, y, form_h);
    if form_h >= 3 {
        draw_fields(frame, form_area, app, form, t);
    }
    y += form_h + gap;
    draw_keys(frame, centered(area, w.saturating_sub(2), y, 1), form);

    // Con una ventana abierta, el resto se oscurece para que resalte.
    if form.chooser.is_some()
        || form.multi.is_some()
        || form.editing.is_some()
        || form.picker.is_some()
    {
        dim(frame);
    }
    if form.editing.is_some() {
        draw_editor(frame, area, app, form);
    }
    if form.chooser.is_some() {
        draw_chooser(frame, area, app, form);
    }
    if form.multi.is_some() {
        draw_multi(frame, area, app, form);
    }
    if form.picker.is_some() {
        super::playlist::draw(frame, area, app, form);
    }
}

/// Título, autor, sitio, duración, calidad máxima, enlace y avisos de yt-dlp.
fn draw_info(frame: &mut Frame, area: Rect, form: &Form, elapsed: f64) {
    let info = &form.info;
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BORDER))
        .title(Line::from(
            format!(" {} ", tr("Nueva descarga")).fg(WHITE).bold(),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let room = usize::from(inner.width.saturating_sub(2));

    let mut facts = Vec::new();
    match (&info.uploader, &info.site) {
        (Some(who), Some(site)) => facts.push(tf!("{who} en {site}", who = who, site = site)),
        (Some(who), None) => facts.push(who.clone()),
        (None, Some(site)) => facts.push(site.clone()),
        (None, None) => {}
    }
    if let Some(count) = info.playlist {
        facts.push(tf!("lista de {count} videos", count = count));
    }
    if !info.photos.is_empty() {
        facts.push(crate::photos::count_text(&info.photos));
    } else if info.is_live {
        facts.push(tr("en vivo").into());
    } else if let Some(duration) = &info.duration {
        facts.push(duration.clone());
    }
    match info.max_p() {
        Some(height) if info.vertical() => facts.push(format!(
            "{} · {}",
            tf!("{height}p máx", height = height),
            tr("vertical")
        )),
        Some(height) => facts.push(tf!("{height}p máx", height = height)),
        None if !info.has_video && info.photos.is_empty() => facts.push(tr("solo audio").into()),
        None => {}
    }

    let mut lines = vec![
        (ellipsis(&info.title, room), WHITE, true),
        (ellipsis(&facts.join(" · "), room), TEXT, false),
        (ellipsis(&info.url, room), MUTED, false),
    ];
    if let Some(size) = form.size_line() {
        lines.push((ellipsis(&size, room), TEXT, false));
    }
    if let Some(warning) = info.warnings.first() {
        lines.push((
            ellipsis(&tf!("Aviso: {warning}", warning = warning), room),
            TEXT,
            false,
        ));
    }
    // Cada línea entra escribiéndose, un poco después que la anterior.
    let lines: Vec<Line> = lines
        .into_iter()
        .enumerate()
        .map(|(i, (text, color, bold))| {
            let total = text.chars().count();
            let typed = (((elapsed - i as f64 * 0.08) * 120.0).max(0.0) as usize).min(total);
            let shown: String = text.chars().take(typed).collect();
            let span = shown.fg(color);
            Line::from(vec![" ".into(), if bold { span.bold() } else { span }])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Una línea visible del formulario y la fila a la que pertenece.
struct Visual {
    line: Line<'static>,
    field: Option<Field>,
    /// Columna del cursor si se está escribiendo en esta línea.
    cursor: Option<u16>,
}

fn draw_fields(frame: &mut Frame, area: Rect, app: &App, form: &Form, t: f64) {
    let lines = layout(form, usize::from(area.width.saturating_sub(2)));
    let view = usize::from(area.height.saturating_sub(2));

    // Desplaza lo justo para que la fila enfocada se vea, con un poco de aire.
    let focus_line = lines
        .iter()
        .position(|v| v.field == Some(form.focus))
        .unwrap_or(0);
    let mut scroll = form.scroll.get().min(lines.len().saturating_sub(view));
    if focus_line < scroll + 1 {
        scroll = focus_line.saturating_sub(1);
    } else if focus_line + 2 > scroll + view {
        scroll = (focus_line + 2).saturating_sub(view);
    }
    scroll = scroll.min(lines.len().saturating_sub(view));
    form.scroll.set(scroll);

    let more_up = scroll > 0;
    let more_down = scroll + view < lines.len();
    let arrows = match (more_up, more_down) {
        (true, true) => tr(" ↑↓ hay más "),
        (true, false) => tr(" ↑ hay más "),
        (false, true) => tr(" ↓ hay más "),
        _ => "",
    };
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BORDER))
        .title(Line::from(format!(" {} ", tr("Opciones")).fg(WHITE).bold()));
    if !arrows.is_empty() {
        block = block.title_bottom(Line::from(arrows.fg(MUTED)).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if form.chooser.is_none() && form.multi.is_none() && form.editing.is_none() {
        glow_border(frame, area, t);
    }

    for (i, visual) in lines.iter().skip(scroll).take(view).enumerate() {
        let y = inner.y + i as u16;
        let row = Rect::new(inner.x, y, inner.width, 1);
        if visual.field.is_some()
            && visual.field == Some(form.focus)
            && form.chooser.is_none()
            && form.multi.is_none()
        {
            frame.buffer_mut().set_style(row, Style::new().bg(ROW_BG));
        }
        frame.render_widget(
            Paragraph::new(visual.line.clone()),
            Rect::new(inner.x + 1, y, inner.width.saturating_sub(2), 1),
        );
        if let Some(field) = visual.field {
            app.hit(row, Hit::Field(field));
        }
        if let Some(x) = visual.cursor {
            frame.set_cursor_position(Position::new(
                (inner.x + 1 + x).min(row.right().saturating_sub(1)),
                y,
            ));
        }
    }
}

/// Convierte las filas del formulario en líneas de pantalla.
fn layout(form: &Form, width: usize) -> Vec<Visual> {
    let value_w = width.saturating_sub(LABEL_W + 2).max(10);
    let mut out = Vec::new();
    for row in form.rows() {
        let focused = row.field.is_some() && row.field == Some(form.focus);
        let indent = if row.indent { "  " } else { "" };
        let label_text = format!("{indent}{}", row.label);
        let label = format!("{:<LABEL_W$}", ellipsis(&label_text, LABEL_W - 1));
        let label_span = if row.disabled {
            label.fg(BORDER)
        } else if focused {
            label.fg(WHITE).bold()
        } else {
            label.fg(MUTED)
        };
        let pad = " ".repeat(LABEL_W);
        match &row.control {
            Control::Gap => out.push(Visual {
                line: Line::default(),
                field: None,
                cursor: None,
            }),
            Control::Note(text, tone) => {
                let (prefix, color, bold) = match tone {
                    Tone::Help => ("", MUTED, false),
                    Tone::Error => ("✕ ", WHITE, true),
                };
                for (i, piece) in wrap(text, value_w.saturating_sub(4), 4)
                    .into_iter()
                    .enumerate()
                {
                    let text = format!("  {}{piece}", if i == 0 { prefix } else { "  " });
                    let span = text.fg(color);
                    out.push(Visual {
                        line: Line::from(vec![
                            pad.clone().into(),
                            if bold { span.bold() } else { span },
                        ]),
                        field: None,
                        cursor: None,
                    });
                }
            }
            Control::Result(text, converts) => {
                // "VP9 1080p + Opus → MOV · se convierte: …": lo que baja en gris y,
                // destacado, si se convierte o queda tal cual.
                let (what, detail) = text.split_once(" · ").unwrap_or((text.as_str(), ""));
                let mark = if *converts { "⟳ " } else { "✓ " };
                let detail_span = |d: String| {
                    if *converts {
                        d.fg(WHITE).bold()
                    } else {
                        d.fg(MUTED)
                    }
                };
                let room = value_w.saturating_sub(4);
                if what.chars().count() + detail.chars().count() + 3 <= room {
                    out.push(Visual {
                        line: Line::from(vec![
                            label_span,
                            format!("  {mark}").fg(WHITE),
                            what.to_string().fg(TEXT),
                            "  ".into(),
                            detail_span(detail.to_string()),
                        ]),
                        field: None,
                        cursor: None,
                    });
                } else {
                    out.push(Visual {
                        line: Line::from(vec![
                            label_span,
                            format!("  {mark}").fg(WHITE),
                            ellipsis(what, room).fg(TEXT),
                        ]),
                        field: None,
                        cursor: None,
                    });
                    for piece in wrap(detail, room, 2) {
                        out.push(Visual {
                            line: Line::from(vec![format!("{pad}    ").into(), detail_span(piece)]),
                            field: None,
                            cursor: None,
                        });
                    }
                }
            }
            Control::Timeline(start, end, text) => {
                let bar = 30usize;
                let a = ((start * bar as f64).round() as usize).min(bar);
                let b = ((end * bar as f64).round() as usize).clamp(a + 1, bar);
                out.push(Visual {
                    line: Line::from(vec![
                        format!("{pad}  ").into(),
                        "─".repeat(a).fg(BORDER),
                        "━".repeat(b - a).fg(WHITE),
                        "─".repeat(bar - b).fg(BORDER),
                        format!("  {text}").fg(MUTED),
                    ]),
                    field: None,
                    cursor: None,
                });
            }
            control => {
                let editing = form.editing.as_ref().filter(|(f, _)| Some(*f) == row.field);
                let cursor = None;
                let mut spans = vec![label_span];
                let dim = row.disabled;
                match control {
                    Control::Choice(options, index) => {
                        let text = options
                            .get(*index)
                            .map(|o| o.label.clone())
                            .unwrap_or_default();
                        let text = ellipsis(&text, value_w.saturating_sub(4));
                        if focused && options.len() > 1 {
                            spans.extend([
                                "‹ ".fg(WHITE).bold(),
                                text.fg(WHITE),
                                " ›".fg(WHITE).bold(),
                            ]);
                        } else {
                            spans.push(format!("  {text}").fg(if dim {
                                BORDER
                            } else if focused {
                                WHITE
                            } else {
                                TEXT
                            }));
                        }
                    }
                    Control::Toggle(text, on) => {
                        let mark = if *on { "[x] " } else { "[ ] " };
                        let color = if dim {
                            BORDER
                        } else if focused {
                            WHITE
                        } else {
                            TEXT
                        };
                        spans.push(format!("  {mark}").fg(if *on && !dim { WHITE } else { color }));
                        spans.push(ellipsis(text, value_w.saturating_sub(6)).fg(color));
                    }
                    Control::Text(value, placeholder) => match editing {
                        // Se edita en la ventana flotante; aquí se ve lo que se escribe.
                        Some((_, text)) => spans.push(
                            format!("  {}", ellipsis(&text.value(), value_w.saturating_sub(2)))
                                .fg(MUTED),
                        ),
                        None if value.is_empty() => {
                            spans.push(format!("  {placeholder}").fg(BORDER))
                        }
                        None => spans.push(
                            format!("  {}", ellipsis(value, value_w.saturating_sub(2)))
                                .fg(if focused { WHITE } else { TEXT }),
                        ),
                    },
                    Control::Multi(summary) => spans.push(
                        format!("  {}", ellipsis(summary, value_w.saturating_sub(2)))
                            .fg(if focused { WHITE } else { TEXT }),
                    ),
                    Control::Button(text) => {
                        let span = format!("  [ {text} ]");
                        spans.push(if focused {
                            span.fg(WHITE).bold()
                        } else {
                            span.fg(TEXT)
                        });
                    }
                    _ => {}
                }
                out.push(Visual {
                    line: Line::from(spans),
                    field: row.field,
                    cursor,
                });
            }
        }
    }
    out
}

fn draw_keys(frame: &mut Frame, area: Rect, form: &Form) {
    let line = if let Some(notice) = &form.notice {
        Line::from(
            ellipsis(&format!("▸ {notice}"), usize::from(area.width))
                .fg(WHITE)
                .bold(),
        )
    } else if form.multi.is_some() {
        key_line(
            &[
                ("↑↓", tr("mover")),
                (tr("Espacio"), tr("marcar")),
                ("Enter", tr("listo")),
                ("abc", tr("buscar")),
            ],
            area.width,
        )
    } else if form.chooser.is_some() {
        key_line(
            &[
                ("↑↓", tr("mover")),
                ("Enter", tr("elegir")),
                (tr("RePág/AvPág"), tr("saltar")),
                ("Esc", tr("cerrar")),
            ],
            area.width,
        )
    } else if form.editing.is_some() {
        key_line(
            &[
                ("Enter", tr("guardar")),
                ("Esc", tr("cancelar")),
                (tr("←→ Inicio Fin"), tr("mover")),
                ("Ctrl+Y", tr("copiar")),
                ("Ctrl+L", tr("limpiar")),
                ("Ctrl+←→", tr("por palabra")),
            ],
            area.width,
        )
    } else {
        let control = form
            .rows()
            .into_iter()
            .find(|r| r.field == Some(form.focus))
            .map(|r| r.control);
        let mut keys: Vec<(&str, &str)> = Vec::new();
        match control {
            Some(Control::Choice(..)) => {
                keys.extend([("←→", tr("cambiar")), (tr("Espacio"), tr("opciones"))])
            }
            Some(Control::Toggle(..)) => keys.push((tr("Espacio"), tr("marcar"))),
            Some(Control::Text(..)) => {
                keys.extend([(tr("Espacio"), tr("editar")), ("Ctrl+Y", tr("copiar"))])
            }
            Some(Control::Multi(_)) => keys.push((tr("Espacio"), tr("elegir"))),
            Some(Control::Button(_)) => keys.push(("Enter", tr("pulsar"))),
            _ => {}
        }
        keys.extend([
            ("Enter", tr("a la cola")),
            ("Ctrl+D", tr("descargar ya")),
            ("Esc", tr("volver")),
            ("↑↓", tr("mover")),
        ]);
        key_line(&keys, area.width)
    };
    frame.render_widget(Paragraph::new(line).centered(), area);
}

/// Ventana flotante centrada en la pantalla; devuelve su interior.
pub(crate) fn popup(
    frame: &mut Frame,
    screen: Rect,
    width: u16,
    height: u16,
    title: &str,
    right: String,
) -> Rect {
    let width = width.min(screen.width.saturating_sub(2));
    let height = height.min(screen.height.saturating_sub(2));
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, area);
    frame.buffer_mut().set_style(area, Style::new().bg(BG));
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(gray(150)))
        .title(Line::from(format!(" {title} ").fg(WHITE).bold()));
    if !right.is_empty() {
        block = block.title(Line::from(right.fg(MUTED)).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

/// Todas las opciones de una fila, con sus grupos; la actual con ●.
fn draw_chooser(frame: &mut Frame, screen: Rect, app: &App, form: &Form) {
    let Some(chooser) = form.chooser.as_ref() else {
        return;
    };
    let (options, chosen) = form.options(chooser.field);
    let label = form
        .rows()
        .into_iter()
        .find(|r| r.field == Some(chooser.field))
        .map(|r| r.label)
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| tr("Opciones").into());
    chooser_popup(frame, screen, app, &label, &options, chosen, chooser.cursor);
}

/// Lista flotante de opciones (con grupos y deshabilitadas).
pub(crate) fn chooser_popup(
    frame: &mut Frame,
    screen: Rect,
    app: &App,
    label: &str,
    options: &[crate::form::Opt],
    chosen: usize,
    cursor: usize,
) {
    // Líneas: títulos de grupo y opciones (índice de opción).
    let mut lines: Vec<(Option<usize>, String)> = Vec::new();
    let mut group: Option<&String> = None;
    for (i, option) in options.iter().enumerate() {
        if option.group.is_some() && option.group.as_ref() != group {
            if group.is_some() {
                lines.push((None, String::new()));
            }
            group = option.group.as_ref();
            lines.push((None, option.group.clone().unwrap_or_default()));
        }
        lines.push((Some(i), option.label.clone()));
    }
    let longest = lines
        .iter()
        .map(|(_, l)| l.chars().count())
        .max()
        .unwrap_or(10) as u16;
    let width = (longest + 8).max(label.chars().count() as u16 + 12).max(42);
    let inner = popup(
        frame,
        screen,
        width,
        lines.len() as u16 + 2,
        label,
        format!(" {} ", options.len()),
    );
    app.hit(
        Rect::new(inner.x - 1, inner.y - 1, inner.width + 2, inner.height + 2),
        Hit::Popup,
    );

    let view = usize::from(inner.height);
    let cursor_line = lines
        .iter()
        .position(|(i, _)| *i == Some(cursor))
        .unwrap_or(0);
    let offset = cursor_line.saturating_sub(view.saturating_sub(1));
    for (n, (index, text)) in lines.iter().enumerate().skip(offset).take(view) {
        let y = inner.y + (n - offset) as u16;
        let row = Rect::new(inner.x, y, inner.width, 1);
        let room = usize::from(inner.width.saturating_sub(4));
        let line = match index {
            None => Line::from(format!(" {}", ellipsis(text, room)).fg(MUTED)),
            Some(i) => {
                app.hit(row, Hit::Option(*i));
                let on = *i == cursor;
                let disabled = options[*i].disabled;
                if on {
                    frame.buffer_mut().set_style(row, Style::new().bg(ROW_BG));
                }
                let mark = if *i == chosen { " ● " } else { "   " };
                let text = ellipsis(text, room);
                let span = if disabled {
                    text.fg(BORDER)
                } else if on {
                    text.fg(WHITE).bold()
                } else {
                    text.fg(TEXT)
                };
                Line::from(vec![mark.fg(WHITE), span])
            }
        };
        frame.render_widget(Paragraph::new(line), row);
    }
}

/// Lista para marcar varias opciones, con búsqueda.
fn draw_multi(frame: &mut Frame, screen: Rect, app: &App, form: &Form) {
    let Some(multi) = form.multi.as_ref() else {
        return;
    };
    let items = form.multi_items();
    let (title, chosen) = match multi.field {
        Field::SubLanguages => (tr("Idiomas de subtítulos"), form.subtitles.len()),
        _ => (
            tr("Segmentos de SponsorBlock"),
            form.sponsor_categories.len(),
        ),
    };
    let longest = items
        .iter()
        .map(|(_, l, _, _)| l.chars().count())
        .max()
        .unwrap_or(20) as u16;
    let height = (items.len() as u16 + 4).clamp(7, 22);
    let inner = popup(
        frame,
        screen,
        (longest + 10).max(48),
        height,
        title,
        tf!(" {chosen} elegidos ", chosen = chosen),
    );
    app.hit(
        Rect::new(inner.x - 1, inner.y - 1, inner.width + 2, inner.height + 2),
        Hit::Popup,
    );
    if inner.height < 3 {
        return;
    }

    let search = if multi.filter.is_empty() {
        Line::from(vec![
            tr(" Buscar: ").fg(MUTED),
            tr("escribe para filtrar").fg(BORDER),
        ])
    } else {
        Line::from(vec![
            tr(" Buscar: ").fg(MUTED),
            multi.filter.clone().fg(WHITE),
        ])
    };
    frame.render_widget(
        Paragraph::new(search),
        Rect::new(inner.x, inner.y, inner.width, 1),
    );
    let cursor_x = inner.x + 9 + multi.filter.chars().count() as u16;
    frame.set_cursor_position(Position::new(cursor_x.min(inner.right() - 1), inner.y));

    let list_y = inner.y + 2;
    let visible = usize::from(inner.bottom().saturating_sub(list_y));
    if items.is_empty() {
        frame.render_widget(
            Paragraph::new(tr(" No hay opciones con ese nombre").fg(MUTED)),
            Rect::new(inner.x, list_y, inner.width, 1),
        );
        return;
    }
    let cursor = multi.cursor.min(items.len() - 1);
    let offset = cursor.saturating_sub(visible.saturating_sub(1));
    for (i, (_, label, marked, disabled)) in items.iter().enumerate().skip(offset).take(visible) {
        let y = list_y + (i - offset) as u16;
        let row = Rect::new(inner.x, y, inner.width, 1);
        app.hit(row, Hit::Option(i));
        let on = i == cursor;
        if on {
            frame.buffer_mut().set_style(row, Style::new().bg(ROW_BG));
        }
        let mark = if *marked { "[x] " } else { "[ ] " };
        let text = ellipsis(label, usize::from(inner.width.saturating_sub(6)));
        let span = if *disabled {
            text.fg(BORDER)
        } else if on {
            text.fg(WHITE).bold()
        } else {
            text.fg(TEXT)
        };
        let line = Line::from(vec![
            " ".into(),
            mark.fg(if *marked { WHITE } else { MUTED }),
            span,
        ]);
        frame.render_widget(Paragraph::new(line), row);
    }
}

/// Ventana para editar un texto, con el cursor donde se quiera.
fn draw_editor(frame: &mut Frame, screen: Rect, app: &App, form: &Form) {
    let Some((field, text)) = form.editing.as_ref() else {
        return;
    };
    let label = form
        .rows()
        .into_iter()
        .find(|r| r.field == Some(*field))
        .map(|r| r.label.trim().to_string())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| tr("Texto").into());
    editor_popup(frame, screen, app, &label, text, form.text_help(*field));
}

/// Ventana para editar un texto, con cursor y ayuda debajo.
pub(crate) fn editor_popup(
    frame: &mut Frame,
    screen: Rect,
    app: &App,
    label: &str,
    text: &crate::text::TextInput,
    help: &str,
) {
    let width = screen.width.saturating_sub(6).min(96);
    let help_lines = wrap(help, usize::from(width.saturating_sub(6)), 3);
    let height = 5 + help_lines.len() as u16;
    let inner = popup(
        frame,
        screen,
        width,
        height,
        label,
        tf!(" {0} caracteres ", 0 = text.len()),
    );
    app.hit(
        Rect::new(inner.x - 1, inner.y - 1, inner.width + 2, inner.height + 2),
        Hit::Popup,
    );
    if inner.height < 3 {
        return;
    }

    // La casilla, con su propio borde para que se vea dónde se escribe.
    let field_area = Rect::new(inner.x + 1, inner.y, inner.width.saturating_sub(2), 3);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(gray(120)));
    let input = block.inner(field_area);
    frame.render_widget(block, field_area);
    let (shown, cursor) = text.view(usize::from(input.width.saturating_sub(2)));
    frame.render_widget(Paragraph::new(format!(" {shown}").fg(WHITE)), input);
    frame.set_cursor_position(Position::new(input.x + 1 + cursor as u16, input.y));

    for (i, line) in help_lines.into_iter().enumerate() {
        let y = inner.y + 3 + i as u16;
        if y < inner.bottom() {
            frame.render_widget(
                Paragraph::new(format!(" {line}").fg(MUTED)),
                Rect::new(inner.x + 1, y, inner.width - 2, 1),
            );
        }
    }
}
