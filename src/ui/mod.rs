use crate::i18n::{tf, tr};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};
use ratatui::Frame;

use crate::app::{App, Focus, Screen};
use crate::queue::{self, Job};
use crate::theme::*;
use crate::tools::{State, Tools};

const LOGO: &str = include_str!("../../assets/logo.txt");
pub(crate) const CONTENT_W: u16 = 76;
const INPUT_W: u16 = 60;
/// Alto de los consejos: cuatro líneas y el borde.
const TIPS_H: u16 = 6;

mod downloads;
pub use downloads::details_text;
mod glyphs;
mod options;
mod playlist;
mod settings;

/// Dibuja toda la pantalla. `t` son los segundos desde que arrancó (para animar).
pub fn draw(frame: &mut Frame, app: &App, t: f64) {
    let area = frame.area();
    app.hits.borrow_mut().clear();
    frame
        .buffer_mut()
        .set_style(area, Style::new().bg(BG).fg(TEXT));
    let rows: Vec<&str> = LOGO
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .collect();
    match (app.screen, app.form.as_ref()) {
        // Mientras carga, solo la tarjeta, sobre negro.
        (Screen::Searching(since), _) => {
            let elapsed = since.elapsed().as_secs_f64();
            let card = loading_layout(frame, area, &rows, elapsed, t);
            draw_searching(frame, card, elapsed, t);
        }
        (Screen::Updating(since), _) => {
            let elapsed = since.elapsed().as_secs_f64();
            let card = loading_layout(frame, area, &rows, elapsed, t);
            let tools = app.tools();
            draw_updating(frame, card, &tools, elapsed, t);
        }
        (Screen::Settings, _) => settings::draw(frame, area, app, t),
        (Screen::Options(since), Some(form)) => options::draw(
            frame,
            area,
            app,
            form,
            &rows,
            since.elapsed().as_secs_f64(),
            t,
        ),
        _ => {
            draw_home(frame, area, app, &rows, t);
            if let Some(details) = &app.details {
                if let Some(job) = app.jobs().into_iter().find(|j| j.id == details.id) {
                    dim(frame);
                    downloads::draw_details(frame, area, app, &job, details);
                }
            }
        }
    }
    if let Some(state) = app.update_dialog() {
        draw_update_dialog(frame, app, &state);
    }
    if glyphs::classic_console() {
        glyphs::simplify(frame.buffer_mut());
    }
}

/// Pantallas de carga: el logo de VGET (grande, o el chico si no entra) sobre
/// la tarjeta, todo centrado. El logo se arma de nuevo al entrar a la pantalla
/// y luego lo recorre el destello. Devuelve dónde va la tarjeta.
fn loading_layout(frame: &mut Frame, area: Rect, rows: &[&str], elapsed: f64, t: f64) -> Rect {
    let card_h = if area.height >= 9 {
        7
    } else {
        area.height.min(3)
    };
    let logo_w = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0) as u16;
    let big_h = rows.len() as u16;
    let (logo_h, gap) = if area.width >= logo_w + 4 && area.height >= card_h + big_h + 6 {
        (big_h, 2)
    } else if area.height >= card_h + 3 {
        (1, 1)
    } else {
        (0, 0)
    };
    let used = logo_h + gap + card_h;
    let mut y = area.y + area.height.saturating_sub(used) / 2;
    if logo_h > 1 {
        // Con el reloj de esta pantalla: el logo vuelve a armarse al entrar.
        draw_logo(frame, centered(area, area.width, y, logo_h), rows, elapsed);
        draw_credit(frame, centered(area, area.width, y + logo_h, 1));
    } else if logo_h == 1 {
        draw_mini_logo(frame, centered(area, area.width, y, 1), t);
    }
    y += logo_h + gap;
    let width = INPUT_W.min(area.width.saturating_sub(2));
    centered(area, width, y, card_h)
}

/// Alto de la onda según el alto de la terminal (0 si no entra).
fn wave_height(w: u16, h: u16) -> u16 {
    if w < 20 {
        return 0;
    }
    match h {
        0..=15 => 0,
        16..=23 => 2,
        24..=33 => 3,
        _ => 5,
    }
}

