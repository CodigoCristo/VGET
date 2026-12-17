mod app;
mod clipboard;
mod container;
mod cookies;
mod estimate;
mod folders;
mod form;
mod hw;
mod i18n;
mod media;
mod photos;
mod playlist;
mod probe;
mod process;
mod queue;
mod sample;
mod settings;
mod text;
mod theme;
mod tools;
mod ui;
mod update;

use crate::i18n::tf;
use std::io::{self, stdout};
use std::time::{Duration, Instant};

use ratatui::crossterm::cursor::{self, SetCursorStyle};
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event, KeyEventKind,
};
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use ratatui::crossterm::{execute, queue};
use ratatui::DefaultTerminal;

use app::App;

/// ~30 cuadros por segundo para la animación.
const FRAME: Duration = Duration::from_millis(33);

fn main() -> io::Result<()> {
    i18n::set(&settings::get().language);
    // `vget tools`: revisa y actualiza las herramientas sin abrir la interfaz.
    if std::env::args().nth(1).as_deref() == Some("tools") {
        return check_tools();
    }

    // Si vget falla, la terminal también queda como estaba. Va antes de `init`,
    // que encadena el suyo a este.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        release_terminal();
        report(info);
    }));
    let mut terminal = ratatui::init();
    // Algunas consolas antiguas de Windows no soportan esto, por eso se ignora el error.
    let _ = execute!(stdout(), EnableBracketedPaste);
    // Cursor fijo: como se reubica en cada cuadro, uno que parpadea se ve irregular.
    let _ = execute!(stdout(), SetCursorStyle::SteadyBar);

    let mut app = App::new();
    let result = run(&mut terminal, &mut app);
    // Al salir se cierran las descargas en curso.
    app.shutdown();

    release_terminal();
    // Los movimientos del mouse que ya venían en camino se descartan aquí; si
    // no, la terminal los escribiría en la línea de comandos.
    while event::poll(Duration::from_millis(30)).unwrap_or(false) {
        if event::read().is_err() {
            break;
        }
    }
    ratatui::restore();
    // Se cerró para instalar una versión nueva: se pone y se abre. Solo vuelve
    // si algo falló, y entonces sigue el ejecutable de antes.
    if let update::State::Ready(ready) = app.update.get() {
        if let Err(error) = update::install_and_restart(&ready) {
            eprintln!("{}", tf!("No se pudo actualizar vget: {e}", e = error));
        }
    }
    result
}

/// Apaga lo que vget enciende en la terminal. Sin esto, después de salir
/// seguiría enviando cada movimiento del mouse como texto ("35;51;5M").
fn release_terminal() {
    // Por separado: si una consola no soporta una, las otras se aplican igual.
    let _ = execute!(stdout(), DisableMouseCapture);
    let _ = execute!(stdout(), DisableBracketedPaste);
    let _ = execute!(stdout(), SetCursorStyle::DefaultUserShape);
}

fn run(terminal: &mut DefaultTerminal, app: &mut App) -> io::Result<()> {
    let mut mouse_on = false;
    let start = Instant::now();
    let mut last_frame = Instant::now();

    while !app.quit {
        app.tick();
        // El mouse se puede apagar en Ajustes (para seleccionar texto sin Shift).
        if app.wants_mouse() != mouse_on {
            mouse_on = app.wants_mouse();
            let _ = if mouse_on {
                execute!(stdout(), EnableMouseCapture)
            } else {
                execute!(stdout(), DisableMouseCapture)
            };
        }
        // La terminal muestra el cuadro completo de una vez, no a medio dibujar.
        // Las que no lo soportan simplemente lo ignoran.
        let _ = queue!(stdout(), BeginSynchronizedUpdate, cursor::Hide);
        terminal.draw(|frame| ui::draw(frame, app, start.elapsed().as_secs_f64()))?;
        let _ = execute!(stdout(), EndSynchronizedUpdate);

        // Procesa teclas sin frenar la animación.
        while event::poll(FRAME.saturating_sub(last_frame.elapsed()))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => app.on_key(key),
                Event::Paste(text) => app.on_paste(&text),
                Event::Mouse(mouse) => app.on_mouse(mouse),
                _ => {}
            }
            if app.quit || last_frame.elapsed() >= FRAME {
                break;
            }
        }
        last_frame = Instant::now();
    }
    Ok(())
}

/// Muestra en texto lo mismo que la interfaz: versiones locales y descargas.
fn check_tools() -> io::Result<()> {
    let dir = tools::tools_dir();
    println!("{}", tf!("Carpeta: {0}", 0 = dir.display()));
    let mut last: std::collections::HashMap<&str, tools::Row> = std::collections::HashMap::new();
    tools::run(&dir, &mut |component, change| {
        let mut row = tools::Row {
            component,
            local: None,
            latest: None,
            state: tools::State::Checking,
        };
        if let Some(previous) = last.get(&component.id()) {
            row = previous.clone();
        }
        change(&mut row);
        let line = match &row.state {
            tools::State::Checking => None,
            tools::State::UpToDate => Some(tf!(
                "✓ {0} {1} (última versión)",
                0 = component.label(),
                1 = row.local.as_deref().unwrap_or("?")
            )),
            tools::State::Downloading { done, total } => {
                // Solo cada 10 %.
                let pct = if *total > 0 { done * 100 / total } else { 0 };
                let prev = match last.get(&component.id()).map(|r: &tools::Row| &r.state) {
                    Some(tools::State::Downloading { done, total }) if *total > 0 => {
                        *done * 100 / *total
                    }
                    _ => 101,
                };
                (prev == 101 || pct / 10 != prev / 10).then(|| {
                    format!(
                        "↓ {} {} {pct}%",
                        component.label(),
                        row.latest.as_deref().unwrap_or("")
                    )
                })
            }
            tools::State::Installing => Some(tf!("… instalando {0}", 0 = component.label())),
            tools::State::Unverified(why) => Some(tf!(
                "! {0} {1} instalado, sin confirmar si es la última: {why}",
                0 = component.label(),
                1 = row.local.as_deref().unwrap_or("?"),
                why = why
            )),
            tools::State::Failed(why) => Some(format!("✕ {}: {why}", component.label())),
        };
        if let Some(line) = line {
            println!("{line}");
        }
        last.insert(component.id(), row);
    });
    Ok(())
}
