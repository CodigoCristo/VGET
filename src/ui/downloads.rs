//! Lista de descargas del inicio: título, progreso, velocidad, tiempo y estado.

use crate::i18n::{tf, tr};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};
use ratatui::Frame;

use super::ellipsis;
use crate::app::{App, Focus};
use crate::form::home_short;
use crate::queue::{Job, State};
use crate::theme::*;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
/// Fondo de la fila elegida.
const ROW_BG: Color = gray(30);

/// Anchos de columna según el espacio.
struct Columns {
    title: usize,
    bar: usize,
    speed: usize,
    eta: usize,
    status: usize,
}

impl Columns {
    fn for_width(width: usize) -> Self {
        // Prefijo (2) + espacios entre columnas.
        // Estado con lugar para "Descargando 12/73"; Falta para "1:02:03".
        let (bar, speed, eta, status) = if width >= 90 {
            (16, 11, 8, 22)
        } else if width >= 70 {
            (10, 10, 8, 19)
        } else if width >= 50 {
            (10, 0, 8, 17)
        } else {
            (8, 0, 0, 14)
        };
        let fixed = 2 + bar + 6 + speed + eta + status + 4;
        Self {
            title: width.saturating_sub(fixed).max(6),
            bar,
            speed,
            eta,
            status,
        }
    }
}

pub fn draw(frame: &mut Frame, area: Rect, app: &App, jobs: &[Job], t: f64) {
    let focused = app.focus == Focus::List;
    let running = jobs.iter().filter(|j| j.state.active()).count();
    let waiting = jobs.iter().filter(|j| j.state == State::Queued).count();
    let mut summary = Vec::new();
    if running > 0 {
        summary.push(tf!("{running} descargando", running = running));
    }
    if waiting > 0 {
        summary.push(tf!("{waiting} en cola", waiting = waiting));
    }
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if focused { gray(150) } else { BORDER }))
        .title(Line::from(
            format!(" {} ", tr("Descargas")).fg(WHITE).bold(),
        ));
    if !summary.is_empty() {
        block =
            block.title(Line::from(format!(" {} ", summary.join(" · ")).fg(MUTED)).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width < 10 {
        return;
    }

    if jobs.is_empty() {
        let y = inner.y + inner.height.saturating_sub(1) / 2;
        let text = if inner.width >= 56 {
            tr("Aún no hay descargas · pega un enlace arriba y presiona Enter")
        } else {
            tr("Aún no hay descargas")
        };
        frame.render_widget(
            Paragraph::new(text.fg(MUTED)).centered(),
            Rect::new(inner.x, y, inner.width, 1),
        );
        return;
    }

    let width = usize::from(inner.width.saturating_sub(2));
    let cols = Columns::for_width(width);
    let x = inner.x + 1;
    let row_w = inner.width.saturating_sub(2);

    // Encabezado, filas y, con el foco en la lista, una línea de detalle.
    let detail = focused && inner.height >= 4;
    let header = inner.height >= 3;
    let visible = usize::from(inner.height) - usize::from(header) - usize::from(detail);
    let selected = app.selected_index(jobs).unwrap_or(0);
    let offset = selected.saturating_sub(visible.saturating_sub(1));

    let mut y = inner.y;
    if header {
        let line = Line::from(vec![
            "  ".into(),
            pad(tr("Título"), cols.title).fg(MUTED),
            " ".into(),
            pad(tr("Progreso"), cols.bar + 6).fg(MUTED),
            " ".into(),
            pad(
                if cols.speed > 0 { tr("Velocidad") } else { "" },
                cols.speed,
            )
            .fg(MUTED),
            pad(if cols.eta > 0 { tr("Falta") } else { "" }, cols.eta).fg(MUTED),
            " ".into(),
            pad(tr("Estado"), cols.status).fg(MUTED),
        ]);
        frame.render_widget(Paragraph::new(line), Rect::new(x, y, row_w, 1));
        y += 1;
    }

    for (i, job) in jobs.iter().enumerate().skip(offset).take(visible) {
        let chosen = focused && i == selected;
        let area = Rect::new(inner.x, y, inner.width, 1);
        if chosen {
            frame.buffer_mut().set_style(area, Style::new().bg(ROW_BG));
        }
        let line = row(job, &cols, chosen, t);
        frame.render_widget(Paragraph::new(line), Rect::new(x, y, row_w, 1));
        app.hit(area, crate::app::Hit::Job(job.id));
        y += 1;
    }

    if detail {
        if let Some(job) = jobs.get(selected) {
            let text = match (&job.state, &job.file) {
                (State::Done, Some(file)) => tf!("Guardado en {0}", 0 = home_short(file)),
                (State::Failed(error), _) => error.clone(),
                _ => format!(
                    "{} → {}",
                    job.request.summary,
                    home_short(&job.request.folder)
                ),
            };
            let line = Line::from(ellipsis(&text, usize::from(row_w)).fg(MUTED));
            let bottom = inner.bottom() - 1;
            frame.render_widget(Paragraph::new(line), Rect::new(x, bottom, row_w, 1));
        }
    }
}

fn row(job: &Job, cols: &Columns, chosen: bool, t: f64) -> Line<'static> {
    let marker = if chosen {
        "› ".fg(WHITE).bold()
    } else {
        "  ".into()
    };
    let title_color = match job.state {
        State::Cancelled => MUTED,
        _ if chosen => WHITE,
        _ => TEXT,
    };
    let mut spans: Vec<Span<'static>> = vec![
        marker,
        pad(&ellipsis(&job.request.title, cols.title), cols.title).fg(title_color),
        " ".into(),
    ];
    spans.extend(bar(job, cols.bar));
    spans.push(" ".into());
    if cols.speed > 0 {
        let speed = job.speed.map(rate).unwrap_or_default();
        spans.push(pad(&speed, cols.speed).fg(TEXT));
    }
    if cols.eta > 0 {
        // En una lista, lo que falta para terminarla entera.
        let eta = if job.item.is_some() && job.state.active() {
            job.list_eta()
        } else {
            job.eta.filter(|_| job.state == State::Downloading)
        }
        .map(clock)
        .unwrap_or_default();
        spans.push(pad(&eta, cols.eta).fg(TEXT));
    }
    spans.push(" ".into());
    spans.push(status(job, cols.status, t));
    Line::from(spans)
}

