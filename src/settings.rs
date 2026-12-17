//! Ajustes que se guardan entre sesiones: valores por defecto de las
//! descargas, la red, programas propios y el mouse. Se guardan en
//! `~/.config/vget/ajustes.json` (o donde diga `VGET_CONFIG_DIR`).
//!
//! La pantalla de Ajustes edita un borrador: nada cambia hasta Ctrl+S.

use crate::i18n::{self, tf, tr, Lang};
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};

use crate::form::{expand_home, home_short, Opt};
use crate::text::TextInput;

/// Calidades de video, de mayor a menor. Las usan Ajustes y el formulario
/// (el índice es el mismo en los dos); el ajuste se guarda por su clave.
pub const QUALITIES: [(&str, &str); 8] = [
    ("best", "Mejor disponible"),
    ("4320", "Hasta 4320p (8K)"),
    ("2160", "Hasta 2160p (4K)"),
    ("1440", "Hasta 1440p (2K)"),
    ("1080", "Hasta 1080p (Full HD)"),
    ("720", "Hasta 720p (HD)"),
    ("480", "Hasta 480p"),
    ("single", "Un solo archivo con video y audio, sin unir"),
];

/// Mismo orden que "Nombre de archivo" en las opciones avanzadas (sin el de listas).
pub const FILE_NAMES: [&str; 4] = [
    "Título",
    "Título [ID del video]",
    "Autor - Título",
    "Fecha de subida Título",
];

/// De dónde sale la sesión (ver `cookies.rs`): rookie lee los navegadores.
const BROWSERS: [(&str, &str); 11] = [
    (crate::cookies::AUTO, "Automático"),
    (crate::cookies::NONE, "Ninguno"),
    ("brave", "Brave"),
    ("chrome", "Chrome"),
    ("chromium", "Chromium"),
    ("edge", "Edge"),
    ("firefox", "Firefox"),
    ("opera", "Opera"),
    ("safari", "Safari"),
    ("vivaldi", "Vivaldi"),
    ("whale", "Whale"),
];

/// Destinos de `--impersonate` (curl_cffi viene dentro de yt-dlp).
const IMPERSONATE: [(&str, &str); 6] = [
    ("", "No"),
    ("chrome", "Chrome"),
    ("edge", "Edge"),
    ("safari", "Safari"),
    ("firefox", "Firefox"),
    ("tor", "Tor Browser"),
];

const TIMEOUTS: [(u32, &str); 4] = [
    (0, "Normal (20 segundos)"),
    (10, "10 segundos"),
    (60, "1 minuto"),
    (180, "3 minutos"),
];

const PAUSES: [(u32, &str); 4] = [
    (0, "Sin pausa"),
    (1, "1 segundo"),
    (3, "3 segundos"),
    (10, "10 segundos"),
];

const CHUNKS: [(u32, &str); 3] = [(0, "No"), (10, "Partes de 10 MB"), (50, "Partes de 50 MB")];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Carpeta de descarga por defecto ("~/Descargas" o una ruta absoluta).
    pub folder: String,
    /// Índice de `FILE_NAMES`.
    pub file_name: usize,
    /// Solo audio por defecto.
    pub audio: bool,
    /// Clave de `QUALITIES`.
    pub quality: String,
    /// Descargas a la vez (1 a 4).
    pub parallel: u8,
    /// Fecha del archivo: la de la descarga en vez de la de subida.
    pub download_time: bool,
    pub retries: u8,
    pub fragment_retries: u8,
    /// "5M", "750K"… vacío: sin límite.
    pub rate_limit: String,
    pub proxy: String,
    pub cookie_browser: String,
    pub cookie_file: String,
    pub impersonate: String,
    /// "" automático, "never" desactivado, o un país de dos letras.
    pub region: String,
    /// 0 automático, 4 o 6.
    pub ip: u8,
    /// Segundos; 0 es lo normal de yt-dlp.
    pub timeout: u32,
    pub sleep_requests: u32,
    pub chunk_mb: u32,
    /// Vacío: lo normal de yt-dlp (3).
    pub extractor_retries: String,
    pub legacy: bool,
    /// Programas propios; vacío usa los que instala vget.
    pub yt_dlp: String,
    pub ffmpeg: String,
    pub deno: String,
    pub mouse: bool,
    /// Vacío: el del sistema; si no, "es", "en", "pt", "fr" o "de".
    pub language: String,
}

impl Default for Settings {
    fn default() -> Self {
        let folder = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        Self {
            folder: home_short(&folder),
            file_name: 0,
            audio: false,
            quality: "best".into(),
            parallel: 2,
            download_time: false,
            retries: 10,
            fragment_retries: 10,
            rate_limit: String::new(),
            proxy: String::new(),
            cookie_browser: String::new(),
            cookie_file: String::new(),
            impersonate: String::new(),
            region: String::new(),
            ip: 0,
            timeout: 0,
            sleep_requests: 0,
            chunk_mb: 0,
            extractor_retries: String::new(),
            legacy: false,
            yt_dlp: String::new(),
            ffmpeg: String::new(),
            deno: String::new(),
            mouse: true,
            language: String::new(),
        }
    }
}

fn config_path() -> PathBuf {
    let dir = std::env::var_os("VGET_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::config_dir().unwrap_or_default().join("vget"));
    dir.join("ajustes.json")
}

static CURRENT: OnceLock<RwLock<Settings>> = OnceLock::new();

fn current() -> &'static RwLock<Settings> {
    CURRENT.get_or_init(|| RwLock::new(Settings::load()))
}

/// Los ajustes guardados.
pub fn get() -> Settings {
    current()
        .read()
        .map(|s| s.clone())
        .unwrap_or_else(|e| e.into_inner().clone())
}