/// Logo, enlace, atajos, lista de descargas y herramientas, con la onda
/// pegada al final de la terminal.
fn draw_home(frame: &mut Frame, area: Rect, app: &App, rows: &[&str], t: f64) {
    let (w, h) = (area.width, area.height);
    let jobs = app.jobs();
    let logo_w = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0) as u16;

    let wave_h = wave_height(w, h);
    let avail_total = h - wave_h;
    let margin = if avail_total >= 24 {
        2
    } else {
        u16::from(avail_total >= 12)
    };
    let avail = avail_total.saturating_sub(margin);

    let big = w >= logo_w + 4 && avail >= 18;
    let logo_h = if big { rows.len() as u16 } else { 1 };
    let gap = u16::from(avail >= 16);
    // Mientras se consulta o si falló, una tarjeta toma el lugar del campo.
    let card = matches!(app.screen, Screen::Failed(_));
    let slot_h = match (card, avail) {
        (true, 12..) => 7,
        (true, _) => 3,
        (false, 6..) => 3,
        (false, _) => 1,
    };

    let mut used = logo_h + gap + slot_h;
    let mut fits = |height: u16, allowed: bool| {
        let ok = allowed && used + height + gap <= avail;
        if ok {
            used += height + gap;
        }
        ok
    };
    let show_hints = fits(1, w >= 24);
    let show_tagline = fits(1, w >= 28);
    // El crédito va pegado al logo, sin línea en blanco entre los dos.
    let show_credit = used < avail && avail >= 12 && w >= 28;
    if show_credit {
        used += 1;
    }
    // Sin descargas se ven los consejos; con descargas, la lista, que toma
    // lo que sobra sin crecer más de lo que necesita.
    let room = avail.saturating_sub(used + gap);
    let show_tips = jobs.is_empty() && room >= TIPS_H && w >= 70;
    let wanted = (jobs.len() as u16 + 4).max(6);
    let list_h = if show_tips {
        TIPS_H
    } else if !jobs.is_empty() && room >= 4 && w >= 30 {
        room.min(wanted)
    } else {
        0
    };
    if list_h > 0 {
        used += list_h + gap;
    }

    let mut y = area.y + margin + avail.saturating_sub(used) / 2;
    let logo_area = centered(area, w, y, logo_h);
    if big {
        draw_logo(frame, logo_area, rows, t);
    } else {
        draw_mini_logo(frame, logo_area, t);
    }
    y += logo_h;
    if show_credit {
        draw_credit(frame, centered(area, w, y, 1));
        y += 1;
    }
    y += gap;

    if show_tagline {
        draw_tagline(frame, centered(area, CONTENT_W, y, 1));
        y += 1 + gap;
    }

    match app.screen {
        Screen::Failed(since) => {
            let card = centered(area, INPUT_W.min(w.saturating_sub(2)), y, slot_h);
            draw_failed(frame, card, app, since.elapsed().as_secs_f64(), t);
        }
        _ => {
            let input_w = INPUT_W.min(w.saturating_sub(2));
            let focused = app.focus == Focus::Input;
            let input_area = centered(area, input_w, y, slot_h);
            draw_input(frame, input_area, app, focused, t);
            app.hit(input_area, crate::app::Hit::Input);
        }
    }
    y += slot_h;

    if show_hints {
        y += gap;
        draw_hints(frame, centered(area, w.saturating_sub(2), y, 1), app, &jobs);
        y += 1;
    }
    if show_tips {
        y += gap;
        draw_tips(frame, centered(area, CONTENT_W, y, list_h));
    } else if list_h > 0 {
        y += gap;
        // La lista usa casi todo el ancho para que quepan los títulos.
        let list_w = w.saturating_sub(4).clamp(CONTENT_W.min(w), 120);
        downloads::draw(frame, centered(area, list_w, y, list_h), app, &jobs, t);
    }

    if wave_h > 0 {
        let wave_w = INPUT_W.min(w.saturating_sub(4));
        // La onda se acelera mientras consulta o descarga.
        let busy = jobs.iter().any(|j| j.state.active());
        let speed = if busy { 2.0 } else { 1.0 };
        let wave_y = area.bottom() - wave_h;
        draw_wave(frame, centered(area, wave_w, wave_y, wave_h), t * speed);
    }
    draw_version(frame, area);
}

/// Rectángulo centrado horizontalmente y recortado para no salirse de la pantalla.
pub(crate) fn centered(area: Rect, width: u16, y: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let x = area.x + (area.width - width) / 2;
    Rect::new(x, y, width, height).intersection(area)
}

/// Brillo (0.0 a 1.0) de un destello que cruza en diagonal cada pocos segundos.
fn shine(x: usize, y: usize, width: usize, t: f64) -> f64 {
    let travel = width as f64 + 40.0;
    let center = (t * 30.0) % travel - 10.0;
    let distance = (x as f64 + y as f64 - center).abs();
    (1.0 - distance / 7.0).max(0.0)
}

