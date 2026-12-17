use crate::i18n::{tf, tr};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::form::{Action, Form};
use crate::probe::{Probe, Session};
use crate::queue::{self, Job, State};
use crate::tools::{self, Component};

#[derive(Default, Clone, Copy, PartialEq)]
pub enum Screen {
    /// Campo del enlace y lista de descargas.
    #[default]
    Home,
    /// yt-dlp está leyendo el enlace.
    Searching(Instant),
    /// Elegir calidad, formato, etc.
    Options(Instant),
    /// yt-dlp no pudo leer el enlace.
    Failed(Instant),
    /// Buscando o instalando actualizaciones de las herramientas.
    Updating(Instant),
    /// Versiones y ubicación de las herramientas.
    Settings,
}

/// Dónde van las teclas en el inicio.
/// Qué hay debajo del mouse en una zona de la pantalla (se arma en cada cuadro).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Input,
    Job(u64),
    Field(crate::form::Field),
    Setting(crate::settings::Key),
    /// Opción `n` de la lista flotante abierta.
    Option(usize),
    /// Botón `n` de la ventana de detalles.
    Button(usize),
    /// El resto de la lista flotante (un clic ahí no la cierra).
    Popup,
    /// Botón de la ventana de versión nueva: 0 "Sí", 1 "No".
    UpdateButton(usize),
}

/// Botones de la ventana de detalles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DetailAction {
    Open,
    Folder,
    CopyLink,
    CopyDetails,
    Retry,
    Cancel,
    Remove,
    Delete,
}

impl DetailAction {
    pub fn label(self) -> &'static str {
        match self {
            DetailAction::Open => tr("Abrir archivo"),
            DetailAction::Folder => tr("Mostrar en carpeta"),
            DetailAction::CopyLink => tr("Copiar enlace"),
            DetailAction::CopyDetails => tr("Copiar detalles"),
            DetailAction::Retry => tr("Reintentar"),
            DetailAction::Cancel => tr("Cancelar"),
            DetailAction::Remove => tr("Quitar de la lista"),
            DetailAction::Delete => tr("Borrar archivo"),
        }
    }
}

/// Botones que tiene una descarga según cómo esté.
pub fn detail_actions(job: &Job) -> Vec<DetailAction> {
    use DetailAction::*;
    match job.state {
        State::Done if job.file.is_some() => {
            vec![Open, Folder, CopyLink, CopyDetails, Remove, Delete]
        }
        State::Done => vec![Folder, CopyLink, CopyDetails, Remove],
        State::Failed(_) | State::Cancelled => vec![Retry, CopyDetails, CopyLink, Folder, Remove],
        _ => vec![Cancel, Folder, CopyLink, CopyDetails],
    }
}