/// Guarda en disco y los deja en uso.
pub fn save(settings: Settings) -> Result<(), String> {
    settings.write()?;
    i18n::set(&settings.language);
    if let Ok(mut slot) = current().write() {
        *slot = settings;
    }
    Ok(())
}

impl Settings {
    fn load() -> Self {
        std::fs::read_to_string(config_path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn write(&self) -> Result<(), String> {
        let path = config_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| tf!("No se pudo crear la carpeta: {e}", e = e))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, text).map_err(|e| tf!("No se pudo guardar: {e}", e = e))?;
        std::fs::rename(&temp, &path).map_err(|e| tf!("No se pudo guardar: {e}", e = e))
    }

    /// Se usan siempre las cookies de un navegador elegido o de un archivo.
    pub fn has_session(&self) -> bool {
        let browser = self.cookie_browser.as_str();
        let chosen = browser != crate::cookies::AUTO && browser != crate::cookies::NONE;
        chosen || !self.cookie_file.trim().is_empty()
    }

    /// Ni archivo ni navegador elegido: vget busca la sesión si hace falta.
    pub fn automatic_session(&self) -> bool {
        self.cookie_browser == crate::cookies::AUTO && self.cookie_file.trim().is_empty()
    }

    /// El archivo de cookies se usa (no hay un navegador elegido).
    fn uses_cookie_file(&self) -> bool {
        let browser = self.cookie_browser.as_str();
        browser == crate::cookies::AUTO || browser == crate::cookies::NONE
    }

    pub fn folder_path(&self) -> PathBuf {
        crate::folders::resolve(&self.folder)
    }

    pub fn quality_index(&self) -> usize {
        QUALITIES
            .iter()
            .position(|(key, _)| *key == self.quality)
            .unwrap_or(0)
    }

    /// Programa propio para `base` ("yt-dlp", "ffmpeg", "ffprobe" o "deno").
    /// FFprobe se toma de la misma carpeta que el FFmpeg propio.
    pub fn custom_tool(&self, base: &str) -> Option<PathBuf> {
        let path = match base {
            "yt-dlp" => &self.yt_dlp,
            "ffmpeg" | "ffprobe" => &self.ffmpeg,
            "deno" => &self.deno,
            _ => return None,
        };
        if path.trim().is_empty() {
            return None;
        }
        let path = expand_home(path.trim());
        let path = if base == "ffprobe" {
            path.with_file_name(crate::tools::executable_name("ffprobe"))
        } else {
            path
        };
        Some(path).filter(|p| p.is_file())
    }

    /// Red: se usa al analizar y al descargar. La sesión va aparte (`cookies.rs`).
    pub fn network_args(&self) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
        let mut pair = |flag: &str, value: String| {
            args.push(flag.into());
            args.push(value);
        };
        if !self.proxy.trim().is_empty() {
            pair("--proxy", self.proxy.trim().into());
        }
        if self.timeout > 0 {
            pair("--socket-timeout", self.timeout.to_string());
        }
        if !self.region.is_empty() {
            pair("--xff", self.region.clone());
        }
        if !self.impersonate.is_empty() {
            pair("--impersonate", self.impersonate.clone());
        }
        if self.sleep_requests > 0 {
            pair("--sleep-requests", self.sleep_requests.to_string());
        }
        if !self.extractor_retries.trim().is_empty() {
            pair("--extractor-retries", self.extractor_retries.trim().into());
        }
        match self.ip {
            4 => args.push("--force-ipv4".into()),
            6 => args.push("--force-ipv6".into()),
            _ => {}
        }
        if self.legacy {
            args.push("--legacy-server-connect".into());
        }
        args
    }

    /// Solo para descargar.
    pub fn download_args(&self) -> Vec<String> {
        let mut args = vec![
            "--retries".to_string(),
            self.retries.to_string(),
            "--fragment-retries".into(),
            self.fragment_retries.to_string(),
        ];
        if !self.rate_limit.trim().is_empty() {
            args.extend(["--limit-rate".into(), self.rate_limit.trim().to_string()]);
        }
        if self.chunk_mb > 0 {
            args.extend(["--http-chunk-size".into(), format!("{}M", self.chunk_mb)]);
        }
        if self.download_time {
            args.push("--no-mtime".into());
        }
        args
    }
}