/// Logo animado: aparece de izquierda a derecha y luego lo recorre un destello.
pub(crate) fn draw_logo(frame: &mut Frame, area: Rect, rows: &[&str], t: f64) {
    let width = rows.iter().map(|r| r.chars().count()).max().unwrap_or(1);
    let reveal = t * 45.0;

    let lines: Vec<Line> = rows
        .iter()
        .enumerate()
        .map(|(y, row)| {
            let spans: Vec<Span> = format!("{row:<width$}")
                .chars()
                .enumerate()
                .map(|(x, c)| {
                    let front = reveal - x as f64 - y as f64;
                    if front < 0.0 {
                        return Span::raw(" ");
                    }
                    let light = shine(x, y, width, t);
                    // Destello extra en el borde mientras el logo aparece.
                    let edge = (1.0 - front / 6.0).max(0.0);
                    let glow = light.max(edge);
                    let breath = (t * 1.6).sin() * 8.0;
                    let level = if c == '░' {
                        70.0 + 110.0 * glow + breath
                    } else {
                        175.0 + 80.0 * glow + breath
                    };
                    Span::styled(c.to_string(), Style::new().fg(gray(level as u8)))
                })
                .collect();
            Line::from(spans)
        })
        .collect();

    frame.render_widget(Paragraph::new(lines).centered(), area);
}

/// Logo de una sola línea para terminales pequeñas.
pub(crate) fn draw_mini_logo(frame: &mut Frame, area: Rect, t: f64) {
    const MINI: &str = "▌ V G E T ▐";
    let width = MINI.chars().count();
    let spans: Vec<Span> = MINI
        .chars()
        .enumerate()
        .map(|(x, c)| {
            let level = 150.0 + 105.0 * shine(x, 0, width, t);
            Span::styled(c.to_string(), Style::new().fg(gray(level as u8)).bold())
        })
        .collect();
    frame.render_widget(Paragraph::new(Line::from(spans)).centered(), area);
}

/// "Hecho por Código Cristo", pegado debajo del logo. Una terminal tiene un solo
/// tamaño de letra: se ve más chico por ir fino y tenue.
pub(crate) fn draw_credit(frame: &mut Frame, area: Rect) {
    const AUTHOR: &str = "Código Cristo";
    let text = tr("Hecho por Código Cristo");
    let before = text.strip_suffix(AUTHOR).unwrap_or("");
    let line = Line::from(vec![before.fg(gray(90)), AUTHOR.fg(MUTED)]);
    frame.render_widget(Paragraph::new(line).centered(), area);
}

fn draw_tagline(frame: &mut Frame, area: Rect) {
    let long = format!(
        "✦  {}yt-dlp  ✦",
        tr("Descarga videos de cualquier plataforma con ")
    );
    let line = if usize::from(area.width) >= long.chars().count() + 4 {
        Line::from(vec![
            format!("✦  {}", tr("Descarga videos de cualquier plataforma con ")).fg(TEXT),
            "yt-dlp".fg(WHITE).bold(),
            "  ✦".fg(TEXT),
        ])
    } else {
        Line::from(vec![
            tr("Descarga videos con ").fg(TEXT),
            "yt-dlp".fg(WHITE).bold(),
        ])
    };
    frame.render_widget(Paragraph::new(line).centered(), area);
}

fn draw_input(frame: &mut Frame, area: Rect, app: &App, focused: bool, t: f64) {
    // Mismo fondo que la pantalla: solo un borde fino. Brilla si tiene el foco.
    let inner = if area.height >= 3 {
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(BORDER));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if focused {
            glow_border(frame, area, t);
        }
        inner
    } else {
        area
    };
    if inner.width < 6 || inner.height == 0 {
        return;
    }
    let text = Rect::new(inner.x + 2, inner.y, inner.width - 4, 1);

    // Centrado si entra; si no, la parte que rodea al cursor.
    let (content, color, cursor) = if !app.input.is_empty() {
        let (shown, cursor) = app.input.view(usize::from(text.width.saturating_sub(1)));
        (shown, WHITE, Some(cursor))
    } else if text.width >= 36 {
        (
            tr("Pega aquí el enlace de tu video").to_string(),
            MUTED,
            None,
        )
    } else {
        (tr("Pega tu enlace").to_string(), MUTED, None)
    };
    let len = content.chars().count() as u16;
    let start = text.x + (text.width / 2).saturating_sub(len / 2);
    // Vacío: el cursor va antes del texto de ayuda para no taparlo.
    let cursor_x = match cursor {
        Some(c) => start + c as u16,
        None => start.saturating_sub(1),
    };

    frame.render_widget(Paragraph::new(content.fg(color)).centered(), text);
    if focused {
        frame.set_cursor_position(Position::new(cursor_x.min(text.right()), text.y));
    }
}