/// Ventana de detalles abierta (Espacio en la lista).
#[derive(Clone, Debug, PartialEq)]
pub struct Details {
    pub id: u64,
    /// Líneas desplazadas hacia arriba desde el final del registro.
    pub scroll: usize,
    pub button: usize,
    /// "Borrar archivo" pide confirmar con otro Enter.
    pub confirm_delete: bool,
    pub notice: Option<String>,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub enum Focus {
    #[default]
    Input,
    List,
}

pub struct App {
    pub input: crate::text::TextInput,
    pub status: Option<String>,
    pub screen: Screen,
    pub focus: Focus,
    pub quit: bool,
    /// Versiones locales y descargas de yt-dlp, ffmpeg y deno.
    pub tools: tools::Shared,
    /// Consulta a yt-dlp en marcha.
    probe: Option<Probe>,
    /// Error de la última consulta.
    pub error: Option<String>,
    /// Ese error se arregla con las cookies: Enter abre esa opción.
    session: Option<Session>,
    /// Ajustes se abrió por ese error: al elegir, se reintenta el enlace.
    fixing_session: bool,
    pub form: Option<Form>,
    pub queue: queue::Shared,
    /// Descarga elegida en la lista (por id, para que no salte al cambiar la lista).
    pub selected: Option<u64>,
    /// Se pidió salir con descargas en curso: otra vez para confirmar.
    confirm_quit: bool,
    /// Pantalla a la que se vuelve al terminar de buscar actualizaciones.
    after_update: Screen,
    /// GPU para convertir (se revisa cuando FFmpeg está listo).
    gpu: Option<crate::hw::Shared>,
    /// Zonas de la pantalla para el mouse; el dibujo las llena en cada cuadro.
    pub hits: std::cell::RefCell<Vec<(ratatui::layout::Rect, Hit)>>,
    /// Usar el mouse (se cambia en Ajustes con M).
    pub mouse: bool,
    /// Hasta cuándo el mouse queda para la terminal (ver `wants_mouse`).
    mouse_released: Option<Instant>,
    /// Pantalla de Ajustes abierta, con su borrador.
    pub settings: Option<crate::settings::SettingsForm>,
    /// Ventana de detalles de una descarga (Espacio en la lista): id y desplazamiento.
    pub details: Option<Details>,
    /// Versión nueva de vget en GitHub.
    pub update: crate::update::Shared,
    /// Botón elegido en la ventana de versión nueva: 0 "Sí", 1 "No".
    pub update_choice: usize,
}

impl App {
    pub fn new() -> Self {
        Self {
            input: Default::default(),
            status: None,
            // Al abrir, primero se revisan las herramientas.
            screen: Screen::Updating(Instant::now()),
            focus: Focus::default(),
            quit: false,
            tools: tools::start(),
            probe: None,
            error: None,
            session: None,
            fixing_session: false,
            form: None,
            queue: queue::new(),
            selected: None,
            confirm_quit: false,
            after_update: Screen::Home,
            gpu: None,
            hits: Default::default(),
            mouse: crate::settings::get().mouse,
            mouse_released: None,
            update: crate::update::start(),
            update_choice: 0,
            settings: None,
            details: None,
        }
    }

    /// Sin revisar herramientas ni red: para dibujar pantallas en los tests.
    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self {
            input: Default::default(),
            status: None,
            screen: Screen::Home,
            focus: Focus::default(),
            quit: false,
            tools: std::sync::Arc::new(std::sync::Mutex::new(tools::Tools {
                dir: Default::default(),
                rows: Vec::new(),
                finished: true,
            })),
            probe: None,
            error: None,
            session: None,
            fixing_session: false,
            form: None,
            queue: queue::new(),
            selected: None,
            confirm_quit: false,
            after_update: Screen::Home,
            gpu: None,
            hits: Default::default(),
            mouse: true,
            mouse_released: None,
            update: Default::default(),
            update_choice: 0,
            settings: None,
            details: None,
        }
    }

    /// El mouse es de vget: está activo en Ajustes y no se soltó para el zoom.
    pub fn wants_mouse(&self) -> bool {
        self.mouse
            && self
                .mouse_released
                .is_none_or(|until| Instant::now() >= until)
    }

    /// Guarda una zona clicable (la última que se agrega queda encima).
    pub fn hit(&self, area: ratatui::layout::Rect, hit: Hit) {
        self.hits.borrow_mut().push((area, hit));
    }