/// Barra y porcentaje: "━━━━━━──────  39%".
fn bar(job: &Job, width: usize) -> Vec<Span<'static>> {
    let (fill_color, percent) = match job.state {
        // En una lista la barra es de la lista entera, no del video actual.
        State::Downloading | State::Processing(_) => {
            (WHITE, job.list_progress().or(job.percent).unwrap_or(0.0))
        }
        State::Done => (MUTED, 100.0),
        State::Queued | State::Failed(_) | State::Cancelled => (BORDER, job.percent.unwrap_or(0.0)),
    };
    let filled = ((percent / 100.0) * width as f64).round() as usize;
    let filled = filled.min(width);
    let label = match job.state {
        State::Queued => String::new(),
        _ => format!("{:>4.0}%", percent),
    };
    vec![
        "━".repeat(filled).fg(fill_color),
        "─".repeat(width - filled).fg(BORDER),
        format!("{label:>6}").fg(TEXT),
    ]
}

fn status(job: &Job, width: usize, t: f64) -> Span<'static> {
    let spin = SPINNER[(t * 12.0) as usize % SPINNER.len()];
    let (text, color, bold) = match &job.state {
        State::Queued => (tr("En cola").to_string(), MUTED, false),
        State::Downloading => {
            // En una lista, el video en el que va; si no, video y audio bajan
            // por separado y se ve en qué parte va.
            let part = match job.item {
                Some((index, count)) => format!(" {index}/{count}"),
                None if job.parts_done > 0 => format!(" {}/2", job.parts_done + 1),
                None => String::new(),
            };
            (
                tf!("{spin} Descargando{part}", spin = spin, part = part),
                WHITE,
                false,
            )
        }
        State::Processing(what) => {
            // Las conversiones de formato ya dicen su "n/total".
            let part = match job.item {
                Some((index, count)) if !what.contains('/') => format!(" {index}/{count}"),
                _ => String::new(),
            };
            (format!("{spin} {what}{part}"), WHITE, false)
        }
        State::Done if job.files.len() > 1 => (
            tf!("✓ Listo, {0} archivos", 0 = job.files.len()),
            TEXT,
            false,
        ),
        State::Done => (tr("✓ Listo").to_string(), TEXT, false),
        State::Failed(_) => (tr("✕ Error").to_string(), WHITE, true),
        State::Cancelled => (tr("Cancelado").to_string(), MUTED, false),
    };
    let span = pad(&ellipsis(&text, width), width).fg(color);
    if bold {
        span.bold()
    } else {
        span
    }
}