/// Un reflejo blanco que da vueltas por el borde.
pub(crate) fn glow_border(frame: &mut Frame, area: Rect, t: f64) {
    let buf = frame.buffer_mut();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let edge = x == area.left()
                || x + 1 == area.right()
                || y == area.top()
                || y + 1 == area.bottom();
            if !edge {
                continue;
            }
            let pos = f64::from(x - area.left()) / f64::from(area.width);
            let phase = (pos - t * 0.3).rem_euclid(1.0);
            let wave = 1.0 - (phase * 2.0 - 1.0).abs();
            let level = 60.0 + 150.0 * wave.powi(3);
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_fg(gray(level as u8));
            }
        }
    }
}

/// Atajos según dónde esté el foco, o un aviso si lo hay.
fn draw_hints(frame: &mut Frame, area: Rect, app: &App, jobs: &[Job]) {
    let line = match &app.status {
        Some(status) => Line::from(ellipsis(status, usize::from(area.width)).fg(WHITE).bold()),
        None => {
            let mut keys: Vec<(&str, &str)> = Vec::new();
            match app.focus {
                Focus::Input => {
                    keys.push(("Enter", tr("analizar")));
                    if !app.input.is_empty() {
                        keys.push(("Ctrl+Y", tr("copiar")));
                        keys.push(("Ctrl+L", tr("limpiar")));
                    }
                    if !jobs.is_empty() {
                        keys.push(("Tab", tr("descargas")));
                    }
                    if app.input.is_empty() {
                        keys.push(("S", tr("ajustes")));
                    }
                    keys.push(("Esc", tr("salir")));
                }
                Focus::List => {
                    // Lo más usado primero: si no cabe todo, se quita lo del final.
                    let job = app.selected_index(jobs).map(|i| &jobs[i]);
                    keys.push(("↑↓", tr("mover")));
                    if let Some(job) = job {
                        keys.push((tr("Espacio"), tr("detalles")));
                        if job.state == queue::State::Done {
                            keys.push(("Enter", tr("abrir")));
                        }
                        if matches!(job.state, queue::State::Failed(_) | queue::State::Cancelled) {
                            keys.push(("r", tr("reintentar")));
                        }
                        keys.push((
                            "x",
                            if job.state.finished() {
                                tr("quitar")
                            } else {
                                tr("cancelar")
                            },
                        ));
                    }
                    if jobs.iter().any(|j| j.state.finished()) {
                        keys.push(("c", tr("limpiar terminadas")));
                    }
                    keys.push(("o", tr("carpeta")));
                    keys.push(("Tab", tr("enlace")));
                    keys.push(("s", tr("ajustes")));
                }
            }
            key_line(&keys, area.width)
        }
    };
    frame.render_widget(Paragraph::new(line).centered(), area);
}

/// " Enter  analizar    Tab  descargas …", quitando atajos del final si no caben.
pub(crate) fn key_line(keys: &[(&str, &str)], width: u16) -> Line<'static> {
    let mut keys = keys.to_vec();
    loop {
        let spans: Vec<Span<'static>> = keys
            .iter()
            .enumerate()
            .flat_map(|(i, (key, what))| {
                let sep = if i + 1 < keys.len() { "    " } else { "" };
                [
                    format!(" {key} ").fg(WHITE).bg(KEY_BG).bold(),
                    format!(" {what}{sep}").fg(MUTED),
                ]
            })
            .collect();
        let line = Line::from(spans);
        if line.width() <= usize::from(width) || keys.len() <= 1 {
            return line;
        }
        keys.pop();
    }
}

/// Dibuja el borde de la tarjeta y devuelve su interior.
pub(crate) fn draw_card(frame: &mut Frame, area: Rect, t: f64) -> Rect {
    if area.height < 3 {
        return area;
    }
    let block = Block::bordered().border_type(BorderType::Rounded);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    glow_border(frame, area, t);
    inner
}