// ───────────────────────── Pantalla de Ajustes ─────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Folder,
    FileName,
    Mode,
    Quality,
    Parallel,
    DownloadTime,
    Retries,
    FragmentRetries,
    RateLimit,
    Proxy,
    CookieBrowser,
    CookieFile,
    Impersonate,
    Region,
    Country,
    Ip,
    Timeout,
    Pause,
    Chunks,
    ExtractorRetries,
    Legacy,
    Update,
    OpenTools,
    YtDlp,
    Ffmpeg,
    Deno,
    Language,
    Mouse,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Section,
    Choice(Vec<Opt>, usize),
    Toggle(String, bool),
    Text(String, &'static str),
    Button(String),
    /// Solo información (por ejemplo, una herramienta y su versión).
    Info(Vec<(String, Tone)>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    Strong,
    Normal,
    Muted,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub key: Option<Key>,
    pub label: String,
    pub control: Control,
    pub indent: bool,
    pub disabled: bool,
    /// Siempre visible debajo (rutas, avisos).
    pub help: Vec<String>,
    /// Solo cuando la fila está enfocada.
    pub hint: Option<String>,
    pub error: Option<String>,
}

impl Row {
    fn new(key: Key, label: &str, control: Control) -> Self {
        Self {
            key: Some(key),
            label: label.into(),
            control,
            indent: false,
            disabled: false,
            help: Vec::new(),
            hint: None,
            error: None,
        }
    }
    fn section(title: &str) -> Self {
        Self {
            key: None,
            label: title.into(),
            control: Control::Section,
            indent: false,
            disabled: false,
            help: Vec::new(),
            hint: None,
            error: None,
        }
    }
    fn info(label: &str, parts: Vec<(String, Tone)>) -> Self {
        Self {
            key: None,
            control: Control::Info(parts),
            ..Self::section(label)
        }
    }
    fn hint(mut self, text: impl Into<String>) -> Self {
        self.hint = Some(text.into());
        self
    }
    fn help(mut self, text: impl Into<String>) -> Self {
        self.help.push(text.into());
        self
    }
    fn indent(mut self) -> Self {
        self.indent = true;
        self
    }
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Lo que la pantalla le pide a la app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    None,
    Leave,
    Saved,
    CheckUpdates,
    OpenTools,
}

#[derive(Clone, Copy, Debug)]
pub struct Chooser {
    pub key: Key,
    pub cursor: usize,
}

/// Datos del sistema que muestra la pantalla (no se editan).
#[derive(Clone, Debug, Default)]
pub struct Context {
    pub tools: Option<crate::tools::Tools>,
    pub gpu: crate::hw::Info,
}

pub struct SettingsForm {
    pub saved: Settings,
    pub draft: Settings,
    pub focus: Key,
    pub editing: Option<(Key, TextInput)>,
    pub chooser: Option<Chooser>,
    pub notice: Option<String>,
    /// Esc con cambios sin guardar: otro Esc los descarta.
    confirm_leave: bool,
    pub scroll: std::cell::Cell<usize>,
    pub context: Context,
}

/// Posición en la lista de Idioma: 0 es automático.
fn language_index(code: &str) -> usize {
    Lang::ALL
        .iter()
        .position(|lang| lang.code() == code)
        .map_or(0, |i| i + 1)
}

fn labels<T>(table: &[(T, &str)]) -> Vec<Opt> {
    table.iter().map(|(_, label)| Opt::new(*label)).collect()
}

fn index_of<T: PartialEq>(table: &[(T, &str)], value: &T) -> usize {
    table.iter().position(|(v, _)| v == value).unwrap_or(0)
}

fn number(text: &str, max: u32) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|v| *v <= max)
}

impl SettingsForm {
    pub fn new(settings: Settings) -> Self {
        Self {
            saved: settings.clone(),
            draft: settings,
            focus: Key::Folder,
            editing: None,
            chooser: None,
            notice: None,
            confirm_leave: false,
            scroll: std::cell::Cell::new(0),
            context: Context::default(),
        }
    }

    pub fn dirty(&self) -> bool {
        self.draft != self.saved
    }

    /// El primer valor que no sirve, con su fila.
    pub fn problem(&self) -> Option<(Key, String)> {
        let d = &self.draft;
        if d.folder.trim().is_empty() || !d.folder_path().is_absolute() {
            return Some((
                Key::Folder,
                tf!(
                    "Usa una carpeta como {0}.",
                    0 = tr(crate::form::FOLDER_EXAMPLE)
                ),
            ));
        }
        if !d.rate_limit.trim().is_empty() && !rate_ok(d.rate_limit.trim()) {
            return Some((
                Key::RateLimit,
                tr("Escribe un número y K, M o G, por ejemplo 5M o 750K.").into(),
            ));
        }
        let proxy = d.proxy.trim();
        if !proxy.is_empty() && !proxy.contains("://") {
            return Some((
                Key::Proxy,
                tr("Incluye el tipo, por ejemplo socks5://127.0.0.1:1080.").into(),
            ));
        }
        let country = d.region.len() == 2 && d.region.chars().all(|c| c.is_ascii_uppercase());
        if !(country || matches!(d.region.as_str(), "" | "never")) {
            return Some((Key::Country, tr("Dos letras, como US o JP.").into()));
        }
        if !d.extractor_retries.trim().is_empty() && number(&d.extractor_retries, 100).is_none() {
            return Some((
                Key::ExtractorRetries,
                tr("Un número entero de 0 a 100.").into(),
            ));
        }
        for (key, path) in [
            (Key::YtDlp, &d.yt_dlp),
            (Key::Ffmpeg, &d.ffmpeg),
            (Key::Deno, &d.deno),
        ] {
            if !path.trim().is_empty() && !expand_home(path.trim()).is_file() {
                return Some((key, tr("No se encontró ese archivo.").into()));
            }
        }
        if !d.cookie_file.trim().is_empty()
            && d.uses_cookie_file()
            && !expand_home(d.cookie_file.trim()).is_file()
        {
            return Some((Key::CookieFile, tr("No se encontró ese archivo.").into()));
        }
        None
    }