/// Rellena con espacios hasta `width` caracteres.
fn pad(text: &str, width: usize) -> String {
    let len = text.chars().count();
    if len >= width {
        text.chars().take(width).collect()
    } else {
        format!("{text}{}", " ".repeat(width - len))
    }
}

/// 20800000 → "19.8 MB/s"
fn rate(bytes: f64) -> String {
    if bytes >= 1_048_576.0 {
        format!("{:.1} MB/s", bytes / 1_048_576.0)
    } else {
        format!("{:.0} KB/s", bytes / 1024.0)
    }
}

/// 125 → "2:05"
fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "2026-12-13 01:46"
fn when(time: std::time::SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(time)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

/// "youtube.com" a partir del enlace.
fn site(url: &str) -> String {
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split(['/', '?'])
        .next()
        .unwrap_or("");
    host.trim_start_matches("www.")
        .trim_start_matches("m.")
        .to_string()
}

/// Datos de la descarga: (etiqueta, valor).
fn facts(job: &Job) -> Vec<(&'static str, String)> {
    let mut facts = vec![(tr("Formato"), job.request.summary.clone())];
    match &job.file {
        Some(file) => facts.push((tr("Archivo"), file.display().to_string())),
        None => facts.push((tr("Carpeta"), job.request.folder.display().to_string())),
    }
    if job.files.len() > 1 {
        facts.push((tr("Archivos"), tf!("{0} terminados", 0 = job.files.len())));
    }
    if let Some(frames) = &job.frames {
        facts.push((tr("Fotogramas"), frames.clone()));
    }
    if let Some(size) = job
        .file
        .as_ref()
        .and_then(|f| std::fs::metadata(f).ok())
        .map(|m| m.len())
    {
        facts.push((tr("Tamaño"), crate::media::size_label(size)));
    }
    facts.push((tr("Enlace"), job.request.url.clone()));
    facts.push((tr("Agregado"), when(job.added)));
    if let Some(finished) = job.finished {
        facts.push((tr("Terminado"), when(finished)));
    }
    if let State::Failed(error) = &job.state {
        facts.push((tr("Error"), error.clone()));
    }
    facts
}

/// Texto de los detalles de una descarga, para copiarlo.
pub fn details_text(job: &Job) -> String {
    let mut out = vec![format!("{} · {}", state_text(job), job.request.title)];
    for (label, value) in facts(job) {
        out.push(format!("{label}: {value}"));
    }
    if !job.log.is_empty() {
        out.push(String::new());
        out.push(tr("Registro:").into());
        out.extend(job.log.iter().cloned());
    }
    out.join("\n")
}

fn state_text(job: &Job) -> String {
    match &job.state {
        State::Queued => tr("En cola").into(),
        State::Downloading => match job.percent {
            Some(p) => tf!("Descargando {p}%", p = format!("{:.0}", p)),
            None => tr("Descargando").into(),
        },
        State::Processing(what) => what.clone(),
        State::Done => tr("Completado").into(),
        State::Failed(_) => tr("Error").into(),
        State::Cancelled => tr("Cancelado").into(),
    }
}

/// Ventana de detalles, como la de yt-dlp-tui: estado, título, botones,
/// datos y el registro de yt-dlp y FFmpeg (lo último abajo).
pub fn draw_details(
    frame: &mut Frame,
    screen: Rect,
    app: &App,
    job: &Job,
    details: &crate::app::Details,
) {
    use ratatui::widgets::Clear;
    let width = screen.width.saturating_sub(6).min(116);
    let height = screen.height.saturating_sub(4).max(10);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    app.hit(area, crate::app::Hit::Popup);
    frame.render_widget(Clear, area);
    frame.buffer_mut().set_style(area, Style::new().bg(BG));
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(gray(150)))
        .title(Line::from(format!(" {} ", tr("Detalles")).fg(WHITE).bold()))
        .title_bottom(
            Line::from(
                tr(" ←→ botón · Enter pulsar · ↑↓ RePág AvPág registro · Ctrl+Y copiar · Esc cerrar ")
                    .fg(MUTED),
            )
            .centered(),
        );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let x = inner.x + 1;
    let w = inner.width.saturating_sub(2);
    let room = usize::from(w).max(10);
    let mut y = inner.y;
    let bottom = inner.bottom();
    let line = |frame: &mut Frame, y: &mut u16, content: Line| {
        if *y < bottom {
            frame.render_widget(Paragraph::new(content), Rect::new(x, *y, w, 1));
            *y += 1;
        }
    };

    // Estado y aviso.
    let (mark, color) = match job.state {
        State::Done => ("✓ ", WHITE),
        State::Failed(_) => ("✕ ", WHITE),
        State::Cancelled => ("", MUTED),
        _ => ("", WHITE),
    };
    let mut head = vec![
        format!("{mark}{}", state_text(job)).fg(color).bold(),
        tr("   Esc cierra").fg(MUTED),
    ];
    if let Some(notice) = &details.notice {
        head.push(format!("   {notice}").fg(TEXT));
    }
    line(frame, &mut y, Line::from(head));
    for piece in wrap_hard(&job.request.title, room).into_iter().take(2) {
        line(frame, &mut y, Line::from(piece.fg(WHITE).bold()));
    }
    line(frame, &mut y, Line::from(site(&job.request.url).fg(MUTED)));

    // Botones, en tantas filas como hagan falta.
    let actions = crate::app::detail_actions(job);
    let mut bx = x;
    for (i, action) in actions.iter().enumerate() {
        let label = if *action == crate::app::DetailAction::Delete && details.confirm_delete {
            tr("¿Borrar? Enter otra vez")
        } else {
            action.label()
        };
        let text = format!("[ {label} ]");
        let len = text.chars().count() as u16;
        if bx + len > x + w && bx > x {
            bx = x;
            y += 1;
        }
        if y >= bottom {
            break;
        }
        let rect = Rect::new(bx, y, len, 1);
        let focused = i == details.button.min(actions.len() - 1);
        let span = if focused {
            text.fg(WHITE).bg(gray(45)).bold()
        } else {
            text.fg(TEXT)
        };
        frame.render_widget(Paragraph::new(Line::from(span)), rect);
        app.hit(rect, crate::app::Hit::Button(i));
        bx += len + 1;
    }
    y += 2;

    // Datos.
    let label_w = 12usize;
    for (label, value) in facts(job) {
        let color = if label == tr("Error") { WHITE } else { TEXT };
        for (n, piece) in wrap_hard(&value, room.saturating_sub(label_w))
            .into_iter()
            .enumerate()
        {
            let label = if n == 0 { label } else { "" };
            line(
                frame,
                &mut y,
                Line::from(vec![
                    format!("{label:<label_w$}").fg(MUTED),
                    piece.fg(color),
                ]),
            );
        }
    }

    // Registro: lo último abajo, desplazable hacia arriba.
    y += 1;
    if y + 2 > bottom {
        return;
    }
    line(
        frame,
        &mut y,
        Line::from(vec![
            tr("Registro").fg(WHITE).bold(),
            tr("   lo último de yt-dlp y FFmpeg").fg(MUTED),
        ]),
    );
    let mut log: Vec<(String, bool)> = Vec::new();
    for entry in &job.log {
        let strong = entry.starts_with("ERROR") || entry.starts_with("[vget]");
        for piece in wrap_hard(entry, room) {
            log.push((piece, strong));
        }
    }
    if log.is_empty() {
        line(
            frame,
            &mut y,
            Line::from(tr("Todavía no hay nada.").fg(MUTED)),
        );
        return;
    }
    let view = usize::from(bottom.saturating_sub(y));
    let max_scroll = log.len().saturating_sub(view);
    let scroll = details.scroll.min(max_scroll);
    let start = log.len().saturating_sub(view + scroll);
    for (text, strong) in log.iter().skip(start).take(view) {
        let span = text.clone().fg(if *strong { WHITE } else { MUTED });
        line(
            frame,
            &mut y,
            Line::from(if *strong { span.bold() } else { span }),
        );
    }
}

/// Parte el texto en líneas de `width` caracteres, sin perder nada
/// (las rutas y errores largos no tienen espacios donde cortar).
fn wrap_hard(text: &str, width: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    chars
        .chunks(width.max(1))
        .map(|c| c.iter().collect())
        .collect()
}