/// Pinta las líneas centradas en vertical dentro del área.
pub(crate) fn draw_centered_lines(frame: &mut Frame, area: Rect, lines: Vec<Line>) {
    let height = (lines.len() as u16).min(area.height);
    let y = area.y + (area.height - height) / 2;
    let target = Rect::new(area.x, y, area.width, height);
    frame.render_widget(Paragraph::new(lines).centered(), target);
}

/// Animación de carga: spinner, puntos y barra de progreso.
fn draw_searching(frame: &mut Frame, area: Rect, elapsed: f64, t: f64) {
    draw_loading(
        frame,
        area,
        tr("Consultando con yt-dlp"),
        None,
        tr("Esc para cancelar"),
        elapsed,
        t,
    );
}

/// Tarjeta de carga: título con spinner y una barra. Sin `progress`, un tramo
/// claro va y viene (no se sabe cuánto falta); con él, la barra se llena.
pub(crate) fn draw_loading(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    progress: Option<(f64, String)>,
    hint: &str,
    elapsed: f64,
    t: f64,
) {
    const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    let inner = draw_card(frame, area, t);

    let spinner = SPINNER[(elapsed * 12.0) as usize % SPINNER.len()];
    let dots = ".".repeat((elapsed * 3.0) as usize % 4);
    let title = Line::from(vec![
        format!("{spinner}  ").fg(WHITE),
        format!("{title}{dots:<3}").fg(WHITE).bold(),
    ]);

    let width = usize::from(inner.width.saturating_sub(12).min(36)).max(1);
    let bar = match &progress {
        None => {
            let segment = (width / 4).max(1);
            let span = (width - segment) as f64;
            let start = (((elapsed * 0.8).sin() * 0.5 + 0.5) * span).round() as usize;
            Line::from(vec![
                "─".repeat(start).fg(BORDER),
                "━".repeat(segment).fg(WHITE),
                "─".repeat(width - segment - start).fg(BORDER),
            ])
        }
        Some((fraction, label)) => {
            let filled = ((fraction.clamp(0.0, 1.0)) * width as f64).round() as usize;
            Line::from(vec![
                "━".repeat(filled).fg(WHITE),
                "─".repeat(width - filled).fg(BORDER),
                format!("  {label}").fg(TEXT),
            ])
        }
    };
    let hint = Line::from(hint.to_string().fg(MUTED));

    let lines = match inner.height {
        0..=2 => vec![title],
        3..=4 => vec![title, bar, hint],
        _ => vec![title, Line::default(), bar, Line::default(), hint],
    };
    draw_centered_lines(frame, inner, lines);
}

/// Buscando o instalando actualizaciones: lo que se está haciendo ahora.
fn draw_updating(frame: &mut Frame, area: Rect, tools: &Tools, elapsed: f64, t: f64) {
    let busy = tools
        .rows
        .iter()
        .find(|row| matches!(row.state, State::Downloading { .. } | State::Installing));
    let (title, progress) = match busy {
        Some(row) => {
            let name = row.component.label();
            let version = row.latest.clone().unwrap_or_default();
            match row.state {
                State::Downloading { done, total } => {
                    let what = if row.local.is_some() {
                        tr("Actualizando")
                    } else {
                        tr("Descargando")
                    };
                    let fraction = if total > 0 {
                        done as f64 / total as f64
                    } else {
                        0.0
                    };
                    let label = format!("{} / {}", megabytes(done), megabytes(total));
                    (format!("{what} {name} {version}"), Some((fraction, label)))
                }
                _ => (
                    tf!(
                        "Instalando {name} {version}",
                        name = name,
                        version = version
                    ),
                    None,
                ),
            }
        }
        None => (tr("Buscando actualizaciones").to_string(), None),
    };
    draw_loading(
        frame,
        area,
        &title,
        progress,
        tr("Esc para seguir en segundo plano"),
        elapsed,
        t,
    );
}

/// yt-dlp no pudo leer el enlace: el motivo y cómo seguir.
fn draw_failed(frame: &mut Frame, area: Rect, app: &App, elapsed: f64, t: f64) {
    let inner = draw_card(frame, area, t);
    let room = usize::from(inner.width.saturating_sub(4)).max(1);
    let error = app.error.as_deref().unwrap_or("");
    let max = usize::from(inner.height.saturating_sub(3)).clamp(1, 3);
    let mut lines = vec![Line::from(tr("No se pudo leer el enlace").fg(WHITE).bold())];
    // El mensaje aparece letra por letra.
    let mut left = (elapsed * 90.0) as usize;
    for text in wrap(error, room, max) {
        let total = text.chars().count();
        let typed = left.min(total);
        left -= typed;
        let shown: String = text.chars().take(typed).collect();
        lines.push(Line::from(format!("{shown:<total$}").fg(TEXT)));
    }
    if inner.height as usize >= lines.len() + 2 {
        lines.push(Line::default());
        lines.push(Line::from(tr("Enter para corregir").fg(MUTED)));
    }
    draw_centered_lines(frame, inner, lines);
}