    pub fn rows(&self) -> Vec<Row> {
        let d = &self.draft;
        let problem = self.problem();
        let error_for = |key: Key| {
            problem
                .as_ref()
                .filter(|(k, _)| *k == key)
                .map(|(_, e)| e.clone())
        };
        let text = |key: Key, label: &str, value: &str, placeholder: &'static str| {
            let mut row = Row::new(key, label, Control::Text(value.to_string(), placeholder));
            row.error = error_for(key);
            row
        };
        let mut rows = vec![Row::section(tr("Descargas"))];
        rows.push(
            text(
                Key::Folder,
                tr("Carpeta"),
                &d.folder,
                tr(crate::form::FOLDER_EXAMPLE),
            )
            .hint(tr("Se usa hasta que elijas otra carpeta en una descarga.")),
        );
        rows.push(
            Row::new(
                Key::FileName,
                tr("Nombre de archivo"),
                Control::Choice(
                    FILE_NAMES.iter().map(|s| Opt::new(*s)).collect(),
                    d.file_name,
                ),
            )
            .hint(tr(
                "Los emojis se quitan y los nombres muy largos se acortan.",
            )),
        );
        rows.push(Row::new(
            Key::Mode,
            tr("Tipo"),
            Control::Choice(
                vec![Opt::new(tr("Video")), Opt::new(tr("Solo audio"))],
                usize::from(d.audio),
            ),
        ));
        rows.push(
            Row::new(
                Key::Quality,
                tr("Calidad"),
                Control::Choice(labels(&QUALITIES), d.quality_index()),
            )
            .hint(tr("Con la que abre cada video. Se mide por el lado corto: un video vertical de 1080×1920 es 1080p.")),
        );
        rows.push(
            Row::new(
                Key::Parallel,
                tr("Descargas a la vez"),
                Control::Choice(
                    ["1", "2", "3", "4"].iter().map(|s| Opt::new(*s)).collect(),
                    usize::from(d.parallel.clamp(1, 4) - 1),
                ),
            )
            .hint(tr(
                "Más descargas juntas usan más ancho de banda y algunos sitios las limitan.",
            )),
        );
        rows.push(
            Row::new(
                Key::DownloadTime,
                "",
                Control::Toggle(
                    tr("Fechar archivos con la hora de descarga").into(),
                    d.download_time,
                ),
            )
            .hint(tr(
                "Desmarcado: el archivo lleva la fecha de subida del video, como hace yt-dlp.",
            )),
        );

        rows.push(Row::section(tr("Red")));
        rows.push(
            text(Key::Retries, tr("Reintentos"), &d.retries.to_string(), "10")
                .hint(tr("Intentos para una descarga completa (0 a 100).")),
        );
        rows.push(
            text(
                Key::FragmentRetries,
                tr("Reintentos por parte"),
                &d.fragment_retries.to_string(),
                "10",
            )
            .hint(tr(
                "Intentos para cada parte de un video que se baja por partes (0 a 100).",
            )),
        );
        rows.push(
            text(
                Key::RateLimit,
                tr("Límite de velocidad"),
                &d.rate_limit,
                tr("Sin límite, o 5M, 750K"),
            )
            .hint(tr("Bytes por segundo: K, M o G.")),
        );
        rows.push(
            text(Key::Proxy, "Proxy", &d.proxy, "socks5://127.0.0.1:1080").hint(tr(
                "Una dirección sin usuario ni contraseña; no se guardan credenciales.",
            )),
        );
        rows.push(
            Row::new(
                Key::CookieBrowser,
                tr("Cookies del navegador"),
                Control::Choice(
                    labels(&BROWSERS),
                    index_of(&BROWSERS, &d.cookie_browser.as_str()),
                ),
            )
            .hint(tr(
                "Tu sesión del navegador, para videos privados o con restricción de edad.",
            ))
            .help(crate::cookies::hint(&d.cookie_browser)),
        );
        let mut cookie_file = text(
            Key::CookieFile,
            tr("Archivo de cookies"),
            &d.cookie_file,
            tr("cookies.txt en formato Netscape"),
        )
        .disabled(!d.uses_cookie_file())
        .hint(tr("yt-dlp lee el archivo; vget no copia su contenido."));
        if !d.uses_cookie_file() {
            cookie_file = cookie_file.help(tr("Se usan las cookies del navegador."));
        }
        rows.push(cookie_file);
        rows.push(
            Row::new(
                Key::Impersonate,
                tr("Hacerse pasar por"),
                Control::Choice(labels(&IMPERSONATE), index_of(&IMPERSONATE, &d.impersonate.as_str())),
            )
            .hint(tr("Algunos sitios bloquean descargadores: así las peticiones parecen del navegador elegido.")),
        );
        let region = match d.region.as_str() {
            "" => 0,
            "never" => 1,
            _ => 2,
        };
        rows.push(
            Row::new(
                Key::Region,
                tr("Región"),
                Control::Choice(
                    vec![
                        Opt::new(tr("Automática")),
                        Opt::new(tr("No")),
                        Opt::new(tr("Un país")),
                    ],
                    region,
                ),
            )
            .hint(tr(
                "Pide a los sitios que te traten como si estuvieras en otro país.",
            )),
        );
        if region == 2 {
            rows.push(
                text(Key::Country, tr("Código de país"), &d.region, "US")
                    .indent()
                    .hint(tr("Dos letras, como US, ES o JP.")),
            );
        }
        rows.push(Row::new(
            Key::Ip,
            tr("Versión de IP"),
            Control::Choice(
                vec![
                    Opt::new(tr("Automática")),
                    Opt::new(tr("Solo IPv4")),
                    Opt::new(tr("Solo IPv6")),
                ],
                match d.ip {
                    4 => 1,
                    6 => 2,
                    _ => 0,
                },
            ),
        ));
        rows.push(Row::new(
            Key::Timeout,
            tr("Tiempo de espera"),
            Control::Choice(labels(&TIMEOUTS), index_of(&TIMEOUTS, &d.timeout)),
        ));
        rows.push(
            Row::new(
                Key::Pause,
                tr("Pausa entre peticiones"),
                Control::Choice(labels(&PAUSES), index_of(&PAUSES, &d.sleep_requests)),
            )
            .hint(tr(
                "Hace un poco más lento el análisis y la descarga para que el sitio no limite.",
            )),
        );
        rows.push(
            Row::new(
                Key::Chunks,
                tr("Descargar por partes"),
                Control::Choice(labels(&CHUNKS), index_of(&CHUNKS, &d.chunk_mb)),
            )
            .hint(tr(
                "Pide los archivos grandes en partes más chicas; algunos sitios las frenan menos.",
            )),
        );
        rows.push(
            text(
                Key::ExtractorRetries,
                tr("Reintentos de página"),
                &d.extractor_retries,
                "3",
            )
            .hint(tr(
                "Intentos extra si la página del sitio falla al analizar.",
            )),
        );
        rows.push(
            Row::new(
                Key::Legacy,
                "",
                Control::Toggle(tr("Conexiones con servidores antiguos").into(), d.legacy),
            )
            .hint(tr(
                "Permite servidores HTTPS viejos que la seguridad actual rechaza.",
            )),
        );