    fn hit_at(&self, column: u16, row: u16) -> Option<Hit> {
        let position = ratatui::layout::Position::new(column, row);
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|(area, _)| area.contains(position))
            .map(|(_, hit)| *hit)
    }

    pub fn on_mouse(&mut self, event: ratatui::crossterm::event::MouseEvent) {
        use ratatui::crossterm::event::{MouseButton, MouseEventKind};
        if !self.mouse {
            return;
        }
        // Ctrl + rueda es el zoom de la terminal. Si llega aquí es que ella no lo
        // hizo (Windows Terminal se lo pasa al programa): se suelta el mouse un
        // momento y los siguientes giros ya hacen zoom.
        if event.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(
                event.kind,
                MouseEventKind::ScrollDown | MouseEventKind::ScrollUp
            )
        {
            self.mouse_released = Some(Instant::now() + Duration::from_millis(1500));
            return;
        }
        let hit = self.hit_at(event.column, event.row);
        if self.update_dialog().is_some() {
            if let (MouseEventKind::Down(MouseButton::Left), Some(Hit::UpdateButton(index))) =
                (event.kind, hit)
            {
                self.update_choice = index;
                self.on_update_key(KeyCode::Enter);
            }
            return;
        }
        if let Some(details) = self.details.as_mut() {
            match (event.kind, hit) {
                (MouseEventKind::ScrollDown, _) => {
                    details.scroll = details.scroll.saturating_sub(1)
                }
                (MouseEventKind::ScrollUp, _) => details.scroll += 1,
                (MouseEventKind::Down(MouseButton::Left), Some(Hit::Button(index))) => {
                    let id = details.id;
                    if details.button != index {
                        details.confirm_delete = false;
                    }
                    details.button = index;
                    if let Some(job) = self.jobs().into_iter().find(|j| j.id == id) {
                        if let Some(action) = detail_actions(&job).get(index).copied() {
                            self.detail_action(&job, action);
                        }
                    }
                }
                (MouseEventKind::Down(MouseButton::Left), Some(Hit::Popup)) => {}
                (MouseEventKind::Down(MouseButton::Left), _) => self.details = None,
                _ => {}
            }
            return;
        }
        match event.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let down = event.kind == MouseEventKind::ScrollDown;
                match self.screen {
                    Screen::Options(_) => {
                        if let Some(form) = self.form.as_mut() {
                            form.wheel(down);
                        }
                    }
                    Screen::Settings => {
                        if let Some(form) = self.settings.as_mut() {
                            form.wheel(down);
                        }
                    }
                    Screen::Home if !self.jobs().is_empty() => {
                        self.focus = Focus::List;
                        self.on_list_key(if down { KeyCode::Down } else { KeyCode::Up }, false);
                    }
                    _ => {}
                }
            }
            MouseEventKind::Down(MouseButton::Left) => match self.screen {
                Screen::Options(_) => {
                    let Some(form) = self.form.as_mut() else {
                        return;
                    };
                    let popup =
                        form.chooser.is_some() || form.multi.is_some() || form.picker.is_some();
                    let action = match hit {
                        Some(Hit::Option(index)) => form.click_option(index),
                        Some(Hit::Popup) => Action::None,
                        _ if popup => {
                            form.close_popup();
                            Action::None
                        }
                        Some(Hit::Field(field)) => form.click(field),
                        _ => Action::None,
                    };
                    self.apply_form_action(action);
                }
                Screen::Home => match hit {
                    Some(Hit::Input) => self.focus = Focus::Input,
                    Some(Hit::Job(id)) => {
                        // Primer clic elige; el segundo abre lo descargado.
                        let again = self.focus == Focus::List && self.selected == Some(id);
                        self.focus = Focus::List;
                        self.selected = Some(id);
                        if again {
                            self.on_list_key(KeyCode::Enter, false);
                        }
                    }
                    _ => {}
                },
                Screen::Settings => {
                    let Some(form) = self.settings.as_mut() else {
                        return;
                    };
                    let effect = match hit {
                        Some(Hit::Option(index)) => {
                            form.click_option(index);
                            crate::settings::Effect::None
                        }
                        Some(Hit::Popup) => crate::settings::Effect::None,
                        _ if form.chooser.is_some() => {
                            form.chooser = None;
                            crate::settings::Effect::None
                        }
                        Some(Hit::Setting(key)) => form.click(key),
                        _ => crate::settings::Effect::None,
                    };
                    self.settings_effect(effect);
                }
                Screen::Failed(_) => {
                    self.error = None;
                    self.screen = Screen::Home;
                }
                _ => {}
            },
            _ => {}
        }
    }

    pub fn gpu(&self) -> crate::hw::Info {
        self.gpu
            .as_ref()
            .map(crate::hw::snapshot)
            .unwrap_or_default()
    }

    /// Copia del estado de las herramientas para dibujar este cuadro.
    pub fn tools(&self) -> tools::Tools {
        self.tools
            .lock()
            .map(|t| t.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    pub fn jobs(&self) -> Vec<Job> {
        queue::snapshot(&self.queue)
    }

    /// Posición en la lista de la descarga elegida.
    pub fn selected_index(&self, jobs: &[Job]) -> Option<usize> {
        let id = self.selected?;
        jobs.iter().position(|j| j.id == id)
    }

    /// Se llama en cada cuadro.
    pub fn tick(&mut self) {
        // Mide en segundo plano cuánto pesará la conversión elegida.
        if matches!(self.screen, Screen::Options(_)) {
            if let Some(form) = self.form.as_mut() {
                form.tick_sample();
            }
        }
        // La versión nueva ya está bajada y revisada: vget se cierra para
        // instalarla (ver main.rs) y se vuelve a abrir.
        if matches!(self.update.get(), crate::update::State::Ready(_)) {
            self.quit = true;
            return;
        }
        if let Some(answer) = self.probe.as_ref().and_then(Probe::poll) {
            self.probe = None;
            match answer {
                Ok(info) => {
                    let ffmpeg = tools::executable("ffmpeg").is_some();
                    self.form = Some(Form::new(info, self.gpu(), ffmpeg));
                    self.screen = Screen::Options(Instant::now());
                }
                Err(error) => {
                    self.session = Session::of(&error);
                    self.error = Some(match self.session {
                        _ if crate::cookies::is_problem(&error) => error,
                        Some(session) => session.text().into(),
                        None => error,
                    });
                    self.screen = Screen::Failed(Instant::now());
                }
            }
        }
        if matches!(self.screen, Screen::Updating(_)) && self.tools().finished {
            self.finish_update();
        }
        // La GPU se revisa una vez, cuando FFmpeg ya está instalado.
        if self.gpu.is_none() && self.tools().finished {
            self.gpu = Some(crate::hw::start(tools::executable("ffmpeg")));
        }
        if self.settings.is_some() {
            let context = crate::settings::Context {
                tools: Some(self.tools()),
                gpu: self.gpu(),
            };
            if let Some(form) = self.settings.as_mut() {
                form.context = context;
            }
        }
        if let Some(form) = self.form.as_mut() {
            form.hw = self
                .gpu
                .as_ref()
                .map(crate::hw::snapshot)
                .unwrap_or_default();
        }
        queue::pump(&self.queue);
        // Si la elegida desapareció, se elige otra.
        let jobs = self.jobs();
        if self.selected_index(&jobs).is_none() {
            self.selected = jobs.last().map(|j| j.id);
        }
        if jobs.is_empty() && self.focus == Focus::List {
            self.focus = Focus::Input;
        }
    }

    fn apply_form_action(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::Reanalyze(whole) => {
                // "Este enlace": solo el video o la lista entera.
                let url = self
                    .form
                    .as_ref()
                    .map(|f| f.info.url.clone())
                    .unwrap_or_default();
                self.form = None;
                self.probe = Some(Probe::start(&url, whole));
                self.screen = Screen::Searching(Instant::now());
            }
            Action::Cancel => {
                self.form = None;
                self.screen = Screen::Home;
            }
            Action::Submit(request, now) => {
                let title = request.title.clone();
                let id = queue::add(&self.queue, request, now);
                self.selected = Some(id);
                self.form = None;
                self.input.clear();
                self.screen = Screen::Home;
                self.focus = Focus::Input;
                self.status = Some(if now {
                    tf!("Descargando: {title}", title = title)
                } else {
                    tf!("En la cola: {title}", title = title)
                });
            }
        }
    }

    /// Vuelve de la pantalla de actualización; si algo falló, lo avisa.
    fn finish_update(&mut self) {
        self.screen = self.after_update;
        let tools = self.tools();
        let failed: Vec<&str> = tools
            .rows
            .iter()
            .filter(|row| matches!(row.state, tools::State::Failed(_)))
            .map(|row| row.component.label())
            .collect();
        if !failed.is_empty() && self.screen == Screen::Home {
            self.status = Some(tf!(
                "No se pudo instalar {0} · S para ver Ajustes",
                0 = failed.join(", ")
            ));
        }
    }

    /// Vuelve a buscar actualizaciones, con la pantalla de carga.
    fn check_updates(&mut self) {
        if !self.tools().finished {
            self.screen = Screen::Updating(Instant::now());
        } else if self.jobs().iter().any(|j| j.state.active()) {
            self.status = Some(tr("Espera a que terminen las descargas para actualizar").into());
        } else {
            self.tools = tools::start();
            self.after_update = Screen::Settings;
            self.screen = Screen::Updating(Instant::now());
        }
    }

    pub fn open_settings(&mut self) {
        self.status = None;
        if self.settings.is_none() {
            self.settings = Some(crate::settings::SettingsForm::new(crate::settings::get()));
        }
        self.screen = Screen::Settings;
    }

    /// Abre Ajustes con la lista de navegadores ya desplegada.
    fn fix_session(&mut self) {
        use crate::settings::Key;
        self.error = None;
        self.settings = None;
        self.open_settings();
        self.fixing_session = true;
        if let Some(form) = self.settings.as_mut() {
            form.focus = Key::CookieBrowser;
            form.activate(Key::CookieBrowser);
        }
    }

    fn settings_effect(&mut self, effect: crate::settings::Effect) {
        use crate::settings::Effect;
        let mut effect = effect;
        if self.fixing_session && effect == Effect::None {
            if let Some(form) = self.settings.as_mut() {
                // Vino solo a esto: elegir el navegador ya guarda.
                if form.draft.cookie_browser != form.saved.cookie_browser {
                    effect = form.save();
                }
            }
        }
        if self.fixing_session && effect == Effect::Saved {
            self.fixing_session = false;
            self.settings = None;
            self.mouse = crate::settings::get().mouse;
            self.screen = Screen::Home;
            self.search();
            return;
        }
        match effect {
            Effect::None => {}
            Effect::Leave => {
                self.fixing_session = false;
                self.settings = None;
                self.status = None;
                self.screen = Screen::Home;
            }
            Effect::Saved => self.mouse = crate::settings::get().mouse,
            Effect::CheckUpdates => {
                self.check_updates();
                if let Some(status) = self.status.take() {
                    if let Some(form) = self.settings.as_mut() {
                        form.notice = Some(status);
                    }
                }
            }
            Effect::OpenTools => {
                let dir = self.tools().dir;
                let _ = std::fs::create_dir_all(&dir);
                self.open(&dir);
            }
        }
    }

    /// La ventana de versión nueva, si va encima ahora. Pregunta solo al inicio
    /// o en la pantalla principal, y nunca con descargas en curso (se cortarían).
    pub fn update_dialog(&self) -> Option<crate::update::State> {
        use crate::update::State;
        let state = self.update.get();
        match state {
            State::Available(_) => {
                let calm = matches!(self.screen, Screen::Home | Screen::Updating(_))
                    && self.details.is_none()
                    && !self.jobs().iter().any(|j| j.state.active());
                calm.then_some(state)
            }
            State::Downloading { .. } | State::Failed { .. } => Some(state),
            _ => None,
        }
    }

    fn on_update_key(&mut self, code: KeyCode) {
        use crate::update::State;
        match self.update.get() {
            State::Available(_) => match code {
                KeyCode::Left
                | KeyCode::Right
                | KeyCode::Tab
                | KeyCode::BackTab
                | KeyCode::Char('h')
                | KeyCode::Char('l') => self.update_choice = 1 - self.update_choice.min(1),
                KeyCode::Char('s' | 'S' | 'y' | 'Y') => self.update.accept(),
                KeyCode::Char('n' | 'N') | KeyCode::Esc => self.update.decline(),
                KeyCode::Enter if self.update_choice == 0 => self.update.accept(),
                KeyCode::Enter => self.update.decline(),
                _ => {}
            },
            State::Downloading { .. } if code == KeyCode::Esc => self.update.decline(),
            State::Failed { .. } if matches!(code, KeyCode::Enter | KeyCode::Esc) => {
                self.update.set(State::Declined)
            }
            _ => {}
        }
    }

    pub fn shutdown(&self) {
        queue::shutdown(&self.queue);
    }

    pub fn on_key(&mut self, key: KeyEvent) {
        // En Windows, AltGr llega como Ctrl+Alt: no debe contar como atajo.
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        if ctrl && key.code == KeyCode::Char('c') {
            self.request_quit();
            return;
        }
        let confirming = std::mem::take(&mut self.confirm_quit);

        if self.update_dialog().is_some() {
            self.on_update_key(key.code);
            return;
        }
        if self.details.is_some() && self.screen == Screen::Home {
            self.on_details_key(key, ctrl);
            return;
        }
        match self.screen {
            Screen::Home => match self.focus {
                Focus::Input => self.on_input_key(key, ctrl, confirming),
                Focus::List => self.on_list_key(key.code, confirming),
            },
            Screen::Searching(_) => {
                if key.code == KeyCode::Esc {
                    // Soltar la consulta cierra yt-dlp.
                    self.probe = None;
                    self.screen = Screen::Home;
                }
            }
            Screen::Options(_) => {
                let Some(form) = self.form.as_mut() else {
                    self.screen = Screen::Home;
                    return;
                };
                let action = form.on_key(key);
                self.apply_form_action(action);
            }
            Screen::Updating(_) => {
                // Sigue en segundo plano.
                if key.code == KeyCode::Esc {
                    self.screen = self.after_update;
                }
            }
            Screen::Settings => {
                let Some(form) = self.settings.as_mut() else {
                    self.screen = Screen::Home;
                    return;
                };
                let effect = form.on_key(key);
                self.settings_effect(effect);
            }
            Screen::Failed(_) => match key.code {
                KeyCode::Enter if self.session.is_some() => self.fix_session(),
                // El enlace queda escrito para corregirlo.
                KeyCode::Enter | KeyCode::Esc | KeyCode::Backspace => {
                    self.error = None;
                    self.screen = Screen::Home;
                }
                _ => {}
            },
        }
    }

    fn on_input_key(&mut self, key: KeyEvent, ctrl: bool, confirming: bool) {
        match key.code {
            KeyCode::Esc => {
                if confirming {
                    self.quit = true;
                } else {
                    self.request_quit();
                }
            }
            KeyCode::Tab | KeyCode::Down if !self.jobs().is_empty() => {
                self.focus = Focus::List;
                self.status = None;
            }
            // Ctrl+Y copia el enlace; Ctrl+V pega desde el portapapeles.
            KeyCode::Char('y') if ctrl => {
                if !self.input.is_empty() {
                    crate::clipboard::copy(&self.input.value());
                    self.status = Some(tr("Enlace copiado").into());
                }
            }
            KeyCode::Char('v') if ctrl => {
                if let Some(text) = crate::clipboard::paste() {
                    self.input.insert_str(text.trim());
                    self.status = None;
                }
            }
            // Con el campo vacío, S abre Ajustes (un enlace nunca empieza con s).
            KeyCode::Char('s') | KeyCode::Char('S') if self.input.is_empty() && !ctrl => {
                self.status = None;
                self.open_settings();
            }
            KeyCode::Enter => self.search(),
            _ => {
                if self.input.handle_key(key) {
                    self.status = None;
                }
            }
        }
    }

    pub fn on_list_key(&mut self, code: KeyCode, confirming: bool) {
        let jobs = self.jobs();
        let index = self.selected_index(&jobs);
        let job = index.map(|i| &jobs[i]);
        self.status = None;
        match code {
            KeyCode::Tab | KeyCode::Esc if !confirming => self.focus = Focus::Input,
            KeyCode::Esc => self.quit = true,
            KeyCode::Up | KeyCode::Char('k') => {
                if let Some(i) = index {
                    if i == 0 {
                        self.focus = Focus::Input;
                    } else {
                        self.selected = Some(jobs[i - 1].id);
                    }
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Some(next) = index.and_then(|i| jobs.get(i + 1)) {
                    self.selected = Some(next.id);
                }
            }
            KeyCode::Home => self.selected = jobs.first().map(|j| j.id),
            KeyCode::End => self.selected = jobs.last().map(|j| j.id),
            KeyCode::Delete | KeyCode::Char('x') | KeyCode::Char('d') => {
                if let Some(job) = job {
                    // Al quitar una, se elige la siguiente.
                    if job.state.finished() {
                        let next = jobs.get(index.unwrap_or(0) + 1).or_else(|| {
                            index
                                .and_then(|i| i.checked_sub(1))
                                .and_then(|i| jobs.get(i))
                        });
                        self.selected = next.map(|j| j.id);
                    }
                    queue::cancel_or_remove(&self.queue, job.id);
                }
            }
            KeyCode::Char('r') => {
                if let Some(job) = job {
                    queue::retry(&self.queue, job.id);
                }
            }
            KeyCode::Char('c') => queue::clear_finished(&self.queue),
            KeyCode::Char(' ') => {
                if let Some(job) = job {
                    self.details = Some(Details {
                        id: job.id,
                        scroll: 0,
                        button: 0,
                        confirm_delete: false,
                        notice: None,
                    });
                }
            }
            KeyCode::Char('s') => self.open_settings(),
            KeyCode::Enter => {
                if let Some(job) = job {
                    match (&job.state, &job.file) {
                        (State::Done, Some(file)) => self.open(file),
                        (State::Done, None) => self.open(&job.request.folder),
                        (State::Failed(error), _) => self.status = Some(error.clone()),
                        _ => {}
                    }
                }
            }
            KeyCode::Char('o') => {
                if let Some(job) = job {
                    self.open(&job.request.folder.clone());
                }
            }
            // Escribir o pegar vuelve al campo del enlace.
            KeyCode::Char(c) if !c.is_ascii_alphabetic() || c.is_ascii_uppercase() => {
                self.focus = Focus::Input;
                self.input.insert_str(&c.to_string());
            }
            _ => {}
        }
    }

    /// Teclas con la ventana de detalles abierta.
    fn on_details_key(&mut self, key: KeyEvent, ctrl: bool) {
        let Some(details) = self.details.as_mut() else {
            return;
        };
        let Some(job) = queue::snapshot(&self.queue)
            .into_iter()
            .find(|j| j.id == details.id)
        else {
            self.details = None;
            return;
        };
        let actions = detail_actions(&job);
        let count = actions.len().max(1);
        if !matches!(key.code, KeyCode::Enter) {
            details.confirm_delete = false;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char(' ') | KeyCode::Char('q') => self.details = None,
            KeyCode::Right | KeyCode::Tab | KeyCode::Char('l') => {
                details.button = (details.button + 1) % count
            }
            KeyCode::Left | KeyCode::BackTab | KeyCode::Char('h') => {
                details.button = (details.button + count - 1) % count
            }
            KeyCode::Up | KeyCode::Char('k') => details.scroll += 1,
            KeyCode::Down | KeyCode::Char('j') => details.scroll = details.scroll.saturating_sub(1),
            KeyCode::PageUp => details.scroll += 10,
            KeyCode::PageDown => details.scroll = details.scroll.saturating_sub(10),
            KeyCode::Home => details.scroll = usize::MAX / 2,
            KeyCode::End => details.scroll = 0,
            KeyCode::Char('y') if ctrl => self.detail_action(&job, DetailAction::CopyDetails),
            KeyCode::Enter => {
                if let Some(action) = actions.get(details.button.min(count - 1)).copied() {
                    self.detail_action(&job, action);
                }
            }
            _ => {}
        }
    }

    /// Lo que hace cada botón de la ventana de detalles.
    pub fn detail_action(&mut self, job: &Job, action: DetailAction) {
        let notice = |app: &mut Self, text: &str| {
            if let Some(details) = app.details.as_mut() {
                details.notice = Some(text.to_string());
            }
        };
        match action {
            DetailAction::Open => {
                if let Some(file) = job.file.clone() {
                    self.open(&file);
                }
            }
            DetailAction::Folder => {
                let folder = job
                    .file
                    .as_ref()
                    .and_then(|f| f.parent().map(std::path::Path::to_path_buf))
                    .unwrap_or_else(|| job.request.folder.clone());
                self.open(&folder);
            }
            DetailAction::CopyLink => {
                crate::clipboard::copy(&job.request.url);
                notice(self, tr("Enlace copiado"));
            }
            DetailAction::CopyDetails => {
                crate::clipboard::copy(&crate::ui::details_text(job));
                notice(self, tr("Detalles copiados (incluye el registro)"));
            }
            DetailAction::Retry => {
                queue::retry(&self.queue, job.id);
                self.details = None;
            }
            DetailAction::Cancel => {
                queue::cancel_or_remove(&self.queue, job.id);
                notice(self, tr("Cancelando…"));
            }
            DetailAction::Remove => {
                if job.state.finished() {
                    queue::cancel_or_remove(&self.queue, job.id);
                    self.details = None;
                }
            }
            DetailAction::Delete => {
                let confirmed = self.details.as_ref().is_some_and(|d| d.confirm_delete);
                if !confirmed {
                    if let Some(details) = self.details.as_mut() {
                        details.confirm_delete = true;
                        details.notice =
                            Some(tr("Enter otra vez para borrar el archivo del disco").into());
                    }
                    return;
                }
                let mut files = job.files.clone();
                if let Some(file) = &job.file {
                    if !files.contains(file) {
                        files.push(file.clone());
                    }
                }
                let deleted = files
                    .iter()
                    .filter(|f| std::fs::remove_file(f).is_ok())
                    .count();
                // La carpeta de las fotos se va con ellas, solo si quedó vacía.
                if !job.request.photos.is_empty() {
                    if let Some(folder) = job.file.as_ref().and_then(|f| f.parent()) {
                        let _ = std::fs::remove_dir(folder);
                    }
                }
                queue::cancel_or_remove(&self.queue, job.id);
                self.details = None;
                self.status = Some(if deleted > 0 {
                    tf!("Archivo borrado: {0}", 0 = job.request.title)
                } else {
                    tr("No se pudo borrar el archivo (¿ya no existe?)").into()
                });
            }
        }
    }

    fn open(&mut self, path: &std::path::Path) {
        if let Err(error) = crate::process::open(path) {
            self.status = Some(error);
        }
    }

    fn request_quit(&mut self) {
        let active = self
            .jobs()
            .iter()
            .filter(|j| j.state.active() || j.state == State::Queued)
            .count();
        if active == 0 || self.confirm_quit {
            self.quit = true;
        } else {
            self.confirm_quit = true;
            self.status = Some(if active == 1 {
                tr("1 descarga sin terminar · Esc otra vez para salir y cancelar").to_string()
            } else {
                tf!(
                    "{active} descargas sin terminar · Esc otra vez para salir y cancelar",
                    active = active
                )
            });
        }
    }

    pub fn on_paste(&mut self, text: &str) {
        match self.screen {
            Screen::Home => {
                self.focus = Focus::Input;
                self.input.insert_str(text.trim());
                self.status = None;
            }
            Screen::Options(_) => {
                if let Some(form) = self.form.as_mut() {
                    form.on_paste(text);
                }
            }
            Screen::Settings => {
                if let Some(form) = self.settings.as_mut() {
                    form.on_paste(text);
                }
            }
            _ => {}
        }
    }

    fn search(&mut self) {
        let url = self.input.value();
        let url = url.trim();
        if url.is_empty() {
            self.status = Some(tr("Primero pega un enlace").to_string());
        } else if !(url.starts_with("http://") || url.starts_with("https://")) {
            self.status = Some(tr("El enlace debe empezar con http:// o https://").to_string());
        } else if !self.tools().row(Component::YtDlp).usable() {
            self.status = Some(tr("yt-dlp todavía se está preparando").to_string());
        } else {
            self.status = None;
            self.error = None;
            self.probe = Some(Probe::start(url, false));
            self.screen = Screen::Searching(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_on_a_session_error_opens_the_browser_list() {
        let mut app = App::for_tests();
        app.screen = Screen::Failed(Instant::now());
        app.session = Some(Session::Needed);
        app.on_key(KeyEvent::from(KeyCode::Enter));
        assert!(app.screen == Screen::Settings);
        let form = app.settings.as_ref().unwrap();
        assert_eq!(form.focus, crate::settings::Key::CookieBrowser);
        assert!(form.chooser.is_some(), "la lista ya está abierta");
        // Sin elegir nada, Esc cierra la lista y después Ajustes.
        app.on_key(KeyEvent::from(KeyCode::Esc));
        app.on_key(KeyEvent::from(KeyCode::Esc));
        assert!(app.screen == Screen::Home);
        assert!(!app.fixing_session);

        // Cualquier otro error vuelve al enlace.
        app.screen = Screen::Failed(Instant::now());
        app.session = None;
        app.on_key(KeyEvent::from(KeyCode::Enter));
        assert!(app.screen == Screen::Home);
    }
}