/// Corta con "…" si no cabe.
pub(crate) fn ellipsis(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(width.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// Parte el texto por palabras en líneas de `width` caracteres como máximo.
pub(crate) fn wrap(text: &str, width: usize, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let word: String = word.chars().take(width).collect();
        let len = current.chars().count();
        if len > 0 && len + 1 + word.chars().count() > width {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(&word);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        let last = lines.last_mut().expect("al menos una línea");
        while last.chars().count() + 1 > width {
            last.pop();
        }
        last.push('…');
    }
    lines
}

/// "v0.2.0" en la esquina de abajo a la izquierda, si la onda no llega ahí.
fn draw_version(frame: &mut Frame, area: Rect) {
    let version = format!("v{}", crate::update::current());
    let width = version.len() as u16;
    if area.height >= 12 && area.width >= INPUT_W + 2 * (width + 2) {
        let corner = Rect::new(area.x + 1, area.bottom() - 1, width, 1);
        frame.render_widget(Paragraph::new(version.fg(gray(90))), corner);
    }
}

/// La ventana de versión nueva: pregunta, progreso o error.
fn draw_update_dialog(frame: &mut Frame, app: &App, state: &crate::update::State) {
    use crate::update::State;
    use ratatui::widgets::Clear;
    let screen = frame.area();
    let width = screen.width.saturating_sub(4).min(64);
    let height = 9.min(screen.height);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + screen.height.saturating_sub(height) / 2,
        width,
        height,
    );
    dim(frame);
    frame.render_widget(Clear, area);
    frame.buffer_mut().set_style(area, Style::new().bg(BG));
    let (title, hint) = match state {
        State::Available(_) => (
            tr("Versión nueva de vget"),
            tr(" ←→ elegir · Enter aceptar "),
        ),
        State::Downloading { .. } => (tr("Actualizando vget"), tr(" Esc cancelar ")),
        _ => (tr("No se pudo actualizar"), tr(" Enter cerrar ")),
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(gray(150)))
        .title(Line::from(format!(" {title} ").fg(WHITE).bold()))
        .title_bottom(Line::from(hint.fg(MUTED)).centered());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let room = usize::from(inner.width.saturating_sub(4));
    let row = |n: u16| Rect::new(inner.x + 2, inner.y + n, inner.width.saturating_sub(4), 1);
    match state {
        State::Available(release) => {
            let lines = [
                Line::from(vec![
                    tr("Hay una versión nueva: ").fg(TEXT),
                    format!("v{}", release.version).fg(WHITE).bold(),
                    format!(
                        "  ({})",
                        tf!("tienes la v{0}", 0 = crate::update::current())
                    )
                    .fg(MUTED),
                ]),
                Line::from(
                    ellipsis(
                        tr("¿Actualizar ahora? vget se cierra y vuelve a abrirse solo."),
                        room,
                    )
                    .fg(TEXT),
                ),
            ];
            for (n, line) in lines.into_iter().enumerate() {
                frame.render_widget(Paragraph::new(line), row(n as u16 + 1));
            }
            let labels = [tr("Sí"), tr("No")];
            let texts: Vec<String> = labels.iter().map(|l| format!("[ {l} ]")).collect();
            let total: u16 = texts.iter().map(|t| t.chars().count() as u16).sum::<u16>() + 4;
            let mut x = inner.x + inner.width.saturating_sub(total) / 2;
            let y = inner.y + 4;
            for (i, text) in texts.into_iter().enumerate() {
                let len = text.chars().count() as u16;
                let rect = Rect::new(x, y, len, 1).intersection(inner);
                let span = if i == app.update_choice.min(1) {
                    text.fg(WHITE).bg(gray(45)).bold()
                } else {
                    text.fg(TEXT)
                };
                frame.render_widget(Paragraph::new(Line::from(span)), rect);
                app.hit(rect, crate::app::Hit::UpdateButton(i));
                x += len + 4;
            }
        }
        State::Downloading { version, percent } => {
            let text = match percent {
                Some(p) => tf!("Descargando v{version}… {p} %", version = version, p = p),
                None => tf!("Descargando v{version}…", version = version),
            };
            frame.render_widget(Paragraph::new(text.fg(WHITE).bold()), row(1));
            let bar_w = usize::from(inner.width.saturating_sub(4));
            let filled = bar_w * usize::from(percent.unwrap_or(0)) / 100;
            let bar = Line::from(vec![
                "━".repeat(filled).fg(WHITE),
                "━".repeat(bar_w - filled).fg(gray(60)),
            ]);
            frame.render_widget(Paragraph::new(bar), row(3));
            frame.render_widget(
                Paragraph::new(tr("Se revisa su SHA-256 antes de instalarla.").fg(MUTED)),
                row(5),
            );
        }
        State::Failed { version, error } => {
            frame.render_widget(
                Paragraph::new(
                    tf!(
                        "vget v{0} no se instaló; sigues con esta versión.",
                        0 = version
                    )
                    .fg(WHITE)
                    .bold(),
                ),
                row(1),
            );
            for (n, line) in wrap(error, room, 3).into_iter().enumerate() {
                frame.render_widget(Paragraph::new(line.fg(TEXT)), row(n as u16 + 3));
            }
        }
        _ => {}
    }
}

fn draw_tips(frame: &mut Frame, area: Rect) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BORDER))
        .title(Line::from(format!(" {} ", tr("Consejos")).fg(WHITE).bold()).centered());
    let lines = vec![
        Line::from(tr("▸ Funciona con YouTube, TikTok, Instagram, Facebook,")),
        Line::from(tr("X, Twitch, Vimeo y muchas más plataformas.")),
        Line::from(tr(
            "▸ En las opciones, Espacio muestra todo lo que puedes elegir.",
        )),
        // Las terminales de macOS no usan Ctrl para el zoom.
        Line::from(if cfg!(target_os = "macos") {
            tr("▸ Haz zoom con Cmd + y Cmd -.")
        } else {
            tr("▸ Haz zoom con Ctrl + rueda del mouse, o con Ctrl + y Ctrl -.")
        }),
    ];
    frame.render_widget(Paragraph::new(lines).centered().block(block), area);
}