        self.engine_rows(&mut rows, &error_for);
        self.gpu_rows(&mut rows);

        rows.push(Row::section(tr("Apariencia")));
        let mut languages = vec![Opt::new(tf!("Automático ({0})", 0 = i18n::system().name()))];
        languages.extend(Lang::ALL.iter().map(|lang| Opt::plain(lang.name())));
        rows.push(
            Row::new(
                Key::Language,
                tr("Idioma"),
                Control::Choice(languages, language_index(&d.language)),
            )
            .hint(tr("Automático usa el idioma de tu sistema.")),
        );
        rows.push(
            Row::new(
                Key::Mouse,
                tr("Mouse"),
                Control::Toggle(tr("Clic y rueda").into(), d.mouse),
            )
            .hint(tr("Con el mouse activo, mantén Shift para seleccionar texto. Desmarcado, el mouse queda para la terminal.")),
        );
        rows
    }

    fn engine_rows(&self, rows: &mut Vec<Row>, error_for: &dyn Fn(Key) -> Option<String>) {
        use crate::tools::{Component, State};
        rows.push(Row::section(tr("Motor de descarga")));
        rows.push(
            Row::info(
                "",
                vec![(
                    tr("Siempre la última versión oficial, revisada con su SHA-256.").into(),
                    Tone::Muted,
                )],
            )
            .help(tr("Los programas del PATH nunca se usan solos.")),
        );
        const SPINNER: &str = "⟳";
        match &self.context.tools {
            None => rows.push(Row::info("", vec![(tr("Revisando…").into(), Tone::Muted)])),
            Some(tools) => {
                for row in &tools.rows {
                    let custom = match row.component {
                        Component::YtDlp => !self.saved.yt_dlp.trim().is_empty(),
                        Component::Ffmpeg => !self.saved.ffmpeg.trim().is_empty(),
                        Component::Deno => !self.saved.deno.trim().is_empty(),
                    };
                    let (state, tone) = match &row.state {
                        _ if custom => (tr("Propio").to_string(), Tone::Normal),
                        State::UpToDate => (tr("● Al día").into(), Tone::Strong),
                        State::Checking => {
                            (tf!("{SPINNER} Revisando", SPINNER = SPINNER), Tone::Muted)
                        }
                        State::Downloading { done, total } => {
                            let p = if *total > 0 { done * 100 / total } else { 0 };
                            (
                                tf!("{SPINNER} Bajando {p}%", SPINNER = SPINNER, p = p),
                                Tone::Strong,
                            )
                        }
                        State::Installing => {
                            (tf!("{SPINNER} Instalando", SPINNER = SPINNER), Tone::Strong)
                        }
                        State::Unverified(_) => (tr("◐ Sin confirmar").into(), Tone::Normal),
                        State::Failed(_) => (tr("✕ Error").into(), Tone::Strong),
                    };
                    let version = row.local.clone().unwrap_or_else(|| "—".into());
                    let name = match row.component {
                        Component::Ffmpeg => tr("FFmpeg y FFprobe"),
                        other => other.label(),
                    };
                    let mut info = Row::info(
                        name,
                        vec![(format!("{state:<16}"), tone), (version, Tone::Normal)],
                    );
                    match &row.state {
                        State::Unverified(why) | State::Failed(why) if !custom => {
                            info = info.help(why.clone())
                        }
                        _ => {}
                    }
                    let path = if custom {
                        self.saved
                            .custom_tool(match row.component {
                                Component::YtDlp => "yt-dlp",
                                Component::Ffmpeg => "ffmpeg",
                                Component::Deno => "deno",
                            })
                            .unwrap_or_default()
                    } else {
                        tools
                            .dir
                            .join(crate::tools::executable_name(match row.component {
                                Component::YtDlp => "yt-dlp",
                                Component::Ffmpeg => "ffmpeg",
                                Component::Deno => "deno",
                            }))
                    };
                    rows.push(info.help(home_short(&path)));
                }
                let busy = !tools.finished;
                rows.push(
                    Row::new(
                        Key::Update,
                        "",
                        Control::Button(if busy {
                            tr("Revisando…").into()
                        } else {
                            tr("Buscar actualizaciones").into()
                        }),
                    )
                    .disabled(busy)
                    .hint(tr("Baja la versión más nueva de cada programa si hay una.")),
                );
                rows.push(
                    Row::new(
                        Key::OpenTools,
                        "",
                        Control::Button(tr("Abrir la carpeta").into()),
                    )
                    .hint(format!(
                        "{} · {} {}",
                        home_short(&tools.dir),
                        std::env::consts::OS,
                        std::env::consts::ARCH
                    )),
                );
            }
        }
        let mut path_row = |key: Key, label: &str, value: &str, hint: &str| {
            let mut row = Row::new(
                key,
                label,
                Control::Text(value.into(), tr("El que instala vget")),
            )
            .hint(hint);
            row.error = error_for(key);
            rows.push(row);
        };
        path_row(
            Key::YtDlp,
            tr("yt-dlp propio"),
            &self.draft.yt_dlp,
            tr("Un ejecutable en el que confíes. Vacío usa el de vget."),
        );
        path_row(
            Key::Ffmpeg,
            tr("FFmpeg propio"),
            &self.draft.ffmpeg,
            tr("FFprobe se toma de la misma carpeta."),
        );
        path_row(
            Key::Deno,
            tr("Deno propio"),
            &self.draft.deno,
            tr("Vacío usa el de vget."),
        );
    }

    fn gpu_rows(&self, rows: &mut Vec<Row>) {
        use crate::hw::{Codec, Status};
        let gpu = &self.context.gpu;
        rows.push(Row::section(tr("Aceleración por GPU")));
        let (summary, help) = match &gpu.status {
            Status::Checking => (tr("Revisando…").to_string(), None),
            Status::Ready => (
                gpu.vendors(),
                Some(tf!("{0} está lista para convertir.", 0 = gpu.vendors())),
            ),
            Status::Unavailable(why) => (tr("No disponible").to_string(), Some(why.clone())),
        };
        let mut row = Row::info(tr("Codificador"), vec![(summary, Tone::Normal)]);
        if let Some(help) = help {
            row = row.help(help);
        }
        rows.push(row);
        if gpu.status == Status::Ready {
            let codecs: Vec<&str> = [Codec::H264, Codec::Hevc, Codec::Av1]
                .into_iter()
                .filter(|c| gpu.encoders.iter().any(|e| e.codec == *c))
                .map(Codec::label)
                .collect();
            rows.push(Row::info(
                tr("Códecs"),
                vec![(codecs.join(", "), Tone::Normal)],
            ));
            let decode = gpu.encoders.iter().any(|e| e.decode.is_some());
            rows.push(Row::info(
                tr("Leer con la GPU"),
                vec![(
                    if decode {
                        tr("Disponible")
                    } else {
                        tr("No disponible")
                    }
                    .into(),
                    Tone::Normal,
                )],
            ));
        }
        let cpu: Vec<&str> = gpu.cpu.iter().map(|c| c.label()).collect();
        rows.push(
            Row::info(
                tr("Procesador"),
                vec![(
                    if cpu.is_empty() {
                        "—".to_string()
                    } else {
                        cpu.join(", ")
                    },
                    Tone::Normal,
                )],
            )
            .help(tr("Códecs que FFmpeg puede convertir sin GPU.")),
        );
    }

    fn focusable(&self) -> Vec<Key> {
        self.rows()
            .into_iter()
            .filter(|r| !r.disabled)
            .filter_map(|r| r.key)
            .collect()
    }

    fn move_focus(&mut self, delta: isize) {
        let keys = self.focusable();
        let index = keys.iter().position(|k| *k == self.focus).unwrap_or(0) as isize;
        let next = (index + delta).clamp(0, keys.len() as isize - 1) as usize;
        self.focus = keys[next];
    }

    fn keep_focus(&mut self, before: &[Key]) {
        let keys = self.focusable();
        if keys.contains(&self.focus) {
            return;
        }
        let old = before.iter().position(|k| *k == self.focus).unwrap_or(0);
        self.focus = before[..old]
            .iter()
            .rev()
            .find(|k| keys.contains(k))
            .copied()
            .unwrap_or(keys[0]);
    }

    fn control(&self, key: Key) -> Option<Control> {
        self.rows()
            .into_iter()
            .find(|r| r.key == Some(key))
            .map(|r| r.control)
    }

    pub fn label(&self, key: Key) -> String {
        self.rows()
            .into_iter()
            .find(|r| r.key == Some(key))
            .map(|r| r.label)
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| tr("Opciones").into())
    }

    pub fn options(&self, key: Key) -> (Vec<Opt>, usize) {
        match self.control(key) {
            Some(Control::Choice(options, index)) => (options, index),
            _ => (Vec::new(), 0),
        }
    }

    pub fn text_help(&self, key: Key) -> String {
        let base = self
            .rows()
            .into_iter()
            .find(|r| r.key == Some(key))
            .and_then(|r| r.hint)
            .unwrap_or_default();
        if key == Key::Folder {
            tf!("{base} Tab completa el nombre de la carpeta.", base = base)
        } else {
            base
        }
    }

    fn choose(&mut self, key: Key, index: usize) {
        let d = &mut self.draft;
        match key {
            Key::FileName => d.file_name = index.min(FILE_NAMES.len() - 1),
            Key::Language => {
                d.language = index
                    .checked_sub(1)
                    .map_or_else(String::new, |i| Lang::ALL[i].code().into())
            }
            Key::Mode => d.audio = index == 1,
            Key::Quality => d.quality = QUALITIES[index].0.into(),
            Key::Parallel => d.parallel = index as u8 + 1,
            Key::CookieBrowser => d.cookie_browser = BROWSERS[index].0.into(),
            Key::Impersonate => d.impersonate = IMPERSONATE[index].0.into(),
            Key::Region => {
                d.region = match index {
                    1 => "never".into(),
                    2 if d.region.len() == 2 => d.region.clone(),
                    2 => "US".into(),
                    _ => String::new(),
                }
            }
            Key::Ip => {
                d.ip = match index {
                    1 => 4,
                    2 => 6,
                    _ => 0,
                }
            }
            Key::Timeout => d.timeout = TIMEOUTS[index].0,
            Key::Pause => d.sleep_requests = PAUSES[index].0,
            Key::Chunks => d.chunk_mb = CHUNKS[index].0,
            _ => {}
        }
    }

    fn toggle(&mut self, key: Key) {
        let d = &mut self.draft;
        match key {
            Key::DownloadTime => d.download_time = !d.download_time,
            Key::Legacy => d.legacy = !d.legacy,
            Key::Mouse => d.mouse = !d.mouse,
            _ => {}
        }
    }

    fn save_text(&mut self, key: Key, value: String) {
        let value = value.trim().to_string();
        let d = &mut self.draft;
        match key {
            Key::Folder => {
                if !value.is_empty() {
                    d.folder = home_short(&crate::folders::resolve(&value));
                }
            }
            Key::Retries | Key::FragmentRetries => {
                let Some(n) = number(&value, 100) else {
                    self.notice = Some(tr("Un número entero de 0 a 100").into());
                    return;
                };
                if key == Key::Retries {
                    d.retries = n as u8;
                } else {
                    d.fragment_retries = n as u8;
                }
            }
            Key::RateLimit => d.rate_limit = value.to_uppercase(),
            Key::Proxy => d.proxy = value,
            Key::CookieFile => d.cookie_file = value,
            Key::Country => d.region = value.to_uppercase(),
            Key::ExtractorRetries => d.extractor_retries = value,
            Key::YtDlp => d.yt_dlp = value,
            Key::Ffmpeg => d.ffmpeg = value,
            Key::Deno => d.deno = value,
            _ => {}
        }
    }

    pub fn save(&mut self) -> Effect {
        if let Some((key, error)) = self.problem() {
            self.focus = key;
            self.notice = Some(tf!("No se guardó: {error}", error = error));
            return Effect::None;
        }
        match save(self.draft.clone()) {
            Ok(()) => {
                self.saved = self.draft.clone();
                self.notice = Some(tr("Ajustes guardados").into());
                Effect::Saved
            }
            Err(error) => {
                self.notice = Some(error);
                Effect::None
            }
        }
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Effect {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if !matches!(key.code, KeyCode::Esc) {
            self.confirm_leave = false;
        }
        if !matches!(key.code, KeyCode::Char('s') if ctrl) {
            self.notice = None;
        }
        if let Some(open) = self.chooser {
            let (options, _) = self.options(open.key);
            let chooser = self.chooser.as_mut().expect("abierta");
            let len = options.len().max(1);
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.chooser = None,
                KeyCode::Up | KeyCode::Char('k') => {
                    chooser.cursor = chooser.cursor.saturating_sub(1)
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    chooser.cursor = (chooser.cursor + 1).min(len - 1)
                }
                KeyCode::Home | KeyCode::PageUp => chooser.cursor = 0,
                KeyCode::End | KeyCode::PageDown => chooser.cursor = len - 1,
                KeyCode::Enter | KeyCode::Char(' ') => {
                    let (key, index) = (chooser.key, chooser.cursor);
                    self.chooser = None;
                    let before = self.focusable();
                    self.choose(key, index);
                    self.keep_focus(&before);
                }
                _ => {}
            }
            return Effect::None;
        }
        if let Some((field, mut text)) = self.editing.take() {
            match key.code {
                KeyCode::Enter => {
                    self.save_text(field, text.value());
                    return Effect::None;
                }
                KeyCode::Esc => return Effect::None,
                KeyCode::Char('y') if ctrl => {
                    crate::clipboard::copy(&text.value());
                    self.notice = Some(tr("Texto copiado").into());
                }
                KeyCode::Char('v') if ctrl => {
                    if let Some(pasted) = crate::clipboard::paste() {
                        text.insert_str(pasted.trim());
                    }
                }
                KeyCode::Tab if field == Key::Folder => {
                    if let Some(done) = crate::form::complete_folder(&text.value()) {
                        text.set(&done);
                    }
                }
                _ => {
                    text.handle_key(key);
                }
            }
            self.editing = Some((field, text));
            return Effect::None;
        }

        let before = self.focusable();
        let effect = match key.code {
            KeyCode::Esc => {
                if self.dirty() && !self.confirm_leave {
                    self.confirm_leave = true;
                    self.notice = Some(
                        tr("Hay cambios sin guardar: Ctrl+S guarda, Esc otra vez los descarta")
                            .into(),
                    );
                    Effect::None
                } else {
                    Effect::Leave
                }
            }
            KeyCode::Char('s') if ctrl => self.save(),
            KeyCode::Char('y') if ctrl => {
                if let Some(Control::Text(value, _)) = self.control(self.focus) {
                    crate::clipboard::copy(&value);
                    self.notice = Some(tr("Texto copiado").into());
                }
                Effect::None
            }
            KeyCode::Up | KeyCode::BackTab | KeyCode::Char('k') => {
                self.move_focus(-1);
                Effect::None
            }
            KeyCode::Down | KeyCode::Tab | KeyCode::Char('j') => {
                self.move_focus(1);
                Effect::None
            }
            KeyCode::PageUp => {
                self.move_focus(-8);
                Effect::None
            }
            KeyCode::PageDown => {
                self.move_focus(8);
                Effect::None
            }
            KeyCode::Left | KeyCode::Char('h') => self.step(-1),
            KeyCode::Right | KeyCode::Char('l') => self.step(1),
            KeyCode::Char(' ') | KeyCode::Enter => self.activate(self.focus),
            _ => Effect::None,
        };
        self.keep_focus(&before);
        effect
    }

    fn step(&mut self, delta: isize) -> Effect {
        let key = self.focus;
        match self.control(key) {
            Some(Control::Choice(options, index)) => {
                let len = options.len() as isize;
                let next = (index as isize + delta).rem_euclid(len.max(1)) as usize;
                self.choose(key, next);
            }
            Some(Control::Toggle(..)) => self.toggle(key),
            _ => {}
        }
        Effect::None
    }

    pub fn activate(&mut self, key: Key) -> Effect {
        match self.control(key) {
            Some(Control::Choice(_, index)) => self.chooser = Some(Chooser { key, cursor: index }),
            Some(Control::Toggle(..)) => self.toggle(key),
            Some(Control::Text(value, _)) => self.editing = Some((key, TextInput::new(&value))),
            Some(Control::Button(_)) => {
                return match key {
                    Key::Update => Effect::CheckUpdates,
                    Key::OpenTools => Effect::OpenTools,
                    _ => Effect::None,
                }
            }
            _ => {}
        }
        Effect::None
    }

    /// Clic en una fila: la enfoca y, si ya estaba enfocada, la activa.
    pub fn click(&mut self, key: Key) -> Effect {
        self.notice = None;
        if let Some((editing, text)) = self.editing.take() {
            self.save_text(editing, text.value());
        }
        if !self.focusable().contains(&key) {
            return Effect::None;
        }
        let again = self.focus == key
            || matches!(
                self.control(key),
                Some(Control::Button(_) | Control::Toggle(..))
            );
        self.focus = key;
        if again {
            let before = self.focusable();
            let effect = self.activate(key);
            self.keep_focus(&before);
            effect
        } else {
            Effect::None
        }
    }

    pub fn click_option(&mut self, index: usize) {
        if let Some(chooser) = self.chooser.as_mut() {
            chooser.cursor = index;
            let _ = self.on_key(KeyEvent::from(KeyCode::Enter));
        }
    }

    pub fn wheel(&mut self, down: bool) {
        let code = if down { KeyCode::Down } else { KeyCode::Up };
        if self.editing.is_none() {
            let _ = self.on_key(KeyEvent::from(code));
        }
    }

    pub fn on_paste(&mut self, text: &str) {
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        if let Some((_, editing)) = self.editing.as_mut() {
            editing.insert_str(&clean);
        }
    }
}