/// Oscurece todo lo dibujado, para que resalte la ventana que va encima.
pub(crate) fn dim(frame: &mut Frame) {
    fn darker(color: ratatui::style::Color) -> ratatui::style::Color {
        match color {
            ratatui::style::Color::Rgb(r, g, b) => {
                let f = |v: u8| (f64::from(v) * 0.3) as u8;
                ratatui::style::Color::Rgb(f(r), f(g), f(b))
            }
            _ => gray(40),
        }
    }
    let area = frame.area();
    let buf = frame.buffer_mut();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                let (fg, bg) = (cell.fg, cell.bg);
                cell.set_fg(darker(fg));
                if bg != ratatui::style::Color::Reset {
                    cell.set_bg(darker(bg).max_with(BG));
                }
            }
        }
    }
}

/// Para no oscurecer el fondo más que el fondo de la app.
trait MaxWith {
    fn max_with(self, other: ratatui::style::Color) -> ratatui::style::Color;
}

impl MaxWith for ratatui::style::Color {
    fn max_with(self, other: ratatui::style::Color) -> ratatui::style::Color {
        match (self, other) {
            (ratatui::style::Color::Rgb(a, ..), ratatui::style::Color::Rgb(b, ..)) if a < b => {
                other
            }
            _ => self,
        }
    }
}

/// Onda decorativa: la altura sale de sumar senos, no de audio real.
/// Para que reaccione al sonido, reemplaza `level` por los datos de una FFT.
pub(crate) fn draw_wave(frame: &mut Frame, area: Rect, t: f64) {
    const BLOCKS: [&str; 8] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let bars = (area.width + 1) / 2;
    if bars < 2 || area.height == 0 {
        return;
    }
    let start_x = area.x + (area.width - (bars * 2 - 1)) / 2;
    let buf = frame.buffer_mut();

    for i in 0..bars {
        let n = f64::from(i);
        let pos = n / f64::from(bars - 1);
        let level = 0.55
            + 0.22 * (t * 2.6 + n * 0.35).sin()
            + 0.16 * (t * 4.1 - n * 0.81).sin()
            + 0.10 * (t * 1.3 + n * 0.13).sin();
        // Más alta y clara en el centro, suave en los extremos.
        let envelope = 0.3 + 0.7 * (pos * std::f64::consts::PI).sin();
        let max = f64::from(area.height * 8);
        let eighths = ((level.clamp(0.0, 1.0) * envelope * max).round() as u16).max(1);

        for r in 0..area.height {
            let filled = eighths.saturating_sub(r * 8).min(8);
            if filled == 0 {
                break;
            }
            let fade = 1.0 - 0.5 * f64::from(r) / f64::from(area.height);
            let shade = (60.0 + 185.0 * envelope) * fade;
            if let Some(cell) = buf.cell_mut((start_x + i * 2, area.bottom() - 1 - r)) {
                cell.set_symbol(BLOCKS[usize::from(filled - 1)])
                    .set_fg(gray(shade as u8));
            }
        }
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.0} MB", bytes as f64 / 1_000_000.0)
}