/// "5M", "750K", "1.5M", "100000".
fn rate_ok(text: &str) -> bool {
    let number = text.trim_end_matches(|c: char| "KMGkmg".contains(c));
    text.len() - number.len() <= 1
        && !number.is_empty()
        && number.parse::<f64>().is_ok_and(|n| n > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> SettingsForm {
        SettingsForm::new(Settings {
            // "/tmp" no es una ruta completa en Windows.
            folder: std::env::temp_dir().display().to_string(),
            ..Settings::default()
        })
    }

    #[test]
    fn starts_clean_and_tracks_edits() {
        let mut form = form();
        assert!(!form.dirty());
        form.focus = Key::Parallel;
        form.on_key(KeyEvent::from(KeyCode::Right));
        assert_eq!(form.draft.parallel, 3);
        assert!(form.dirty());
        form.on_key(KeyEvent::from(KeyCode::Left));
        assert!(!form.dirty());
    }

    #[test]
    fn esc_with_changes_asks_first() {
        let mut form = form();
        form.focus = Key::Legacy;
        form.on_key(KeyEvent::from(KeyCode::Char(' ')));
        assert_eq!(form.on_key(KeyEvent::from(KeyCode::Esc)), Effect::None);
        assert!(form.notice.as_deref().unwrap().contains("sin guardar"));
        assert_eq!(form.on_key(KeyEvent::from(KeyCode::Esc)), Effect::Leave);
    }

    #[test]
    fn text_values_are_checked() {
        let mut form = form();
        form.save_text(Key::Retries, "250".into());
        assert_eq!(form.draft.retries, 10);
        form.save_text(Key::Retries, "5".into());
        assert_eq!(form.draft.retries, 5);
        form.save_text(Key::RateLimit, "5m".into());
        assert!(form.problem().is_none());
        form.save_text(Key::RateLimit, "rápido".into());
        assert_eq!(form.problem().unwrap().0, Key::RateLimit);
        form.save_text(Key::RateLimit, String::new());
        form.save_text(Key::Proxy, "127.0.0.1:1080".into());
        assert_eq!(form.problem().unwrap().0, Key::Proxy);
    }

    #[test]
    fn region_with_country() {
        let mut form = form();
        form.choose(Key::Region, 2);
        assert_eq!(form.draft.region, "US");
        assert!(form.focusable().contains(&Key::Country));
        form.save_text(Key::Country, "jp".into());
        assert_eq!(form.draft.network_args(), ["--xff", "JP"]);
        form.choose(Key::Region, 1);
        assert_eq!(form.draft.network_args(), ["--xff", "never"]);
        assert!(!form.focusable().contains(&Key::Country));
    }

    #[test]
    fn arguments_for_yt_dlp() {
        let settings = Settings {
            cookie_browser: "firefox".into(),
            cookie_file: "/tmp/no.txt".into(),
            proxy: "socks5://127.0.0.1:1080".into(),
            impersonate: "chrome".into(),
            ip: 4,
            timeout: 60,
            legacy: true,
            rate_limit: "5M".into(),
            chunk_mb: 10,
            download_time: true,
            ..Settings::default()
        };
        let net = settings.network_args().join(" ");
        assert!(!net.contains("--cookies"));
        assert!(settings.has_session());
        assert!(!settings.automatic_session());
        assert!(net.contains("--proxy socks5://127.0.0.1:1080"));
        assert!(net.contains("--impersonate chrome"));
        assert!(net.contains("--socket-timeout 60"));
        assert!(net.contains("--force-ipv4"));
        assert!(net.contains("--legacy-server-connect"));
        let download = settings.download_args().join(" ");
        assert!(download.contains("--retries 10 --fragment-retries 10"));
        assert!(download.contains("--limit-rate 5M"));
        assert!(download.contains("--http-chunk-size 10M"));
        assert!(download.contains("--no-mtime"));
    }

    #[test]
    fn saves_and_loads() {
        let dir = std::env::temp_dir().join(format!("vget-ajustes-{}", std::process::id()));
        std::env::set_var("VGET_CONFIG_DIR", &dir);
        let settings = Settings {
            parallel: 3,
            audio: true,
            ..Settings::default()
        };
        settings.write().unwrap();
        assert_eq!(Settings::load(), settings);
        let _ = std::fs::remove_dir_all(dir);
    }
}