#[cfg(test)]
mod tests {
    use crate::app::{App, Screen};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::time::{Duration, Instant};

    fn render(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| super::draw(f, app, 3.0)).unwrap();
        let buffer = terminal.backend().buffer();
        let w = usize::from(buffer.area.width);
        buffer
            .content
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{}{}", c.symbol(), if (i + 1) % w == 0 { "\n" } else { "" }))
            .collect()
    }

    #[test]
    fn loading_screens_show_the_logo() {
        let mut app = App::for_tests();
        app.screen = Screen::Searching(Instant::now() - Duration::from_secs(3));
        let big = render(&app, 100, 30);
        println!("{big}");
        assert!(big.contains("Consultando con yt-dlp"));
        assert!(big.contains('█'), "logo grande");
        let small = render(&app, 60, 12);
        println!("{small}");
        assert!(small.contains("V G E T"), "logo chico");
        app.screen = Screen::Updating(Instant::now() - Duration::from_secs(3));
        assert!(render(&app, 100, 30).contains("Buscando actualizaciones"));
    }

    #[test]
    fn new_version_asks_yes_or_no() {
        use crate::update::{Release, State};
        let mut app = App::for_tests();
        app.screen = Screen::Home;
        app.update.set(State::Available(Release {
            version: "9.9.9".into(),
            page: String::new(),
            asset: None,
        }));
        let screen = render(&app, 100, 30);
        println!("{screen}");
        assert!(screen.contains("Hay una versión nueva: v9.9.9"));
        assert!(screen.contains("[ Sí ]") && screen.contains("[ No ]"));
        app.update.set(State::Downloading {
            version: "9.9.9".into(),
            percent: Some(40),
        });
        let screen = render(&app, 100, 30);
        println!("{screen}");
        assert!(screen.contains("Descargando v9.9.9… 40 %"));
        assert!(render(&app, 40, 12).contains("Descargando"));
    }

    /// El crédito va bajo el logo y ninguna fila se corta, en cualquier idioma.
    #[test]
    fn every_language_fits() {
        use crate::i18n::{Lang, TEST_LANG};
        for (lang, credit, paste) in [
            (Lang::Es, "Hecho por Código Cristo", "Pega aquí"),
            (Lang::En, "Made by Código Cristo", "Paste your"),
            (Lang::Pt, "Feito por Código Cristo", "Cole aqui"),
            (Lang::Fr, "Fait par Código Cristo", "Collez ici"),
            (Lang::De, "Gemacht von Código Cristo", "Füge hier"),
        ] {
            TEST_LANG.set(Some(lang));
            let mut app = App::for_tests();
            let home = render(&app, 100, 34);
            assert!(home.contains(credit) && home.contains(paste), "{home}");
            app.settings = Some(crate::settings::SettingsForm::new(Default::default()));
            app.screen = Screen::Settings;
            let settings = render(&app, 112, 60);
            // La columna de nombres: 25 caracteres después del borde y el margen.
            for line in settings.lines().filter(|l| l.starts_with(" │  ")) {
                let label: String = line.chars().skip(4).take(25).collect();
                assert!(!label.trim_end().ends_with('…'), "{lang:?}: {line}");
            }
        }
        TEST_LANG.set(None);
    }

    #[test]
    fn ctrl_wheel_is_left_to_the_terminal() {
        use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
        let mut app = App::for_tests();
        let wheel = |modifiers| MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 1,
            row: 1,
            modifiers,
        };
        app.on_mouse(wheel(KeyModifiers::NONE));
        assert!(app.wants_mouse());
        app.on_mouse(wheel(KeyModifiers::CONTROL));
        assert!(!app.wants_mouse(), "suelto para el zoom");
    }
}
