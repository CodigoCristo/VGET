//! Formulario "Nueva descarga", con las mismas opciones que la pantalla
//! "New download" de yt-dlp-tui: calidad (o streams exactos), formato,
//! códec (o conversión por GPU), pista de audio, directo, recorte, carpeta,
//! opciones avanzadas (también las de listas) y los botones para la cola o
//! descargar ya.
//!
//! El formulario es una lista de filas. Cada fila con `field` se puede
//! enfocar; las demás son notas (ayudas, errores o el resultado).

use crate::i18n::{tf, tr};
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::container::{self, codec_name, ffmpeg_codec, Handling, Kind};
use crate::folders;
use crate::hw::{self, Codec, Provider};
use crate::media::{clean_title, format_timecode, parse_timecode, short_title, Format, Info};
use crate::photos::{self, Photo};
use crate::playlist::{Outcome, Picker, Selection};
use crate::text::TextInput;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Title,
    Scope,
    Photos,
    StoryQuality,
    Mode,
    Quality,
    VideoStream,
    AudioStream,
    Container,
    Codec,
    ConvertEngine,
    GpuQuality,
    ConvertSpeed,
    Fps,
    AudioFormat,
    Bitrate,
    AudioTrack,
    LiveFromStart,
    Clip,
    ClipStart,
    ClipEnd,
    ClipCut,
    Folder,
    Advanced,
    KeepVideo,
    WriteSubs,
    WriteAutoSubs,
    SubLanguages,
    SubFormat,
    EmbedSubs,
    EmbedChapters,
    SplitChapters,
    RemoveChapters,
    SponsorBlock,
    SponsorCategories,
    WriteThumbnail,
    ThumbnailFormat,
    WriteDescription,
    WriteInfoJson,
    WriteComments,
    WriteLink,
    FileName,
    EmbedMetadata,
    EmbedThumbnail,
    RestrictNames,
    WindowsNames,
    TrimNames,
    Overwrite,
    Connections,
    Referer,
    UserAgent,
    PlaylistItems,
    PlaylistOrder,
    DateAfter,
    DateBefore,
    MinSize,
    MaxSize,
    MinDuration,
    SkipLive,
    MaxDownloads,
    SleepInterval,
    Queue,
    DownloadNow,
}

// Opciones fijas: (valor para yt-dlp, texto).
use crate::settings::QUALITIES;

/// Una opción de Calidad. En un video se arma con sus resoluciones reales; en
/// una lista (cada video trae las suyas), con los topes de siempre.
/// La "p" es siempre el lado corto: un reel de 1440×2560 es 1440p.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Quality {
    Best,
    Upto(u64),
    /// Un solo archivo con video y audio, sin unir.
    Single,
    /// Elegir streams exactos.
    Pick,
}

/// Las opciones de Calidad para este video, en orden.
fn qualities(info: &Info) -> Vec<Quality> {
    let mut list = vec![Quality::Best];
    if info.playlist.is_some() || info.resolutions.is_empty() {
        list.extend(
            QUALITIES
                .iter()
                .filter_map(|(key, _)| key.parse().ok())
                .map(Quality::Upto),
        );
    } else {
        list.extend(info.resolutions.iter().map(|r| Quality::Upto(r.p)));
    }
    list.extend([Quality::Single, Quality::Pick]);
    list
}

/// Estado de la medición con muestras, para la línea del tamaño.
enum Measure {
    Measuring,
    Done((u64, u64)),
}

/// Audio que se copia al convertir (como `Stream::editable_audio`): AAC normal,
/// MP3, ALAC o PCM. HE-AAC (`mp4a.40.5`, `mp4a.40.29`) y Opus se pasan a AAC.
fn editable_audio(codec: &str) -> bool {
    let codec = codec.to_ascii_lowercase();
    match codec.split('.').next().unwrap_or("") {
        "mp4a" => !matches!(codec.as_str(), "mp4a.40.5" | "mp4a.40.29"),
        "aac" | "mp3" | "alac" => true,
        c => c.starts_with("pcm"),
    }
}

/// La opción que corresponde a la calidad de Ajustes: el tope más alto que no
/// lo pasa (o la más chica si todas lo pasan).
fn default_quality(list: &[Quality], key: &str) -> usize {
    let found = match key {
        "single" => list.iter().position(|q| *q == Quality::Single),
        cap => cap.parse::<u64>().ok().and_then(|cap| {
            list.iter()
                .position(|q| matches!(q, Quality::Upto(p) if *p <= cap))
                .or_else(|| list.iter().rposition(|q| matches!(q, Quality::Upto(_))))
        }),
    };
    found.unwrap_or(0)
}
const CONTAINERS: [(&str, &str); 6] = [
    ("", "Automático, lo que dé el sitio"),
    ("mp4", "MP4, se reproduce en casi todo"),
    ("mkv", "MKV, guarda todas las pistas"),
    ("mov", "MOV, para apps de Apple y editores de video"),
    ("avi", "AVI, para reproductores antiguos"),
    ("webm", "WebM, para navegadores"),
];
const CODECS: [(&str, &str); 4] = [
    ("", "Cualquiera, el de mejor calidad"),
    (
        "vcodec:avc",
        "Preferir H.264 al descargar, el más compatible",
    ),
    ("vcodec:vp9", "Preferir VP9 al descargar"),
    (
        "vcodec:av01",
        "Preferir AV1 al descargar, archivos más pequeños",
    ),
];
/// Fotogramas al convertir, siempre constantes (CFR): (valor para `-r`, texto).
/// Vacío = los mismos del original. Las de NTSC van como fracción exacta.
const FPS: [(&str, &str); 11] = [
    ("", "Los mismos del original"),
    ("24000/1001", "23.976 fps, cine en TV y celulares"),
    ("24", "24 fps, cine"),
    ("25", "25 fps, TV europea (PAL)"),
    ("30000/1001", "29.97 fps, TV americana (NTSC)"),
    ("30", "30 fps, redes y celulares"),
    ("50", "50 fps, PAL fluido"),
    ("60000/1001", "59.94 fps, NTSC fluido"),
    ("60", "60 fps, movimiento fluido"),
    ("120000/1001", "119.88 fps, cámara lenta (NTSC)"),
    ("120", "120 fps, cámara lenta"),
];

/// "30000/1001" → "29.97", "24000/1001" → "23.976", "60" → "60".
pub fn fps_text(rate: &str) -> String {
    let value = match rate.split_once('/') {
        Some((a, b)) => match (a.parse::<f64>(), b.parse::<f64>()) {
            (Ok(a), Ok(b)) if b > 0.0 => a / b,
            _ => return rate.to_string(),
        },
        None => return rate.to_string(),
    };
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    // 29.970 → 29.97, pero 23.976 se queda.
    text.to_string()
}
const SPEEDS: [&str; 3] = [
    "Rápida, archivos más grandes",
    "Equilibrada",
    "Lenta, archivos más pequeños",
];
const AUDIO_FORMATS: [(&str, &str); 6] = [
    ("", "Original, sin convertir"),
    ("mp3", "MP3, el más compatible"),
    ("m4a", "M4A (AAC)"),
    ("opus", "Opus, pequeño y de alta calidad"),
    ("flac", "FLAC, sin pérdida"),
    ("wav", "WAV, sin comprimir"),
];
const BITRATES: [(&str, &str); 5] = [
    ("0", "Mejor disponible"),
    ("320K", "320 kbps"),
    ("256K", "256 kbps"),
    ("192K", "192 kbps"),
    ("128K", "128 kbps"),
];
const SUB_FORMATS: [(&str, &str); 4] = [
    ("", "Mantener el original"),
    ("srt", "SRT"),
    ("vtt", "VTT"),
    ("ass", "ASS"),
];
const THUMB_FORMATS: [(&str, &str); 3] = [("jpg", "JPG"), ("png", "PNG"), ("webp", "WebP")];
const FILE_NAMES: [&str; 5] = [
    "Título",
    "Título [ID del video]",
    "Autor - Título",
    "Fecha de subida Título",
    "Número en la lista - Título",
];
const TRIMS: [(&str, &str); 4] = [
    ("", "Sin límite"),
    ("150", "150 caracteres"),
    ("100", "100 caracteres"),
    ("60", "60 caracteres"),
];
const CONNECTIONS: [(&str, &str); 5] = [
    ("", "1, lo más suave con el sitio"),
    ("2", "2"),
    ("4", "4, más rápido en video por partes"),
    ("8", "8"),
    ("16", "16"),
];
const MIN_DURATIONS: [(&str, &str); 4] = [
    ("", "Sin mínimo"),
    ("60", "1 minuto"),
    ("180", "3 minutos, salta los Shorts"),
    ("600", "10 minutos"),
];
const SLEEPS: [(&str, &str); 5] = [
    ("", "Sin pausa"),
    ("5", "5 segundos"),
    ("15", "15 segundos"),
    ("30", "30 segundos"),
    ("60", "1 minuto"),
];
/// SponsorBlock: (categoría, texto, se puede quitar del archivo).
pub const SPONSOR_CATEGORIES: [(&str, &str, bool); 11] = [
    ("sponsor", "Patrocinios", true),
    ("selfpromo", "Autopromoción", true),
    ("interaction", "Pedidos de like y suscripción", true),
    ("intro", "Intros", true),
    ("outro", "Finales y tarjetas finales", true),
    ("preview", "Avances y resúmenes", true),
    ("hook", "Ganchos y saludos", true),
    ("filler", "Relleno fuera de tema", true),
    (
        "music_offtopic",
        "Partes sin música en videos musicales",
        true,
    ),
    ("poi_highlight", "Momento destacado (solo marcar)", false),
    ("chapter", "Capítulos de la comunidad (solo marcar)", false),
];
/// Expresión (de Python, la usa yt-dlp) que encuentra emojis en un título.
const EMOJI_REGEX: &str = r"[\U0001F000-\U0001FAFF☀-➿⌀-⏿⬀-⯿︀-️‍⃣\U000E0020-\U000E007F©®™]";

/// Una opción de una lista; las del mismo grupo van bajo un título.
#[derive(Clone, Debug, PartialEq)]
pub struct Opt {
    pub label: String,
    pub group: Option<String>,
    pub disabled: bool,
}

impl Opt {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            // Los textos fijos de las listas (QUALITIES, FPS…) se traducen aquí.
            label: tr(&label.into()).to_string(),
            group: None,
            disabled: false,
        }
    }
    /// Sin traducir: los nombres de los idiomas van cada uno en el suyo.
    pub fn plain(label: &str) -> Self {
        Self {
            label: label.into(),
            group: None,
            disabled: false,
        }
    }
    fn group(mut self, group: impl Into<String>) -> Self {
        self.group = Some(group.into());
        self
    }
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Help,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// Una opción de varias: ←→ cambia, Espacio abre la lista.
    Choice(Vec<Opt>, usize),
    Toggle(String, bool),
    /// Texto editable con Espacio o Enter; el segundo es el texto de ejemplo.
    Text(String, &'static str),
    /// Varias opciones marcadas en una lista aparte; el texto es el resumen.
    Multi(String),
    Button(String),
    Note(String, Tone),
    /// Qué va a pasar con lo elegido; `true` si algo se convierte.
    Result(String, bool),
    /// Línea de tiempo del recorte: inicio y fin de 0 a 1, y el texto al lado.
    Timeline(f64, f64, String),
    /// Espacio en blanco.
    Gap,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub field: Option<Field>,
    pub label: String,
    pub control: Control,
    pub indent: bool,
    pub disabled: bool,
}

impl Row {
    fn new(field: Field, label: &str, control: Control) -> Self {
        Self {
            field: Some(field),
            label: label.into(),
            control,
            indent: false,
            disabled: false,
        }
    }
    fn info(label: &str, control: Control) -> Self {
        Self {
            field: None,
            label: label.into(),
            control,
            indent: false,
            disabled: false,
        }
    }
    fn note(text: impl Into<String>, tone: Tone) -> Self {
        Self::info("", Control::Note(text.into(), tone))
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

/// Con qué se convierte el video.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Engine {
    /// FFmpeg con el procesador; `speed` 0 rápida, 1 equilibrada, 2 lenta.
    Cpu { speed: usize },
    /// NVENC, AMF, VAAPI o VideoToolbox; `decode`: backend para leer el video
    /// también en la GPU; `device`: dispositivo de VAAPI.
    Gpu {
        provider: Provider,
        decode: Option<&'static str>,
        device: Option<&'static str>,
    },
}

/// Conversión del video con FFmpeg después de descargar.
#[derive(Clone, Debug, PartialEq)]
pub struct Convert {
    pub engine: Engine,
    pub codec: Codec,
    pub quality: u8,
    /// Fotogramas constantes: `None` como vienen, `Some("")` los del original,
    /// `Some(rate)` a esa velocidad (por ejemplo "30" o "30000/1001").
    pub fps: Option<&'static str>,
    /// Extensión del archivo convertido.
    pub ext: &'static str,
}

impl Convert {
    /// "H.265 con la GPU, con fotogramas constantes"
    pub fn describe(&self) -> String {
        let engine = match self.engine {
            Engine::Cpu { .. } => tr("con el procesador"),
            Engine::Gpu { .. } => tr("con la GPU"),
        };
        let fps = match self.fps {
            None => String::new(),
            Some("") => tr(", con fotogramas constantes").into(),
            Some(rate) => tf!(", a {0} fps constantes", 0 = fps_text(rate)),
        };
        format!("{} {engine}{fps}", self.codec.label())
    }
}

/// Lo que se manda a la cola.
#[derive(Clone, Debug)]
pub struct Request {
    pub url: String,
    /// Título ya limpio de emojis, para la lista de descargas.
    pub title: String,
    pub folder: PathBuf,
    /// Plantilla de nombre para `-o`, ya escapada para yt-dlp.
    pub output: String,
    /// Resumen corto para la lista, por ejemplo "1080p · MP4".
    pub summary: String,
    /// Opciones de formato y extras para yt-dlp (sin rutas ni progreso).
    pub args: Vec<String>,
    pub convert: Option<Convert>,
    /// Duración de lo que se baja (para el progreso de la conversión).
    pub duration: Option<f64>,
    /// MOV, WebM o AVI: vget convierte al final (ver `container.rs`).
    pub container: Option<&'static str>,
    /// En una lista: cuántos videos se van a bajar, si se sabe (para "3/70").
    pub list_total: Option<u32>,
    /// Fotos de TikTok que baja vget, en `folder`.
    pub photos: Vec<Photo>,
    /// Bajar con yt-dlp; falso si solo se piden las fotos.
    pub media: bool,
    /// Historias de Facebook: la mejor calidad, uniendo video y sonido.
    pub best: bool,
    /// Bajar con la sesión del navegador (el sitio la pidió al analizar).
    pub cookies: bool,
}

pub enum Action {
    None,
    Cancel,
    /// `true`: empezar ya, aunque haya otras en cola.
    Submit(Request, bool),
    /// Volver a analizar: `true` la lista entera, `false` solo el video.
    Reanalyze(bool),
}

/// Lista de opciones abierta con Espacio.
pub struct Chooser {
    pub field: Field,
    pub cursor: usize,
}

/// Lista para marcar varias opciones (idiomas o segmentos), con búsqueda.
pub struct Multi {
    pub field: Field,
    pub filter: String,
    pub cursor: usize,
}

pub struct Form {
    pub info: Info,
    pub hw: hw::Info,
    pub ffmpeg_ready: bool,
    /// Fila enfocada.
    pub focus: Field,
    pub title: String,
    /// En una publicación de fotos: 0 fotos, 1 fotos y música, 2 solo música.
    photo_mode: usize,
    /// Historias de Facebook: 0 la mejor calidad (en partes), 1 el MP4 compatible.
    story_quality: usize,
    mode: usize,
    quality: usize,
    video_stream: Option<String>,
    audio_stream: Option<String>,
    container: usize,
    /// 0..4: preferencia al descargar; 4..7: convertir con FFmpeg (H.264, H.265, AV1).
    codec: usize,
    gpu_quality: u8,
    /// Conversiones de muestra ya medidas (ver `sample.rs`).
    pub samples: crate::sample::Samples,
    /// Lo que se quiere medir y desde cuándo (se espera a que deje de cambiar).
    sample_wanted: Option<(String, std::time::Instant)>,
    convert_speed: usize,
    /// Convertir con la GPU (NVENC o AMF) en vez del procesador.
    convert_gpu: bool,
    /// Índice en `FPS`.
    fps: usize,
    audio_format: usize,
    bitrate: usize,
    /// 0: idioma original; i: `info.audio_tracks[i - 1]`.
    audio_track: usize,
    live_from_start: bool,
    clip: bool,
    clip_start: String,
    clip_end: String,
    clip_precise: bool,
    pub folder: String,
    advanced: bool,
    keep_video: bool,
    write_subs: bool,
    write_auto_subs: bool,
    /// Claves de `info.subtitles` marcadas.
    pub subtitles: Vec<String>,
    sub_format: usize,
    embed_subs: bool,
    embed_chapters: bool,
    split_chapters: bool,
    remove_chapters: String,
    sponsor: usize,
    pub sponsor_categories: Vec<&'static str>,
    write_thumbnail: bool,
    thumb_format: usize,
    write_description: bool,
    write_info_json: bool,
    write_comments: bool,
    write_link: bool,
    file_name: usize,
    embed_metadata: bool,
    embed_thumbnail: bool,
    restrict_names: bool,
    windows_names: bool,
    trim: usize,
    overwrite: bool,
    connections: usize,
    referer: String,
    user_agent: String,
    playlist_items: String,
    playlist_order: usize,
    date_after: String,
    date_before: String,
    min_size: String,
    max_size: String,
    min_duration: usize,
    skip_live: bool,
    max_downloads: String,
    sleep: usize,
    /// Se avisó que se bajará la lista entera; otro envío confirma.
    confirm_playlist: bool,
    /// Campo de texto en edición y su texto.
    pub editing: Option<(Field, TextInput)>,
    pub chooser: Option<Chooser>,
    pub multi: Option<Multi>,
    /// Videos de la lista y cuáles están marcados.
    pub list: Selection,
    /// Selector de videos de la lista, si está abierto.
    pub picker: Option<Picker>,
    /// Aviso corto, por ejemplo por qué no se pudo agregar.
    pub notice: Option<String>,
    /// Primera línea visible del formulario (la ajusta el dibujo).
    pub scroll: std::cell::Cell<usize>,
}

impl Form {
    pub fn new(info: Info, hw: hw::Info, ffmpeg_ready: bool) -> Self {
        Self::with_defaults(info, hw, ffmpeg_ready, &crate::settings::get())
    }

    /// Con las opciones de Ajustes que se le pasan (en pruebas, sin leer disco).
    pub fn with_defaults(
        info: Info,
        hw: hw::Info,
        ffmpeg_ready: bool,
        defaults: &crate::settings::Settings,
    ) -> Self {
        Self {
            title: short_title(&info.title),
            hw,
            ffmpeg_ready,
            focus: if info.photos.iter().any(|item| item.dash.is_some()) {
                Field::StoryQuality
            } else if info.photos.is_empty() {
                Field::Mode
            } else {
                // Sin música, esa fila no está: se enfoca la primera.
                if info.formats.is_empty() {
                    Field::Title
                } else {
                    Field::Photos
                }
            },
            photo_mode: 0,
            story_quality: 0,
            mode: usize::from(!info.has_video || defaults.audio),
            quality: default_quality(&qualities(&info), &defaults.quality),
            video_stream: None,
            audio_stream: None,
            container: 0,
            codec: 0,
            gpu_quality: 22,
            samples: Default::default(),
            sample_wanted: None,
            convert_speed: 1,
            // La GPU si la hay: convierte (y mide el tamaño) mucho más rápido.
            // Si no puede con el códec elegido, se usa el procesador.
            convert_gpu: true,
            fps: 0,
            audio_format: 0,
            bitrate: 0,
            audio_track: 0,
            live_from_start: false,
            clip: false,
            clip_start: String::new(),
            clip_end: String::new(),
            clip_precise: true,
            folder: home_short(&defaults.folder_path()),
            advanced: false,
            keep_video: false,
            write_subs: false,
            write_auto_subs: false,
            subtitles: Vec::new(),
            sub_format: 0,
            embed_subs: false,
            embed_chapters: false,
            split_chapters: false,
            remove_chapters: String::new(),
            sponsor: 0,
            sponsor_categories: vec!["sponsor"],
            write_thumbnail: false,
            thumb_format: 0,
            write_description: false,
            write_info_json: false,
            write_comments: false,
            write_link: false,
            file_name: if info.playlist.is_some() {
                4
            } else {
                defaults.file_name
            },
            embed_metadata: true,
            embed_thumbnail: false,
            restrict_names: false,
            windows_names: false,
            trim: 0,
            overwrite: false,
            connections: 0,
            referer: String::new(),
            user_agent: String::new(),
            playlist_items: String::new(),
            playlist_order: 0,
            date_after: String::new(),
            date_before: String::new(),
            min_size: String::new(),
            max_size: String::new(),
            min_duration: 0,
            skip_live: false,
            max_downloads: String::new(),
            sleep: 0,
            confirm_playlist: false,
            editing: None,
            chooser: None,
            multi: None,
            list: Selection::new(info.entries.clone(), info.playlist_partial),
            picker: None,
            notice: None,
            scroll: std::cell::Cell::new(0),
            info,
        }
    }

    fn audio_only(&self) -> bool {
        self.mode == 1 || !self.info.has_video
    }

    fn is_playlist(&self) -> bool {
        self.info.playlist.is_some()
    }

    /// La lista trae sus videos: se eligen con el selector en vez de escribir números.
    fn uses_picker(&self) -> bool {
        self.is_playlist() && !self.list.entries.is_empty()
    }

    /// Lo que va en `--playlist-items`; vacío es la lista entera.
    fn playlist_spec(&self) -> String {
        if self.uses_picker() {
            self.list.spec()
        } else {
            self.playlist_items.split_whitespace().collect()
        }
    }

    fn quality_list(&self) -> Vec<Quality> {
        qualities(&self.info)
    }

    fn quality_choice(&self) -> Quality {
        self.quality_list()
            .get(self.quality)
            .copied()
            .unwrap_or(Quality::Best)
    }

    #[cfg(test)]
    fn quality_index(&self, wanted: Quality) -> usize {
        self.quality_list()
            .iter()
            .position(|q| *q == wanted)
            .unwrap_or(0)
    }

    fn picking(&self) -> bool {
        !self.audio_only() && self.quality_choice() == Quality::Pick
    }

    /// Se bajan las fotos de la publicación.
    fn wants_photos(&self) -> bool {
        !self.info.photos.is_empty() && self.photo_mode < 2
    }

    /// Solo fotos: yt-dlp no tiene nada que hacer.
    fn only_photos(&self) -> bool {
        self.wants_photos() && self.photo_mode == 0
    }

    /// Se puede convertir: hay video (en una lista se convierte cada uno).
    fn can_convert(&self) -> bool {
        !self.audio_only()
    }

    /// Códec y si es con la GPU, según Códec de video y Convertir con.
    /// Si la GPU no tiene ese códec, se usa el procesador.
    fn conversion(&self) -> Option<(Codec, bool)> {
        if !self.can_convert() || (self.picking() && self.video_stream.is_none()) {
            return None;
        }
        let codec = *Codec::ALL.get(self.codec.checked_sub(CODECS.len())?)?;
        Some((codec, self.convert_gpu && self.gpu_ready(codec)))
    }

    /// La GPU está lista y tiene encoder para `codec`.
    fn gpu_ready(&self, codec: Codec) -> bool {
        matches!(self.hw.status, hw::Status::Ready) && self.hw.encoder_for(codec).is_some()
    }

    /// Conversión por GPU elegida en Códec de video.
    fn gpu_codec(&self) -> Option<Codec> {
        self.conversion()
            .filter(|(_, gpu)| *gpu)
            .map(|(codec, _)| codec)
    }

    fn container_value(&self) -> &'static str {
        if self.audio_only() {
            ""
        } else {
            CONTAINERS[self.container].0
        }
    }

    /// Si el formato puede guardar video de GPU con este códec.
    fn holds_gpu(container: &str, codec: Codec) -> bool {
        match container {
            "" | "mp4" | "mkv" => true,
            "mov" => codec != Codec::Av1,
            "webm" => codec == Codec::Av1,
            _ => false,
        }
    }

    /// El mejor formato que ya trae video y audio juntos.
    fn best_single(&self) -> Option<&Format> {
        self.info
            .formats
            .iter()
            .filter(|f| f.vcodec.is_some() && f.acodec.is_some() && f.has_video() && f.has_audio())
            .max_by(|a, b| {
                a.p().cmp(&b.p()).then(
                    a.bitrate
                        .unwrap_or(0.0)
                        .total_cmp(&b.bitrate.unwrap_or(0.0)),
                )
            })
    }

    /// Segundos que se bajan: el recorte o todo el video.
    fn wanted_seconds(&self) -> Option<(f64, f64)> {
        let full = self.info.duration_secs.filter(|s| *s > 0.0)?;
        Some(if self.clip {
            self.clip_range()
                .ok()
                .map_or((0.0, full), |(start, end)| (start, end - start))
        } else {
            (0.0, full)
        })
    }

    /// Qué medir para la conversión elegida, con una clave que la identifica.
    fn sample_job(&self) -> Option<crate::sample::Job> {
        if self.is_playlist() || self.audio_only() || self.info.is_live {
            return None;
        }
        // Mientras se revisa la GPU se usaría el procesador: se espera.
        if self.convert_gpu && matches!(self.hw.status, hw::Status::Checking) {
            return None;
        }
        let convert = self.convert()?;
        let format = self.expected_streams().0?.clone();
        format.url.as_ref()?;
        let (start, seconds) = self.wanted_seconds()?;
        let key = format!(
            "{}|{:?}|{:?}|{}|{:?}|{start:.1}|{seconds:.1}",
            format.id, convert.codec, convert.engine, convert.quality, convert.fps
        );
        Some(crate::sample::Job {
            key,
            format,
            convert,
            start,
            seconds,
        })
    }

    /// En cada cuadro: si la conversión elegida no se midió y lleva 0,3 s sin
    /// cambiar, se mide (una a la vez).
    pub fn tick_sample(&mut self) {
        let Some(job) = self.sample_job() else {
            self.sample_wanted = None;
            return;
        };
        if crate::sample::get(&self.samples, &job.key).is_some() {
            return;
        }
        match &self.sample_wanted {
            Some((key, since)) if *key == job.key => {
                if since.elapsed() >= std::time::Duration::from_millis(300)
                    && !crate::sample::busy(&self.samples)
                {
                    self.sample_wanted = None;
                    crate::sample::start(&self.samples, job);
                }
            }
            _ => self.sample_wanted = Some((job.key, std::time::Instant::now())),
        }
    }

    /// "Tamaño aprox.: 11.1 MB · al convertir ≈ 7–15 MB", bajo el enlace.
    /// Nada en listas (cada video pesa distinto) ni sin datos para calcularlo.
    pub fn size_line(&self) -> Option<String> {
        if self.is_playlist() || self.only_photos() {
            return None;
        }
        let full = self.info.duration_secs.filter(|s| *s > 0.0)?;
        let seconds = if self.clip {
            self.clip_range()
                .ok()
                .map_or(full, |(start, end)| end - start)
        } else {
            full
        };
        // Lo que se baja de cada stream: su tamaño (recortado si hay recorte)
        // o su tasa de bits por los segundos.
        let part = |f: &Format| -> Option<u64> {
            match f.size {
                Some(size) => Some((size as f64 * seconds / full) as u64),
                None => Some(crate::estimate::bytes(f.bitrate?, seconds)),
            }
        };
        let (video, audio) = self.expected_streams();
        let downloaded = match (video.and_then(part), audio.and_then(part)) {
            (None, None) => return None,
            (v, a) => v.unwrap_or(0) + a.unwrap_or(0),
        };
        let mut line = tf!(
            "Tamaño aprox.: {size}",
            size = crate::media::size_label(downloaded)
        );

        let mut measuring = false;
        let mut measured_ok = false;
        let converted = if self.audio_only() {
            // Solo audio convertido a una tasa conocida.
            match AUDIO_FORMATS[self.audio_format].0 {
                "wav" => Some(crate::estimate::bytes(1536.0, seconds)),
                "mp3" | "m4a" | "opus" => {
                    let kbps = BITRATES[self.bitrate].0.trim_end_matches('K').parse().ok();
                    let kbps =
                        kbps.filter(|k| *k > 0.0)
                            .or(match AUDIO_FORMATS[self.audio_format].0 {
                                "mp3" => Some(320.0),
                                "opus" => Some(160.0),
                                _ => Some(256.0),
                            });
                    kbps.map(|k| crate::estimate::bytes(k, seconds))
                }
                _ => None,
            }
            .map(|bytes| (bytes, bytes))
        } else {
            self.convert().and_then(|convert| {
                let video = video?;
                let (width, height) = (video.width?, video.height?);
                let fps = convert
                    .fps
                    .filter(|rate| !rate.is_empty())
                    .and_then(crate::estimate::fps)
                    .or(video.fps.map(|f| f as f64))
                    .unwrap_or(30.0);
                let kbps = crate::estimate::converted_kbps(
                    convert.codec,
                    convert.engine,
                    convert.quality,
                    width,
                    height,
                    fps,
                );
                // El audio se copia si los editores lo abren; si no, AAC a 192 kbps.
                let sound = match audio.or(video.has_audio().then_some(video)) {
                    Some(a) if editable_audio(a.acodec.as_deref().unwrap_or("")) => {
                        part(a).unwrap_or(0)
                    }
                    Some(_) => crate::estimate::bytes(192.0, seconds),
                    None => 0,
                };
                // Medido con muestras: mucho más cerca que el modelo.
                let measured = self.sample_job().and_then(|job| {
                    match crate::sample::get(&self.samples, &job.key) {
                        Some(crate::sample::Sample::Done(kbps)) => {
                            Some(Measure::Done(crate::sample::range(kbps, seconds, sound)))
                        }
                        Some(crate::sample::Sample::Failed) => None,
                        _ => Some(Measure::Measuring),
                    }
                });
                match measured {
                    Some(Measure::Measuring) => {
                        measuring = true;
                        None
                    }
                    Some(Measure::Done(range)) => {
                        measured_ok = true;
                        Some(range)
                    }
                    None => Some(crate::estimate::range(
                        crate::estimate::bytes(kbps, seconds) + sound,
                    )),
                }
            })
        };
        if measuring {
            line.push_str(&format!(" · {}", tr("al convertir: midiendo…")));
            return Some(line);
        }
        let measured = if measured_ok {
            format!(" ({})", tr("medido"))
        } else {
            String::new()
        };
        match converted {
            Some((low, high)) if low == high => line.push_str(&format!(
                " · {} ≈ {}",
                tr("al convertir"),
                crate::media::size_label(low)
            )),
            Some((low, high)) => line.push_str(&format!(
                " · {} ≈ {}{measured}",
                tr("al convertir"),
                crate::estimate::range_label(low, high)
            )),
            None => {}
        }
        Some(line)
    }

    /// "Mejor disponible (1440p vertical)".
    fn best_label(&self) -> String {
        let best = tr("Mejor disponible");
        match self.info.resolutions.first() {
            Some(r) if !self.is_playlist() => {
                let shape = if r.vertical() {
                    format!(" {}", tr("vertical"))
                } else {
                    String::new()
                };
                format!("{best} ({}p{shape})", r.p)
            }
            _ => best.to_string(),
        }
    }

    /// "1440p · 1440×2560 vertical · 2K · 60 fps · ≈ 11 MB" en un video;
    /// "Hasta 2160p (4K)" en una lista.
    fn quality_option(&self, p: u64) -> Opt {
        let Some(r) = self.info.resolutions.iter().find(|r| r.p == p) else {
            let label = QUALITIES
                .iter()
                .find(|(key, _)| key.parse::<u64>().ok() == Some(p))
                .map_or_else(|| format!("≤{p}p"), |(_, label)| tr(label).to_string());
            return Opt::plain(&label);
        };
        let mut parts = vec![format!("{p}p")];
        if let (Some(w), Some(h)) = (r.width, r.height) {
            let shape = if r.vertical() {
                format!(" {}", tr("vertical"))
            } else if r.square() {
                format!(" {}", tr("cuadrado"))
            } else {
                String::new()
            };
            parts.push(format!("{w}×{h}{shape}"));
        }
        parts.extend(r.tag().map(String::from));
        if let Some(fps) = r.fps.filter(|f| *f > 30) {
            parts.push(format!("{fps} fps"));
        }
        if r.hdr {
            parts.push("HDR".into());
        }
        if let Some(bytes) = self.estimate(r) {
            parts.push(format!("≈ {}", crate::media::size_label(bytes)));
        }
        Opt::plain(&parts.join(" · "))
    }

    /// Cuánto pesaría: el video de esa resolución más el mejor audio.
    fn estimate(&self, r: &crate::media::Resolution) -> Option<u64> {
        let seconds = self.info.duration_secs.filter(|s| *s > 0.0);
        let bytes = |size: Option<u64>, kbps: Option<f64>| {
            size.or_else(|| Some((kbps? * 1000.0 / 8.0 * seconds?) as u64))
        };
        let video = bytes(r.bytes, r.kbps)?;
        let audio = self
            .info
            .audio_streams()
            .first()
            .and_then(|a| bytes(a.size, a.bitrate))
            .unwrap_or(0);
        Some(video + audio)
    }

    // ───────────────────────────── filas ─────────────────────────────

    /// Todas las filas del formulario, en orden.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = vec![if self.wants_photos() {
            Row::new(
                Field::Title,
                tr("Carpeta"),
                Control::Text(self.title.clone(), tr("Carpeta para las fotos")),
            )
        } else if self.is_playlist() {
            Row::new(
                Field::Title,
                tr("Carpeta"),
                Control::Text(self.title.clone(), tr("Carpeta para los videos")),
            )
        } else {
            Row::new(
                Field::Title,
                tr("Título"),
                Control::Text(self.title.clone(), tr("Nombre del archivo")),
            )
        }];
        if self.info.video_in_list() {
            rows.push(Row::new(
                Field::Scope,
                tr("Este enlace"),
                self.choice_control(Field::Scope),
            ));
            if !self.info.whole_list {
                rows.push(Row::note(
                    tr("Este video también está en una lista: elige «Toda la lista» para ver sus videos y escoger cuáles bajar."),
                    Tone::Help,
                ));
            }
        }
        if self.uses_picker() {
            let reverse = self.playlist_order == 1;
            rows.push(
                Row::new(
                    Field::PlaylistItems,
                    tr("Videos"),
                    Control::Multi(if reverse {
                        tr("Todos, en orden invertido").into()
                    } else {
                        self.list.summary()
                    }),
                )
                .disabled(reverse),
            );
            if self.list.count() == 0 && !reverse {
                rows.push(Row::note(
                    tr("Marca al menos un video de la lista."),
                    Tone::Error,
                ));
            } else if self.list.partial {
                rows.push(Row::note(
                    tf!("Se leyeron los primeros {0} videos. Con todos marcados también se bajan los que siguen.", 0 = self.list.entries.len()),
                    Tone::Help,
                ));
            }
        }
        // Sin música no hay qué elegir.
        if !self.info.photos.is_empty() && !self.info.formats.is_empty() {
            rows.push(Row::new(
                Field::Photos,
                tr("Descargar"),
                self.choice_control(Field::Photos),
            ));
        }
        if self.info.photos.iter().any(|item| item.dash.is_some()) {
            rows.push(Row::new(
                Field::StoryQuality,
                tr("Calidad"),
                self.choice_control(Field::StoryQuality),
            ));
        }
        if self.info.has_video {
            rows.push(Row::new(
                Field::Mode,
                tr("Descargar"),
                self.choice_control(Field::Mode),
            ));
        }
        if self.only_photos() {
            // Las fotos se guardan tal cual: no hay nada que elegir.
        } else if self.audio_only() {
            self.audio_rows(&mut rows);
        } else {
            self.video_rows(&mut rows);
        }
        if self.info.audio_tracks.len() > 1 && !self.only_photos() {
            rows.push(Row::new(
                Field::AudioTrack,
                tr("Pista de audio"),
                self.choice_control(Field::AudioTrack),
            ));
        }
        rows.push(self.result_row());
        if let Some(tip) = self.codec_tip() {
            rows.push(Row::note(tip, Tone::Help));
        }
        if self.info.is_live {
            rows.push(Row::new(
                Field::LiveFromStart,
                tr("Directo"),
                Control::Toggle(
                    tr("Grabar desde el inicio, no desde ahora").into(),
                    self.live_from_start,
                ),
            ));
        }
        if !self.only_photos() {
            self.clip_rows(&mut rows);
        }

        rows.push(Row::new(
            Field::Folder,
            tr("Guardar en"),
            Control::Text(self.folder.clone(), tr(FOLDER_EXAMPLE)),
        ));
        let folder = folders::resolve(&self.folder);
        if !self.folder.trim().is_empty() && !folder.is_dir() {
            rows.push(Row::note(
                tr("Esta carpeta no existe todavía; se creará."),
                Tone::Help,
            ));
        }

        if !self.only_photos() {
            rows.push(Row::new(
                Field::Advanced,
                tr("Avanzado"),
                Control::Button(
                    if self.advanced {
                        tr("Ocultar opciones avanzadas")
                    } else {
                        tr("Mostrar opciones avanzadas")
                    }
                    .into(),
                ),
            ));
            if self.advanced {
                self.advanced_rows(&mut rows);
            }
        }

        rows.push(Row::info("", Control::Gap));
        rows.push(Row::new(
            Field::Queue,
            "",
            Control::Button(tr("Agregar a la cola").into()),
        ));
        rows.push(Row::new(
            Field::DownloadNow,
            "",
            Control::Button(tr("Descargar ahora").into()),
        ));
        rows
    }

    fn video_rows(&self, rows: &mut Vec<Row>) {
        rows.push(Row::new(
            Field::Quality,
            tr("Calidad"),
            self.choice_control(Field::Quality),
        ));
        let max = self.info.max_p().unwrap_or(0);
        let wanted = match self.quality_choice() {
            Quality::Upto(p) => Some(p),
            _ => None,
        };
        if wanted.is_some_and(|w| max > 0 && max < w) {
            rows.push(Row::note(
                tf!(
                    "Este video llega hasta {max}p, así que eso obtendrás.",
                    max = max
                ),
                Tone::Help,
            ));
        }
        if self.quality_choice() == Quality::Single {
            let reach = match self.best_single().and_then(|f| f.p()) {
                Some(h) => tf!("aquí llega a {h}p", h = h),
                None => tr("depende de cada video").into(),
            };
            rows.push(Row::note(
                tf!("Baja un archivo que ya trae video y audio juntos, sin que FFmpeg tenga que unir nada. Es más rápido pero suele tener menos calidad: {reach}.", reach = reach),
                Tone::Help,
            ));
        }
        if self.picking() {
            rows.push(
                Row::new(
                    Field::VideoStream,
                    tr("Stream de video"),
                    self.choice_control(Field::VideoStream),
                )
                .indent(),
            );
            rows.push(
                Row::new(
                    Field::AudioStream,
                    tr("Stream de audio"),
                    self.choice_control(Field::AudioStream),
                )
                .indent(),
            );
            if self.video_stream.is_none() && self.audio_stream.is_none() {
                rows.push(Row::note(
                    tr("Elige al menos un stream de video o de audio."),
                    Tone::Error,
                ));
            }
        }

        rows.push(Row::new(
            Field::Container,
            tr("Formato"),
            self.choice_control(Field::Container),
        ));
        // Con streams exactos también se puede convertir, si hay video.
        if !self.picking() || self.video_stream.is_some() {
            rows.push(Row::new(
                Field::Codec,
                tr("Códec de video"),
                self.choice_control(Field::Codec),
            ));
        }
        if self.can_convert() {
            self.convert_rows(rows);
        }
    }

    /// Filas de la conversión: con qué se convierte, calidad y velocidad o GPU.
    fn convert_rows(&self, rows: &mut Vec<Row>) {
        let Some((_, gpu)) = self.conversion() else {
            return;
        };
        rows.push(
            Row::new(
                Field::ConvertEngine,
                tr("Convertir con"),
                self.choice_control(Field::ConvertEngine),
            )
            .indent(),
        );
        rows.push(
            Row::new(
                Field::GpuQuality,
                tr("Calidad"),
                self.choice_control(Field::GpuQuality),
            )
            .indent(),
        );
        rows.push(Row::note(
            tr("Números más bajos guardan más detalle y pesan más (22 es una buena calidad). El original se borra solo cuando el nuevo archivo está completo."),
            Tone::Help,
        ));
        if gpu {
            rows.push(Row::note(
                tr("La GPU lee y convierte el video; si no puede leerlo, se reintenta solo leyéndolo con el procesador."),
                Tone::Help,
            ));
        } else {
            rows.push(
                Row::new(
                    Field::ConvertSpeed,
                    tr("Velocidad"),
                    self.choice_control(Field::ConvertSpeed),
                )
                .indent(),
            );
        }
        rows.push(
            Row::new(
                Field::Fps,
                tr("Fotogramas"),
                self.choice_control(Field::Fps),
            )
            .indent(),
        );
        rows.push(Row::note(
            tr("Al convertir quedan constantes (CFR): así lo reproducen bien WhatsApp, los celulares y editores como Premiere o DaVinci."),
            Tone::Help,
        ));
    }

    fn audio_rows(&self, rows: &mut Vec<Row>) {
        rows.push(Row::new(
            Field::AudioFormat,
            tr("Formato de audio"),
            self.choice_control(Field::AudioFormat),
        ));
        let lossless = !self.supports_bitrate();
        rows.push(
            Row::new(
                Field::Bitrate,
                "Bitrate",
                self.choice_control(Field::Bitrate),
            )
            .disabled(lossless),
        );
        if lossless {
            rows.push(Row::note(
                if self.audio_format == 0 {
                    tr("El audio original mantiene su calidad.")
                } else {
                    tr("Los formatos sin pérdida no tienen un bitrate fijo.")
                },
                Tone::Help,
            ));
        }
    }

    fn supports_bitrate(&self) -> bool {
        matches!(AUDIO_FORMATS[self.audio_format].0, "mp3" | "m4a" | "opus")
    }

    // ───────────────────────────── resultado ─────────────────────────────

    /// Lo que yt-dlp elegirá con estas opciones (lo mismo que haría su orden
    /// por defecto: resolución, fps, códec y bitrate).
    fn expected_streams(&self) -> (Option<&Format>, Option<&Format>) {
        let find = |id: &Option<String>| {
            id.as_ref()
                .and_then(|id| self.info.formats.iter().find(|f| &f.id == id))
        };
        let language = self
            .audio_track
            .checked_sub(1)
            .and_then(|i| self.info.audio_tracks.get(i));
        let original = self.info.audio_tracks.iter().find(|t| t.original);
        let audio = || {
            let streams = self.info.audio_streams();
            let wanted = language.or(original).map(|t| t.language.as_str());
            streams
                .iter()
                .find(|f| wanted.is_some() && f.language.as_deref() == wanted)
                .or(streams.first())
                .copied()
        };
        if self.audio_only() {
            return (None, audio());
        }
        if self.picking() {
            return (find(&self.video_stream), find(&self.audio_stream));
        }
        if self.quality_choice() == Quality::Single {
            return (self.best_single(), None);
        }
        let cap = match self.quality_choice() {
            Quality::Upto(p) => Some(p),
            _ => None,
        };
        let rank = |codec: &str| match ffmpeg_codec(codec) {
            "av1" => 4,
            "vp9" => 3,
            "hevc" => 2,
            "h264" => 1,
            _ => 0,
        };
        let preferred = ffmpeg_codec(
            CODECS
                .get(self.codec)
                .map_or("", |(v, _)| v.trim_start_matches("vcodec:")),
        );
        let all = self.info.video_streams();
        let mut videos: Vec<&Format> = all
            .iter()
            .copied()
            .filter(|f| cap.is_none_or(|cap| f.p().is_none_or(|p| p <= cap)))
            .collect();
        // Como `-S res:N` de yt-dlp: si todo pasa el tope, el más chico.
        if videos.is_empty() {
            let smallest = all.iter().filter_map(|f| f.p()).min();
            videos = all.iter().copied().filter(|f| f.p() == smallest).collect();
        }
        videos.sort_by(|a, b| {
            fn codec(f: &Format) -> &str {
                f.vcodec.as_deref().unwrap_or("")
            }
            let prefer = |f: &Format| !preferred.is_empty() && ffmpeg_codec(codec(f)) == preferred;
            prefer(b)
                .cmp(&prefer(a))
                .then(b.p().cmp(&a.p()))
                .then(b.fps.cmp(&a.fps))
                .then(rank(codec(b)).cmp(&rank(codec(a))))
                .then(
                    b.bitrate
                        .unwrap_or(0.0)
                        .total_cmp(&a.bitrate.unwrap_or(0.0)),
                )
        });
        let video = videos.first().copied();
        // Si el mejor ya trae audio, no se le junta otro.
        match video {
            Some(v) if v.has_audio() && v.acodec.is_some() => (Some(v), None),
            _ => (video, audio()),
        }
    }

    /// La fila "Resultado": de qué códecs sale el archivo, en qué formato
    /// termina y si se convierte algo.
    fn result_row(&self) -> Row {
        let (mut text, mut converts) = self.result();
        if self.wants_photos() {
            let photos = photos::count_text(&self.info.photos);
            if self.only_photos() {
                text = format!("{photos} · {}", tr("en su propia carpeta"));
                converts = false;
            } else {
                text = format!("{photos} + {text}");
            }
        }
        Row::info(tr("Archivo final"), Control::Result(text, converts))
    }

    pub fn result(&self) -> (String, bool) {
        if self.is_playlist() {
            let target = match self.container_value() {
                "" => tr("el formato que dé el sitio").to_string(),
                c => c.to_uppercase(),
            };
            let pass = container::converted_by_app(self.container_value());
            let convert = self.convert();
            let converts =
                pass || convert.is_some() || (self.audio_only() && self.audio_format != 0);
            let what = if self.audio_only() && self.audio_format != 0 {
                tf!(
                    "cada video se convierte a {0}",
                    0 = AUDIO_FORMATS[self.audio_format].0.to_uppercase()
                )
            } else if let Some(convert) = convert {
                let then = if pass {
                    tf!(" y se pasa a {target}", target = target)
                } else {
                    String::new()
                };
                tf!(
                    "cada video se convierte a {0}{then}",
                    0 = convert.describe(),
                    then = then
                )
            } else if converts {
                tf!("cada video se pasa a {target} al terminar", target = target)
            } else {
                tf!(
                    "cada video se guarda tal cual, en {target}",
                    target = target
                )
            };
            return (what, converts);
        }
        let (video, audio) = self.expected_streams();
        let vname =
            |f: &Format| codec_name(ffmpeg_codec(f.vcodec.as_deref().unwrap_or(""))).to_string();
        let aname =
            |f: &Format| codec_name(ffmpeg_codec(f.acodec.as_deref().unwrap_or(""))).to_string();

        if self.audio_only() {
            let source = audio
                .map(|a| {
                    let kbps = a
                        .bitrate
                        .map(|k| format!(" {k:.0} kbps"))
                        .unwrap_or_default();
                    format!("{}{kbps}", aname(a))
                })
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| tr("El mejor audio").into());
            return match AUDIO_FORMATS[self.audio_format].0 {
                "" => {
                    let ext = audio
                        .map(|a| a.ext.to_uppercase())
                        .unwrap_or_else(|| tr("su formato").into());
                    (
                        tf!(
                            "{source} → {ext} · sin convertir, tal como se descarga",
                            source = source,
                            ext = ext
                        ),
                        false,
                    )
                }
                format => {
                    let bitrate = if self.supports_bitrate() && self.bitrate > 0 {
                        format!(" {}", BITRATES[self.bitrate].1)
                    } else {
                        String::new()
                    };
                    (
                        tf!(
                            "{source} → {0}{bitrate} · se convierte el audio",
                            source = source,
                            0 = format.to_uppercase(),
                            bitrate = bitrate
                        ),
                        true,
                    )
                }
            };
        }

        // Lo que baja.
        let mut source = Vec::new();
        if let Some(v) = video {
            let name = vname(v);
            let height = v.p().map(|h| format!(" {h}p")).unwrap_or_default();
            source.push(if name.is_empty() {
                format!("Video{height}")
            } else {
                format!("{name}{height}")
            });
            if audio.is_none() && v.has_audio() && !aname(v).is_empty() {
                source.push(aname(v));
            }
        }
        if let Some(a) = audio {
            let name = aname(a);
            source.push(if name.is_empty() {
                "audio".into()
            } else {
                name
            });
        }
        let source = if source.is_empty() {
            tr("Lo que dé el sitio").to_string()
        } else {
            source.join(" + ")
        };

        // Códecs después de convertir.
        let gpu = self.convert();
        let mut video_codec = video
            .map(|v| ffmpeg_codec(v.vcodec.as_deref().unwrap_or("")))
            .unwrap_or("");
        let mut steps = Vec::new();
        if let Some(gpu) = &gpu {
            steps.push(tf!("video a {0}", 0 = gpu.describe()));
            video_codec = match gpu.codec {
                Codec::H264 => "h264",
                Codec::Hevc => "hevc",
                Codec::Av1 => "av1",
            };
        }
        let audio_codec = audio
            .or(video.filter(|v| v.has_audio()))
            .map(|a| ffmpeg_codec(a.acodec.as_deref().unwrap_or("")))
            .unwrap_or("");

        // Formato final y qué se recodifica para entrar en él.
        let target = self.container_value();
        let final_name = match target {
            "" => {
                let exts: Vec<&str> = [video, audio]
                    .into_iter()
                    .flatten()
                    .map(|f| f.ext.as_str())
                    .collect();
                if gpu.is_some() {
                    "MKV".to_string()
                } else if exts.iter().all(|e| matches!(*e, "mp4" | "m4a")) && !exts.is_empty() {
                    "MP4".into()
                } else if exts.iter().all(|e| *e == "webm") && !exts.is_empty() {
                    "WebM".into()
                } else if exts.len() == 1 {
                    exts[0].to_uppercase()
                } else {
                    "MKV".into()
                }
            }
            c => c.to_uppercase(),
        };
        if container::converted_by_app(target) {
            for (kind, codec) in [(Kind::Video, video_codec), (Kind::Audio, audio_codec)] {
                if codec.is_empty() {
                    continue;
                }
                if let Handling::Encode((_, label, _)) =
                    container::handling(target, kind, codec, false)
                {
                    steps.push(if kind == Kind::Video {
                        tf!("video a {0}", 0 = label)
                    } else {
                        tf!("audio a {0}", 0 = label)
                    });
                }
            }
        }

        let unknown = video.is_none() && audio.is_none();
        let detail = if steps.is_empty() {
            if unknown && container::converted_by_app(target) {
                tr("al terminar se revisa y se convierte solo lo que el formato no acepte")
                    .to_string()
            } else if container::converted_by_app(target) {
                tr("solo cambia el contenedor, sin perder calidad").to_string()
            } else {
                tr("sin convertir, tal como se descarga").to_string()
            }
        } else {
            tf!("se convierte: {0}", 0 = steps.join(", "))
        };
        (
            format!("{source} → {final_name} · {detail}"),
            !steps.is_empty(),
        )
    }

    /// Si el formato obliga a recodificar el video y el sitio ofrece el códec
    /// que ese formato acepta, sugiere preferirlo para no recodificar.
    fn codec_tip(&self) -> Option<String> {
        let target = self.container_value();
        if self.audio_only()
            || self.picking()
            || self.codec != 0
            || !container::converted_by_app(target)
        {
            return None;
        }
        let (codec, option) = match target {
            "mov" => ("h264", tr("Preferir H.264")),
            "webm" => ("vp9", tr("Preferir VP9")),
            _ => return None,
        };
        let (video, _) = self.expected_streams();
        let video_codec = ffmpeg_codec(video?.vcodec.as_deref().unwrap_or(""));
        let needs = matches!(
            container::handling(target, Kind::Video, video_codec, false),
            Handling::Encode(_)
        );
        let offered = self
            .info
            .video_streams()
            .iter()
            .any(|f| ffmpeg_codec(f.vcodec.as_deref().unwrap_or("")) == codec);
        (needs && offered).then(|| {
            tf!("Consejo: en Códec de video elige «{option}» y el video no se recodifica (puede bajar la resolución máxima).", option = option)
        })
    }

    // ───────────────────────────── recorte ─────────────────────────────

    fn clip_disabled_reason(&self) -> Option<&'static str> {
        if self.is_playlist() {
            Some(tr("Recortar funciona con un video a la vez."))
        } else if self.info.is_live {
            Some(tr("Un directo no se puede recortar antes de descargarlo."))
        } else if !self.ffmpeg_ready {
            Some(tr("Recortar necesita FFmpeg; se está instalando."))
        } else {
            None
        }
    }

    fn clip_rows(&self, rows: &mut Vec<Row>) {
        let reason = self.clip_disabled_reason();
        rows.push(
            Row::new(
                Field::Clip,
                tr("Recorte"),
                Control::Toggle(tr("Descargar solo una parte del video").into(), self.clip),
            )
            .disabled(reason.is_some()),
        );
        if !self.clip || reason.is_some() {
            rows.push(Row::note(
                reason.unwrap_or(tr("Guarda solo la parte que necesitas.")),
                Tone::Help,
            ));
            return;
        }
        rows.push(
            Row::new(
                Field::ClipStart,
                tr("Inicio"),
                Control::Text(self.clip_start.clone(), "0:00"),
            )
            .indent(),
        );
        rows.push(
            Row::new(
                Field::ClipEnd,
                tr("Fin"),
                Control::Text(self.clip_end.clone(), "0:30"),
            )
            .indent(),
        );
        rows.push(
            Row::new(
                Field::ClipCut,
                tr("Corte"),
                self.choice_control(Field::ClipCut),
            )
            .indent(),
        );
        match self.clip_range() {
            Ok((start, end)) => {
                let length = end - start;
                let text = if length < 60.0 {
                    tf!(
                        "{0} segundos elegidos",
                        0 = (length * 1000.0).round() / 1000.0
                    )
                } else {
                    tf!("{0} elegidos", 0 = format_timecode(length))
                };
                match self.info.duration_secs {
                    Some(total) => rows.push(Row::info(
                        "",
                        Control::Timeline(start / total, end / total, text),
                    )),
                    None => rows.push(Row::note(text, Tone::Help)),
                }
            }
            Err(error) => rows.push(Row::note(error, Tone::Error)),
        }
    }

    /// Ayuda de la ventana de edición de un texto.
    pub fn text_help(&self, field: Field) -> &'static str {
        if field == Field::Title && self.is_playlist() {
            tr("Carpeta dentro de «Guardar en» para los videos de la lista. Al guardar se quitan los emojis.")
        } else {
            text_help(field)
        }
    }

    /// Inicio y fin del recorte en segundos, o el problema.
    fn clip_range(&self) -> Result<(f64, f64), String> {
        let start = parse_timecode(&self.clip_start)
            .ok_or(tr("Escribe el inicio en segundos, MM:SS o HH:MM:SS."))?;
        let end = parse_timecode(&self.clip_end)
            .ok_or(tr("Escribe el fin en segundos, MM:SS o HH:MM:SS."))?;
        if end <= start {
            return Err(tr("El fin tiene que ser después del inicio.").into());
        }
        if let Some(total) = self.info.duration_secs {
            if end > total + 0.001 {
                return Err(tf!(
                    "El fin tiene que estar dentro de {0}.",
                    0 = format_timecode(total)
                ));
            }
        }
        Ok((start, end))
    }

    // ───────────────────────────── avanzadas ─────────────────────────────

    fn advanced_rows(&self, rows: &mut Vec<Row>) {
        let toggle = |field, label: &str, text: &str, on: bool| {
            Row::new(field, label, Control::Toggle(text.into(), on))
        };

        if self.audio_only() && self.audio_format != 0 {
            rows.push(toggle(
                Field::KeepVideo,
                "Audio",
                tr("Guardar también el archivo original"),
                self.keep_video,
            ));
        }

        if !self.audio_only() {
            rows.push(toggle(
                Field::WriteSubs,
                tr("Subtítulos"),
                tr("Descargar los subtítulos disponibles"),
                self.write_subs,
            ));
            rows.push(toggle(
                Field::WriteAutoSubs,
                "",
                tr("Incluir los automáticos"),
                self.write_auto_subs,
            ));
            if self.write_subs || self.write_auto_subs {
                let offered = self.offered_subtitles().len();
                let chosen: Vec<String> = self
                    .info
                    .subtitles
                    .iter()
                    .filter(|s| self.subtitles.contains(&s.key))
                    .map(|s| s.label())
                    .collect();
                let summary = if chosen.is_empty() && offered > 0 {
                    tf!(
                        "Elige entre {offered} idiomas (sin elegir: inglés)",
                        offered = offered
                    )
                } else if chosen.is_empty() {
                    tr("Sin elegir: inglés").to_string()
                } else {
                    chosen.join(", ")
                };
                rows.push(
                    Row::new(Field::SubLanguages, tr("Idiomas"), Control::Multi(summary)).indent(),
                );
                rows.push(
                    Row::new(
                        Field::SubFormat,
                        tr("Guardar como"),
                        self.choice_control(Field::SubFormat),
                    )
                    .indent(),
                );
                rows.push(
                    toggle(
                        Field::EmbedSubs,
                        "",
                        tr("Incrustar en el archivo"),
                        self.embed_subs,
                    )
                    .indent(),
                );
            }
        }

        rows.push(toggle(
            Field::EmbedChapters,
            tr("Capítulos"),
            tr("Incrustar marcas de capítulos"),
            self.embed_chapters,
        ));
        rows.push(toggle(
            Field::SplitChapters,
            "",
            tr("Guardar también cada capítulo como archivo"),
            self.split_chapters,
        ));
        rows.push(Row::new(
            Field::RemoveChapters,
            tr("Quitar capítulos"),
            Control::Text(
                self.remove_chapters.clone(),
                tr("Capítulos cuyo título contenga…"),
            ),
        ));

        rows.push(Row::new(
            Field::SponsorBlock,
            "SponsorBlock",
            self.choice_control(Field::SponsorBlock),
        ));
        if self.sponsor > 0 {
            let names: Vec<&str> = SPONSOR_CATEGORIES
                .iter()
                .filter(|(key, _, _)| self.sponsor_categories.contains(key))
                .map(|(_, label, _)| tr(label))
                .collect();
            let summary = if names.is_empty() {
                tr("Ninguno elegido").to_string()
            } else {
                names.join(", ")
            };
            rows.push(
                Row::new(
                    Field::SponsorCategories,
                    tr("Segmentos"),
                    Control::Multi(summary),
                )
                .indent(),
            );
            if names.is_empty() {
                rows.push(Row::note(
                    tr("Elige al menos un tipo de segmento."),
                    Tone::Error,
                ));
            }
        }

        rows.push(toggle(
            Field::WriteThumbnail,
            tr("Archivos extra"),
            tr("Miniatura (imagen)"),
            self.write_thumbnail,
        ));
        if self.write_thumbnail {
            rows.push(
                Row::new(
                    Field::ThumbnailFormat,
                    tr("Formato de imagen"),
                    self.choice_control(Field::ThumbnailFormat),
                )
                .indent(),
            );
        }
        rows.push(toggle(
            Field::WriteDescription,
            "",
            tr("Descripción del video (texto)"),
            self.write_description,
        ));
        rows.push(toggle(
            Field::WriteInfoJson,
            "",
            tr("Todos los metadatos (JSON)"),
            self.write_info_json,
        ));
        rows.push(toggle(
            Field::WriteComments,
            "",
            tr("Comentarios (dentro del JSON)"),
            self.write_comments,
        ));
        rows.push(toggle(
            Field::WriteLink,
            "",
            tr("Acceso directo a la página"),
            self.write_link,
        ));

        rows.push(Row::new(
            Field::FileName,
            tr("Nombre de archivo"),
            self.choice_control(Field::FileName),
        ));
        rows.push(toggle(
            Field::EmbedMetadata,
            "",
            tr("Incrustar título y metadatos"),
            self.embed_metadata,
        ));
        rows.push(toggle(
            Field::EmbedThumbnail,
            "",
            tr("Incrustar miniatura como portada"),
            self.embed_thumbnail,
        ));
        rows.push(toggle(
            Field::RestrictNames,
            "",
            tr("Nombres simples (sin espacios ni símbolos)"),
            self.restrict_names,
        ));
        rows.push(toggle(
            Field::WindowsNames,
            "",
            tr("Nombres válidos en Windows"),
            self.windows_names,
        ));
        rows.push(Row::new(
            Field::TrimNames,
            tr("Acortar nombres a"),
            self.choice_control(Field::TrimNames),
        ));
        rows.push(toggle(
            Field::Overwrite,
            "",
            tr("Reemplazar si el archivo ya existe"),
            self.overwrite,
        ));

        if self.is_playlist() {
            let reverse = self.playlist_order == 1;
            if !self.uses_picker() {
                rows.push(
                    Row::new(
                        Field::PlaylistItems,
                        tr("Videos de la lista"),
                        Control::Text(self.playlist_items.clone(), tr("Todos, o 1:10 y 1,3,8")),
                    )
                    .disabled(reverse),
                );
                if reverse {
                    rows.push(Row::note(
                        tr("En orden invertido se baja la lista entera."),
                        Tone::Help,
                    ));
                } else if !self.playlist_items.trim().is_empty() && !items_ok(&self.playlist_items)
                {
                    rows.push(Row::note(
                        tr("Usa números, rangos como 1:10 o saltos como 1:20:2, separados por comas."),
                        Tone::Error,
                    ));
                }
            }
            rows.push(Row::new(
                Field::PlaylistOrder,
                tr("Orden"),
                self.choice_control(Field::PlaylistOrder),
            ));
            rows.push(Row::new(
                Field::DateAfter,
                tr("Subidos desde"),
                Control::Text(self.date_after.clone(), tr("AAAA-MM-DD, cualquiera")),
            ));
            rows.push(Row::new(
                Field::DateBefore,
                tr("Subidos hasta"),
                Control::Text(self.date_before.clone(), tr("AAAA-MM-DD, cualquiera")),
            ));
            rows.push(Row::new(
                Field::MinSize,
                tr("Archivo más chico"),
                Control::Text(self.min_size.clone(), tr("MB, cualquiera")),
            ));
            rows.push(Row::new(
                Field::MaxSize,
                tr("Archivo más grande"),
                Control::Text(self.max_size.clone(), tr("MB, cualquiera")),
            ));
            rows.push(Row::new(
                Field::MinDuration,
                tr("Saltar más cortos"),
                self.choice_control(Field::MinDuration),
            ));
            rows.push(toggle(
                Field::SkipLive,
                "",
                tr("Saltar directos y estrenos"),
                self.skip_live,
            ));
            rows.push(Row::new(
                Field::MaxDownloads,
                tr("Parar después de"),
                Control::Text(self.max_downloads.clone(), tr("Todos los videos")),
            ));
            rows.push(Row::new(
                Field::SleepInterval,
                tr("Pausa entre videos"),
                self.choice_control(Field::SleepInterval),
            ));
        }

        rows.push(Row::new(
            Field::Connections,
            tr("Conexiones"),
            self.choice_control(Field::Connections),
        ));
        rows.push(Row::new(
            Field::Referer,
            "Referer",
            Control::Text(
                self.referer.clone(),
                tr("Página donde está el video, si hace falta"),
            ),
        ));
        rows.push(Row::new(
            Field::UserAgent,
            "User agent",
            Control::Text(self.user_agent.clone(), tr("Automático")),
        ));
    }

    // ───────────────────────────── opciones ─────────────────────────────

    fn choice_control(&self, field: Field) -> Control {
        let (options, index) = self.options(field);
        Control::Choice(options, index)
    }

    /// Opciones de una fila de elección y la elegida.
    pub fn options(&self, field: Field) -> (Vec<Opt>, usize) {
        let plain = |items: &[&str]| items.iter().map(|s| Opt::new(*s)).collect::<Vec<_>>();
        let second =
            |items: &[(&str, &str)]| items.iter().map(|(_, s)| Opt::new(*s)).collect::<Vec<_>>();
        match field {
            Field::Scope => (
                plain(&[tr("Solo este video"), tr("Toda la lista (elegir videos)")]),
                usize::from(self.info.whole_list),
            ),
            Field::StoryQuality => {
                let height = self
                    .info
                    .photos
                    .iter()
                    .filter_map(|item| item.dash.as_ref().map(|dash| dash.height))
                    .max()
                    .unwrap_or(0);
                let mut options = vec![Opt::new(tf!("La mejor ({0}p)", 0 = height))];
                // Sin la versión de siempre, no hay otra que elegir.
                let compatible = self.info.photos.iter().any(|item| !item.urls.is_empty());
                options.push(
                    Opt::new("MP4 H.264, el más compatible (720p o menos)").disabled(!compatible),
                );
                (options, self.story_quality)
            }
            Field::Photos => (
                plain(&["Fotos", "Fotos y música", "Solo música"]),
                self.photo_mode,
            ),
            Field::Mode => (plain(&[tr("Video"), tr("Solo audio")]), self.mode),
            Field::Quality => {
                let single = QUALITIES[QUALITIES.len() - 1].1;
                let options = self
                    .quality_list()
                    .into_iter()
                    .map(|quality| match quality {
                        Quality::Best => Opt::plain(&self.best_label()),
                        Quality::Upto(p) => self.quality_option(p),
                        // Sin formatos con video y audio juntos, no tiene qué bajar.
                        Quality::Single
                            if !self.is_playlist()
                                && !self.info.formats.is_empty()
                                && self.best_single().is_none() =>
                        {
                            Opt::new(tf!("{0} (este video no tiene)", 0 = tr(single)))
                                .disabled(true)
                        }
                        Quality::Single => Opt::new(single),
                        Quality::Pick => {
                            let reason = if self.is_playlist() {
                                tr(" (en una lista no)")
                            } else {
                                ""
                            };
                            Opt::new(tf!("Elegir streams exactos…{reason}", reason = reason))
                                .disabled(self.info.formats.is_empty() || self.is_playlist())
                        }
                    })
                    .collect();
                (options, self.quality)
            }
            Field::VideoStream => {
                let mut options = vec![Opt::new(tr("Ninguno, solo audio"))];
                options.extend(
                    self.info
                        .video_streams()
                        .iter()
                        .map(|f| Opt::new(f.label())),
                );
                let index = self
                    .video_stream
                    .as_ref()
                    .and_then(|id| self.info.video_streams().iter().position(|f| &f.id == id))
                    .map_or(0, |i| i + 1);
                (options, index)
            }
            Field::AudioStream => {
                let mut options = vec![Opt::new(tr("Ninguno, o el que trae el video"))];
                options.extend(
                    self.info
                        .audio_streams()
                        .iter()
                        .map(|f| Opt::new(f.label())),
                );
                let index = self
                    .audio_stream
                    .as_ref()
                    .and_then(|id| self.info.audio_streams().iter().position(|f| &f.id == id))
                    .map_or(0, |i| i + 1);
                (options, index)
            }
            Field::Container => {
                // Al convertir, los formatos que no aceptan ese códec se deshabilitan.
                let converted = self.conversion().map(|(codec, _)| codec);
                let options = CONTAINERS
                    .iter()
                    .map(|(value, label)| match converted {
                        Some(codec) if !Self::holds_gpu(value, codec) => Opt::new(tf!(
                            "{label} (no acepta {0} convertido)",
                            label = label,
                            0 = codec.label()
                        ))
                        .disabled(true),
                        _ => Opt::new(*label),
                    })
                    .collect();
                (options, self.container)
            }
            Field::Codec => {
                // Con streams exactos el códec ya está elegido: no hay qué preferir.
                let picking = self.picking();
                let mut options: Vec<Opt> = CODECS
                    .iter()
                    .enumerate()
                    .map(|(i, (_, s))| {
                        let opt = if picking && i > 0 {
                            Opt::new(tf!("{s} (ya elegiste el stream)", s = s)).disabled(true)
                        } else if picking {
                            Opt::new(tr("El del stream elegido"))
                        } else {
                            Opt::new(*s)
                        };
                        opt.group(tr("Mantener como se descarga"))
                    })
                    .collect();
                // Se ofrece si FFmpeg lo puede hacer con el procesador o con la GPU.
                let container_now = CONTAINERS[self.container].0;
                for codec in Codec::ALL {
                    let name = match codec {
                        Codec::H264 => tr("Convertir a H.264, el más compatible"),
                        Codec::Hevc => tr("Convertir a H.265, archivos más pequeños"),
                        Codec::Av1 => tr("Convertir a AV1, los más pequeños"),
                    };
                    let why = if matches!(self.hw.status, hw::Status::Checking) {
                        Some(tr("revisando FFmpeg").into())
                    } else if !self.hw.cpu_has(codec) && !self.gpu_ready(codec) {
                        Some(tr("este FFmpeg no lo tiene").into())
                    } else if !Self::holds_gpu(container_now, codec) {
                        Some(tf!("{0} no lo acepta", 0 = container_now.to_uppercase()))
                    } else {
                        None
                    };
                    let label = match &why {
                        None => name.to_string(),
                        Some(why) => format!("{name} ({why})"),
                    };
                    options.push(
                        Opt::new(label)
                            .group(tr("Convertir con FFmpeg"))
                            .disabled(why.is_some()),
                    );
                }
                (options, self.codec)
            }
            Field::GpuQuality => (
                (1..=51)
                    .map(|q| {
                        Opt::new(if q == 22 {
                            tr("22 (equilibrada)").to_string()
                        } else {
                            q.to_string()
                        })
                    })
                    .collect(),
                usize::from(self.gpu_quality - 1),
            ),
            Field::ConvertSpeed => (plain(&SPEEDS), self.convert_speed),
            Field::Fps => (FPS.iter().map(|(_, s)| Opt::new(*s)).collect(), self.fps),
            Field::ConvertEngine => {
                let (codec, gpu) = self.conversion().unwrap_or((Codec::H264, false));
                let cpu = if self.hw.cpu_has(codec) {
                    Opt::new(tr("Procesador (CPU)"))
                } else {
                    Opt::new(tr("Procesador (CPU) (este FFmpeg no lo tiene)")).disabled(true)
                };
                let why = match &self.hw.status {
                    hw::Status::Checking => Some(tr("revisando la GPU").to_string()),
                    hw::Status::Unavailable(why) => Some(why.clone()),
                    hw::Status::Ready if self.hw.encoder_for(codec).is_none() => {
                        Some(tf!("esta GPU no tiene {0}", 0 = codec.label()))
                    }
                    hw::Status::Ready => None,
                };
                let name = match self.hw.encoder_for(codec) {
                    Some(e) => format!("GPU ({})", e.provider.label()),
                    None if cfg!(target_os = "macos") => "GPU (Apple)".to_string(),
                    None => tr("GPU (NVIDIA, AMD o Intel)").to_string(),
                };
                let gpu_opt = match why {
                    None => Opt::new(name),
                    Some(why) => Opt::new(format!("{name} ({why})")).disabled(true),
                };
                (vec![cpu, gpu_opt], usize::from(gpu))
            }
            Field::AudioFormat => (second(&AUDIO_FORMATS), self.audio_format),
            Field::Bitrate => (second(&BITRATES), self.bitrate),
            Field::AudioTrack => {
                let mut options = vec![Opt::new(tr("Idioma original"))];
                options.extend(self.info.audio_tracks.iter().map(|t| Opt::new(t.label())));
                (options, self.audio_track)
            }
            Field::ClipCut => (
                plain(&[
                    tr("Preciso, recodifica en los cortes"),
                    tr("Rápido, corta en el keyframe más cercano"),
                ]),
                usize::from(!self.clip_precise),
            ),
            Field::SubFormat => (second(&SUB_FORMATS), self.sub_format),
            Field::SponsorBlock => (
                plain(&[
                    tr("No"),
                    tr("Marcar segmentos como capítulos"),
                    tr("Quitar los segmentos del archivo"),
                ]),
                self.sponsor,
            ),
            Field::ThumbnailFormat => (second(&THUMB_FORMATS), self.thumb_format),
            Field::FileName => {
                // "Número en la lista" solo tiene sentido en una lista.
                let count = if self.is_playlist() {
                    FILE_NAMES.len()
                } else {
                    FILE_NAMES.len() - 1
                };
                (plain(&FILE_NAMES[..count]), self.file_name)
            }
            Field::TrimNames => (second(&TRIMS), self.trim),
            Field::Connections => (second(&CONNECTIONS), self.connections),
            Field::PlaylistOrder => (
                plain(&[
                    tr("Como está la lista"),
                    tr("Invertida, lo más antiguo primero en canales"),
                    tr("Aleatoria"),
                ]),
                self.playlist_order,
            ),
            Field::MinDuration => (second(&MIN_DURATIONS), self.min_duration),
            Field::SleepInterval => (second(&SLEEPS), self.sleep),
            _ => (Vec::new(), 0),
        }
    }

    fn choose(&mut self, field: Field, index: usize) {
        match field {
            Field::Mode => {
                self.mode = index;
                if index == 1 && self.quality_choice() == Quality::Pick {
                    self.quality = 0;
                }
            }
            Field::Quality => {
                self.quality = index;
                if self.quality_choice() == Quality::Pick {
                    // "Preferir H.264/VP9/AV1" no aplica: se queda el del stream.
                    if self.codec < CODECS.len() {
                        self.codec = 0;
                    }
                    // Empieza con el mejor de cada uno.
                    if self.video_stream.is_none() {
                        self.video_stream = self.info.video_streams().first().map(|f| f.id.clone());
                    }
                    if self.audio_stream.is_none() {
                        self.audio_stream = self.info.audio_streams().first().map(|f| f.id.clone());
                    }
                }
            }
            Field::VideoStream => {
                self.video_stream = index
                    .checked_sub(1)
                    .and_then(|i| self.info.video_streams().get(i).map(|f| f.id.clone()));
            }
            Field::AudioStream => {
                self.audio_stream = index
                    .checked_sub(1)
                    .and_then(|i| self.info.audio_streams().get(i).map(|f| f.id.clone()));
            }
            Field::Photos => self.photo_mode = index,
            Field::StoryQuality => self.story_quality = index,
            Field::Container => self.container = index,
            Field::Codec => self.codec = index,
            Field::GpuQuality => self.gpu_quality = (index + 1) as u8,
            Field::ConvertSpeed => self.convert_speed = index,
            Field::Fps => self.fps = index,
            Field::ConvertEngine => self.convert_gpu = index == 1,
            Field::AudioFormat => {
                self.audio_format = index;
                if !self.supports_bitrate() {
                    self.bitrate = 0;
                }
            }
            Field::Bitrate => self.bitrate = index,
            Field::AudioTrack => self.audio_track = index,
            Field::ClipCut => self.clip_precise = index == 0,
            Field::SubFormat => self.sub_format = index,
            Field::SponsorBlock => {
                self.sponsor = index;
                // Al quitar del archivo no sirven los que solo se pueden marcar.
                if index == 2 {
                    self.sponsor_categories.retain(|key| {
                        SPONSOR_CATEGORIES
                            .iter()
                            .any(|(k, _, removable)| k == key && *removable)
                    });
                }
            }
            Field::ThumbnailFormat => self.thumb_format = index,
            Field::FileName => self.file_name = index,
            Field::TrimNames => self.trim = index,
            Field::Connections => self.connections = index,
            Field::PlaylistOrder => {
                self.playlist_order = index;
                if index == 1 {
                    self.playlist_items.clear();
                }
            }
            Field::MinDuration => self.min_duration = index,
            Field::SleepInterval => self.sleep = index,
            _ => {}
        }
    }

    fn toggle(&mut self, field: Field) {
        let slot = match field {
            Field::LiveFromStart => &mut self.live_from_start,
            Field::Clip => {
                self.clip = !self.clip;
                if self.clip {
                    let end = self.info.duration_secs.unwrap_or(30.0);
                    self.clip_start = "0:00".into();
                    self.clip_end = format_timecode(end);
                    self.clip_precise = true;
                }
                return;
            }
            Field::KeepVideo => &mut self.keep_video,
            Field::WriteSubs => &mut self.write_subs,
            Field::WriteAutoSubs => &mut self.write_auto_subs,
            Field::EmbedSubs => &mut self.embed_subs,
            Field::EmbedChapters => &mut self.embed_chapters,
            Field::SplitChapters => &mut self.split_chapters,
            Field::WriteThumbnail => &mut self.write_thumbnail,
            Field::WriteDescription => &mut self.write_description,
            Field::WriteInfoJson => &mut self.write_info_json,
            Field::WriteComments => &mut self.write_comments,
            Field::WriteLink => &mut self.write_link,
            Field::EmbedMetadata => &mut self.embed_metadata,
            Field::EmbedThumbnail => &mut self.embed_thumbnail,
            Field::RestrictNames => &mut self.restrict_names,
            Field::WindowsNames => &mut self.windows_names,
            Field::Overwrite => &mut self.overwrite,
            Field::SkipLive => &mut self.skip_live,
            _ => return,
        };
        *slot = !*slot;
    }

    fn text_mut(&mut self, field: Field) -> Option<&mut String> {
        Some(match field {
            Field::Title => &mut self.title,
            Field::ClipStart => &mut self.clip_start,
            Field::ClipEnd => &mut self.clip_end,
            Field::Folder => &mut self.folder,
            Field::RemoveChapters => &mut self.remove_chapters,
            Field::Referer => &mut self.referer,
            Field::UserAgent => &mut self.user_agent,
            Field::PlaylistItems => &mut self.playlist_items,
            Field::DateAfter => &mut self.date_after,
            Field::DateBefore => &mut self.date_before,
            Field::MinSize => &mut self.min_size,
            Field::MaxSize => &mut self.max_size,
            Field::MaxDownloads => &mut self.max_downloads,
            _ => return None,
        })
    }

    /// Subtítulos que se pueden elegir: los escritos y, si se pidió, los automáticos.
    fn offered_subtitles(&self) -> Vec<&crate::media::Subtitle> {
        self.info
            .subtitles
            .iter()
            .filter(|s| (!s.automatic && self.write_subs) || (s.automatic && self.write_auto_subs))
            .collect()
    }

    /// Opciones de la lista de marcar: (clave, texto, marcada, deshabilitada).
    pub fn multi_items(&self) -> Vec<(String, String, bool, bool)> {
        let Some(multi) = self.multi.as_ref() else {
            return Vec::new();
        };
        let filter = multi.filter.to_lowercase();
        let items: Vec<(String, String, bool, bool)> = match multi.field {
            Field::SubLanguages => self
                .offered_subtitles()
                .into_iter()
                .map(|s| {
                    (
                        s.key.clone(),
                        s.label(),
                        self.subtitles.contains(&s.key),
                        false,
                    )
                })
                .collect(),
            Field::SponsorCategories => SPONSOR_CATEGORIES
                .iter()
                .map(|(key, label, removable)| {
                    (
                        key.to_string(),
                        tr(label).to_string(),
                        self.sponsor_categories.contains(key),
                        self.sponsor == 2 && !removable,
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        items
            .into_iter()
            .filter(|(key, label, _, _)| {
                filter.is_empty()
                    || label.to_lowercase().contains(&filter)
                    || key.to_lowercase().contains(&filter)
            })
            .collect()
    }

    // ───────────────────────────── teclas ─────────────────────────────

    /// Filas que se pueden enfocar, en orden.
    fn focusable(&self) -> Vec<Field> {
        self.rows()
            .into_iter()
            .filter(|r| !r.disabled)
            .filter_map(|r| r.field)
            .collect()
    }

    fn move_focus(&mut self, delta: isize) {
        let fields = self.focusable();
        let index = fields.iter().position(|f| *f == self.focus).unwrap_or(0) as isize;
        let next = (index + delta).rem_euclid(fields.len() as isize) as usize;
        self.focus = fields[next];
    }

    /// Si la fila enfocada desapareció (cambió el modo, etc.), enfoca la más cercana.
    fn keep_focus_visible(&mut self, before: &[Field]) {
        let fields = self.focusable();
        if fields.contains(&self.focus) {
            return;
        }
        let old = before.iter().position(|f| *f == self.focus).unwrap_or(0);
        self.focus = before[..old]
            .iter()
            .rev()
            .find(|f| fields.contains(f))
            .copied()
            .unwrap_or(fields[0]);
    }

    pub fn on_key(&mut self, key: KeyEvent) -> Action {
        self.notice = None;
        let before = self.focusable();
        let action = self.handle_key(key);
        self.keep_focus_visible(&before);
        // Cualquier otra tecla deja sin efecto el aviso de "lista entera".
        if !matches!(
            key.code,
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Char('d') | KeyCode::Char('q')
        ) {
            self.confirm_playlist = false;
        }
        action
    }

    fn handle_key(&mut self, key: KeyEvent) -> Action {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(picker) = self.picker.as_mut() {
            if picker.on_key(key, &mut self.list) != Outcome::Stay {
                self.picker = None;
            }
            return Action::None;
        }
        if self.multi.is_some() {
            self.multi_key(key);
            return Action::None;
        }
        if self.chooser.is_some() {
            return self.chooser_key(key);
        }
        if let Some((field, mut text)) = self.editing.take() {
            match key.code {
                KeyCode::Enter => {
                    self.save_text(field, text.value());
                    return Action::None;
                }
                KeyCode::Esc => return Action::None,
                KeyCode::Char('y') if ctrl => {
                    crate::clipboard::copy(&text.value());
                    self.notice = Some(tr("Texto copiado").into());
                }
                KeyCode::Char('v') if ctrl => {
                    if let Some(pasted) = crate::clipboard::paste() {
                        text.insert_str(pasted.trim());
                    }
                }
                // En la carpeta, Tab completa el nombre.
                KeyCode::Tab if field == Field::Folder => {
                    if let Some(completed) = complete_folder(&text.value()) {
                        text.set(&completed);
                    }
                }
                _ => {
                    text.handle_key(key);
                }
            }
            self.editing = Some((field, text));
            return Action::None;
        }

        let field = self.focus;
        match key.code {
            KeyCode::Esc => return Action::Cancel,
            // Copiar el texto de la fila sin abrirla.
            KeyCode::Char('y') if ctrl => {
                if let Some(Control::Text(value, _)) = self.control(field) {
                    crate::clipboard::copy(&value);
                    self.notice = Some(tr("Texto copiado").into());
                }
            }
            KeyCode::Char('d') if ctrl => return self.submit(true),
            KeyCode::Char('q') if ctrl => return self.submit(false),
            KeyCode::Up | KeyCode::BackTab | KeyCode::Char('k') => self.move_focus(-1),
            KeyCode::Down | KeyCode::Tab | KeyCode::Char('j') => self.move_focus(1),
            KeyCode::Left | KeyCode::Char('h') => return self.step(field, -1),
            KeyCode::Right | KeyCode::Char('l') => return self.step(field, 1),
            KeyCode::Char(' ') => return self.activate(field),
            KeyCode::Enter => match self.control(field) {
                Some(Control::Button(_) | Control::Text(..) | Control::Multi(_)) => {
                    return self.activate(field)
                }
                _ => return self.submit(false),
            },
            _ => {}
        }
        Action::None
    }

    fn save_text(&mut self, field: Field, text: String) {
        let value = text.trim().to_string();
        match field {
            Field::Title => {
                let clean = clean_title(&value);
                if !clean.is_empty() {
                    self.title = clean;
                }
            }
            Field::Folder if value.is_empty() => {}
            // Queda a la vista la carpeta real: "Videos" → la de videos del sistema.
            Field::Folder => self.folder = home_short(&folders::resolve(&value)),
            _ => {
                if let Some(slot) = self.text_mut(field) {
                    *slot = value;
                }
            }
        }
    }

    fn control(&self, field: Field) -> Option<Control> {
        self.rows()
            .into_iter()
            .find(|r| r.field == Some(field))
            .map(|r| r.control)
    }

    /// ←→: cambia la opción (saltando las deshabilitadas) o el interruptor.
    fn step(&mut self, field: Field, delta: isize) -> Action {
        if field == Field::Scope {
            return Action::Reanalyze(!self.info.whole_list);
        }
        match self.control(field) {
            Some(Control::Choice(options, index)) => {
                let len = options.len() as isize;
                let mut next = index as isize;
                for _ in 0..len {
                    next = (next + delta).rem_euclid(len);
                    if !options[next as usize].disabled {
                        self.choose(field, next as usize);
                        break;
                    }
                }
            }
            Some(Control::Toggle(..)) => self.toggle(field),
            _ => {}
        }
        Action::None
    }

    /// Espacio (y Enter en botones y textos); también el clic del mouse.
    pub fn activate(&mut self, field: Field) -> Action {
        match self.control(field) {
            Some(Control::Choice(options, index)) if !options.is_empty() => {
                self.chooser = Some(Chooser {
                    field,
                    cursor: index,
                });
            }
            Some(Control::Toggle(..)) => self.toggle(field),
            Some(Control::Text(value, _)) => self.editing = Some((field, TextInput::new(&value))),
            Some(Control::Multi(_)) if field == Field::PlaylistItems => {
                self.picker = Some(Picker::open(&self.list));
            }
            Some(Control::Multi(_)) => {
                self.multi = Some(Multi {
                    field,
                    filter: String::new(),
                    cursor: 0,
                })
            }
            Some(Control::Button(_)) => match field {
                Field::Advanced => self.advanced = !self.advanced,
                Field::Queue => return self.submit(false),
                Field::DownloadNow => return self.submit(true),
                _ => {}
            },
            _ => {}
        }
        Action::None
    }

    /// Clic en una fila: la enfoca y, si ya estaba enfocada, la activa.
    pub fn click(&mut self, field: Field) -> Action {
        self.notice = None;
        if let Some((editing, text)) = self.editing.take() {
            self.save_text(editing, text.value());
        }
        let before = self.focusable();
        if !before.contains(&field) {
            return Action::None;
        }
        let action = if self.focus == field
            || matches!(
                self.control(field),
                Some(Control::Button(_) | Control::Toggle(..))
            ) {
            self.focus = field;
            self.activate(field)
        } else {
            self.focus = field;
            Action::None
        };
        self.keep_focus_visible(&before);
        action
    }

    /// Rueda del mouse sobre el formulario o sus listas.
    pub fn wheel(&mut self, down: bool) {
        let key = KeyEvent::from(if down { KeyCode::Down } else { KeyCode::Up });
        if let Some(picker) = self.picker.as_mut() {
            picker.on_key(key, &mut self.list);
        } else if self.chooser.is_some() {
            let _ = self.chooser_key(key);
        } else if self.multi.is_some() {
            self.multi_key(key);
        } else if self.editing.is_none() {
            self.move_focus(if down { 1 } else { -1 });
        }
    }

    /// Clic en una opción de la lista abierta.
    pub fn click_option(&mut self, index: usize) -> Action {
        if let Some(picker) = self.picker.as_mut() {
            picker.click(index, &mut self.list);
            return Action::None;
        }
        if let Some(chooser) = self.chooser.as_mut() {
            chooser.cursor = index;
            return self.chooser_key(KeyEvent::from(KeyCode::Enter));
        }
        if let Some(multi) = self.multi.as_mut() {
            multi.cursor = index;
            self.multi_key(KeyEvent::from(KeyCode::Char(' ')));
        }
        Action::None
    }

    /// Cierra la lista abierta (clic fuera de ella).
    pub fn close_popup(&mut self) {
        self.picker = None;
        self.chooser = None;
        self.multi = None;
    }

    pub fn on_paste(&mut self, text: &str) {
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        if let Some((_, editing)) = self.editing.as_mut() {
            editing.insert_str(&clean);
        } else if let Some(picker) = self.picker.as_mut() {
            picker.searching = true;
            picker.filter.push_str(&clean);
            picker.cursor = 0;
        } else if let Some(multi) = self.multi.as_mut() {
            multi.filter.push_str(&clean);
            multi.cursor = 0;
        }
    }

    fn chooser_key(&mut self, key: KeyEvent) -> Action {
        let Some(field) = self.chooser.as_ref().map(|c| c.field) else {
            return Action::None;
        };
        let (options, _) = self.options(field);
        let count = options.len().max(1);
        let Some(chooser) = self.chooser.as_mut() else {
            return Action::None;
        };
        // Mueve saltando las opciones deshabilitadas.
        let step = |from: usize, delta: isize| {
            let mut next = from as isize;
            for _ in 0..count {
                next = (next + delta).rem_euclid(count as isize);
                if !options[next as usize].disabled {
                    return next as usize;
                }
            }
            from
        };
        match key.code {
            KeyCode::Esc => self.chooser = None,
            KeyCode::Up | KeyCode::Char('k') => chooser.cursor = step(chooser.cursor, -1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                chooser.cursor = step(chooser.cursor, 1)
            }
            KeyCode::PageUp => chooser.cursor = chooser.cursor.saturating_sub(10),
            KeyCode::PageDown => chooser.cursor = (chooser.cursor + 10).min(count - 1),
            KeyCode::Home => chooser.cursor = 0,
            KeyCode::End => chooser.cursor = count - 1,
            KeyCode::Enter | KeyCode::Char(' ') => {
                let index = chooser.cursor;
                if index < options.len() && !options[index].disabled {
                    self.chooser = None;
                    if field == Field::Scope {
                        if (index == 1) != self.info.whole_list {
                            return Action::Reanalyze(index == 1);
                        }
                        return Action::None;
                    }
                    self.choose(field, index);
                }
            }
            _ => {}
        }
        Action::None
    }

    fn multi_key(&mut self, key: KeyEvent) {
        let items = self.multi_items();
        let Some(multi) = self.multi.as_mut() else {
            return;
        };
        let field = multi.field;
        let count = items.len().max(1);
        match key.code {
            KeyCode::Esc | KeyCode::Enter => self.multi = None,
            KeyCode::Up => multi.cursor = (multi.cursor + count - 1) % count,
            KeyCode::Down | KeyCode::Tab => multi.cursor = (multi.cursor + 1) % count,
            KeyCode::PageUp => multi.cursor = multi.cursor.saturating_sub(10),
            KeyCode::PageDown => multi.cursor = (multi.cursor + 10).min(count - 1),
            KeyCode::Char(' ') => {
                if let Some((key, _, checked, disabled)) = items.get(multi.cursor) {
                    if !disabled {
                        self.mark(field, key, !checked);
                    }
                }
            }
            KeyCode::Backspace => {
                multi.filter.pop();
                multi.cursor = 0;
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                multi.filter.push(c);
                multi.cursor = 0;
            }
            _ => {}
        }
    }

    fn mark(&mut self, field: Field, key: &str, on: bool) {
        match field {
            Field::SubLanguages => {
                self.subtitles.retain(|k| k != key);
                if on {
                    self.subtitles.push(key.to_string());
                }
            }
            Field::SponsorCategories => {
                self.sponsor_categories.retain(|k| *k != key);
                if on {
                    if let Some((k, _, _)) = SPONSOR_CATEGORIES.iter().find(|(k, _, _)| *k == key) {
                        self.sponsor_categories.push(k);
                    }
                }
            }
            _ => {}
        }
    }

    // ───────────────────────────── envío ─────────────────────────────

    /// El primer problema que impide descargar, con la fila donde está.
    fn problem(&self) -> Option<(Field, String)> {
        if self.only_photos() {
            return None;
        }
        if self.picking() && self.video_stream.is_none() && self.audio_stream.is_none() {
            return Some((
                Field::VideoStream,
                tr("Elige un stream de video o de audio.").into(),
            ));
        }
        if let Some((codec, false)) = self.conversion() {
            if !self.hw.cpu_has(codec) {
                return Some((
                    Field::ConvertEngine,
                    tf!("Este FFmpeg no puede convertir a {0}.", 0 = codec.label()),
                ));
            }
            if !Self::holds_gpu(self.container_value(), codec) {
                return Some((
                    Field::Container,
                    tr("Ese formato no acepta el video convertido.").into(),
                ));
            }
        }
        if let Some(codec) = self.gpu_codec() {
            if self.hw.encoder_for(codec).is_none() {
                return Some((
                    Field::Codec,
                    tr("La conversión por GPU no está disponible aquí.").into(),
                ));
            }
            if !Self::holds_gpu(self.container_value(), codec) {
                return Some((
                    Field::Container,
                    tr("Ese formato no acepta el video convertido en la GPU.").into(),
                ));
            }
        }
        if self.clip {
            if let Some(reason) = self.clip_disabled_reason() {
                return Some((Field::Clip, reason.into()));
            }
            if let Err(error) = self.clip_range() {
                return Some((Field::ClipStart, error));
            }
        }
        if self.sponsor > 0 && self.sponsor_categories.is_empty() {
            return Some((
                Field::SponsorCategories,
                tr("Elige al menos un tipo de segmento de SponsorBlock.").into(),
            ));
        }
        if !self.referer.trim().is_empty()
            && !(self.referer.starts_with("http://") || self.referer.starts_with("https://"))
        {
            return Some((
                Field::Referer,
                tr("El referer tiene que ser un enlace http o https.").into(),
            ));
        }
        if self.uses_picker() && self.playlist_order != 1 && self.list.count() == 0 {
            return Some((
                Field::PlaylistItems,
                tr("Marca al menos un video de la lista.").into(),
            ));
        }
        if self.is_playlist() {
            if !self.uses_picker()
                && !self.playlist_items.trim().is_empty()
                && !items_ok(&self.playlist_items)
            {
                return Some((
                    Field::PlaylistItems,
                    tr("Revisa los videos de la lista: por ejemplo 1:10 o 1,3,8.").into(),
                ));
            }
            for (field, value, what) in [
                (Field::DateAfter, &self.date_after, tr("la fecha desde")),
                (Field::DateBefore, &self.date_before, tr("la fecha hasta")),
            ] {
                if !value.trim().is_empty() && date(value).is_none() {
                    return Some((field, tf!("Escribe {what} como AAAA-MM-DD.", what = what)));
                }
            }
            for (field, value, what) in [
                (Field::MinSize, &self.min_size, tr("el tamaño mínimo")),
                (Field::MaxSize, &self.max_size, tr("el tamaño máximo")),
                (
                    Field::MaxDownloads,
                    &self.max_downloads,
                    tr("cuántos videos bajar"),
                ),
            ] {
                if !value.trim().is_empty() && value.trim().parse::<u32>().map_or(true, |n| n == 0)
                {
                    return Some((
                        field,
                        tf!("Escribe {what} como un número entero.", what = what),
                    ));
                }
            }
        }
        None
    }

    fn submit(&mut self, now: bool) -> Action {
        if let Some((field, message)) = self.problem() {
            self.notice = Some(message);
            if self.rows().iter().all(|r| r.field != Some(field)) {
                self.advanced = true;
            }
            self.focus = field;
            return Action::None;
        }
        // Una lista entera sin límite: se pide confirmar con otro envío.
        if let Some(count) = self.info.playlist {
            let limited = (!self.playlist_spec().is_empty() && self.playlist_order != 1)
                || !self.max_downloads.trim().is_empty();
            if !limited && !self.confirm_playlist {
                self.confirm_playlist = true;
                self.notice = Some(tf!(
                    "Se descargarán los {count} videos de la lista. Presiona otra vez para seguir.",
                    count = count
                ));
                return Action::None;
            }
        }
        let folder = folders::resolve(&self.folder);
        if let Err(error) = std::fs::create_dir_all(&folder) {
            self.notice = Some(tf!("No se puede usar esa carpeta: {error}", error = error));
            self.focus = Field::Folder;
            return Action::None;
        }
        let title = match clean_title(&self.title) {
            t if t.is_empty() => "video".to_string(),
            t => t,
        };
        // Las fotos, y su música si se pidió, van juntas en una carpeta propia.
        let folder = if self.wants_photos() {
            folder.join(truncate_bytes(&title, 100))
        } else {
            folder
        };
        let duration = if self.clip {
            self.clip_range().ok().map(|(start, end)| end - start)
        } else {
            self.info.duration_secs
        };
        let target = self.container_value();
        Action::Submit(
            Request {
                url: self.info.url.clone(),
                output: self.output_template(&title),
                title,
                folder,
                summary: self.summary(),
                args: self.args(),
                convert: self.convert(),
                duration,
                container: container::converted_by_app(target).then_some(target),
                list_total: self.list_total(),
                photos: if self.wants_photos() {
                    self.info.photos.clone()
                } else {
                    Vec::new()
                },
                media: !self.only_photos(),
                best: self.story_quality == 0,
                cookies: self.info.cookies,
            },
            now,
        )
    }

    /// Cuántos videos de la lista se van a bajar, si se sabe de antemano.
    fn list_total(&self) -> Option<u32> {
        let count = self.info.playlist? as u32;
        let chosen = if self.uses_picker() && self.playlist_order != 1 {
            // Con "y los que siguen" se baja hasta el final: el total de la lista.
            let spec = self.list.spec();
            if spec.is_empty() || spec.ends_with(':') {
                count.max(self.list.count() as u32)
            } else {
                self.list.count() as u32
            }
        } else if self.playlist_order != 1 && !self.playlist_items.trim().is_empty() {
            return None;
        } else {
            count
        };
        let limit = self.max_downloads.trim().parse::<u32>().ok();
        Some(limit.map_or(chosen, |l| l.min(chosen)))
    }

    /// Nombre del archivo para `-o`. El título va escapado (`%` → `%%`).
    /// En una lista, cada video usa su propio título dentro de la carpeta.
    fn output_template(&self, title: &str) -> String {
        // Linux y macOS no aceptan nombres de más de 255 bytes: se deja lugar
        // para lo que se agrega (ID, autor, recorte, ".f137.webm.part").
        let title =
            truncate_bytes(title, if self.is_playlist() { 100 } else { 150 }).replace('%', "%%");
        let name = if self.is_playlist() {
            "%(title).150B".to_string()
        } else {
            title.clone()
        };
        let stem = match self.file_name {
            1 => format!("{name} [%(id)s]"),
            2 => format!("%(uploader).60B - {name}"),
            3 => format!("%(upload_date>%Y-%m-%d)s {name}"),
            4 => format!("%(playlist_index)03d - {name}"),
            _ => name,
        };
        // Un recorte lleva el tramo en el nombre, para no confundirse con el video completo.
        let clip = if self.clip {
            tr(" (recorte %(section_start)d-%(section_end)ds)")
        } else {
            ""
        };
        if self.is_playlist() {
            format!("{title}/{stem}.%(ext)s")
        } else {
            format!("{stem}{clip}.%(ext)s")
        }
    }

    /// La conversión elegida, lista para la cola.
    fn convert(&self) -> Option<Convert> {
        let (codec, gpu) = self.conversion()?;
        let engine = if gpu {
            let encoder = self.hw.encoder_for(codec)?;
            // Primero lee la GPU; si falla, la cola reintenta con el procesador.
            Engine::Gpu {
                provider: encoder.provider,
                decode: encoder.decode,
                device: encoder.device,
            }
        } else {
            Engine::Cpu {
                speed: self.convert_speed,
            }
        };
        Some(Convert {
            engine,
            codec,
            quality: self.gpu_quality,
            // Siempre fotogramas constantes: los del original o los elegidos.
            fps: Some(FPS[self.fps].0),
            // MP4 directo; el resto en MKV, y MOV o WebM se hacen después.
            ext: if self.container_value() == "mp4" {
                "mp4"
            } else {
                "mkv"
            },
        })
    }

    fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(count) = self.info.playlist {
            if self.uses_picker() && self.playlist_order != 1 && !self.list.spec().is_empty() {
                parts.push(tf!(
                    "{0} de {count} videos",
                    0 = self.list.count(),
                    count = count
                ));
            } else {
                parts.push(tf!("lista de {count}", count = count));
            }
        }
        if self.wants_photos() {
            parts.push(photos::count_text(&self.info.photos));
            if self.only_photos() {
                return parts.join(" · ");
            }
        }
        if self.audio_only() {
            parts.push(match AUDIO_FORMATS[self.audio_format].0 {
                "" => tr("audio original").to_string(),
                f => f.to_uppercase(),
            });
            return parts.join(" · ");
        }
        if self.picking() {
            if let Some(video) = self.expected_streams().0 {
                parts.push(video.resolution());
            }
            parts.push(tr("streams exactos").into());
        } else {
            parts.push(match self.quality_choice() {
                Quality::Best | Quality::Pick => self
                    .info
                    .max_p()
                    .map(|h| format!("{h}p"))
                    .unwrap_or_else(|| tr("mejor").into()),
                Quality::Single => tr("archivo único").into(),
                // Un video trae esa resolución; en una lista es un tope.
                Quality::Upto(p) if self.is_playlist() => format!("≤{p}p"),
                Quality::Upto(p) => format!("{p}p"),
            });
        }
        if let Some(convert) = self.convert() {
            let engine = if matches!(convert.engine, Engine::Gpu { .. }) {
                " GPU"
            } else {
                ""
            };
            parts.push(format!("{}{engine}", convert.codec.label()));
            if let Some(fps) = convert.fps {
                parts.push(if fps.is_empty() {
                    "CFR".into()
                } else {
                    format!("{} fps CFR", fps_text(fps))
                });
            }
        }
        if let Some(c) = Some(self.container_value()).filter(|c| !c.is_empty()) {
            parts.push(c.to_uppercase());
        }
        if self.clip {
            parts.push(tr("recorte").into());
        }
        parts.join(" · ")
    }

    /// Opciones de yt-dlp para lo elegido (como `build_download_args` de yt-dlp-tui).
    pub fn args(&self) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
        let mut push = |items: &[&str]| args.extend(items.iter().map(|s| s.to_string()));

        // Idioma de audio (0 = original, sin filtro).
        let audio_lang = self
            .audio_track
            .checked_sub(1)
            .and_then(|i| self.info.audio_tracks.get(i))
            .map(|t| format!("ba[language^={}]", t.language));

        // Formato.
        let selector = if self.audio_only() {
            let fallback = if self.audio_format == 0 { "ba" } else { "ba/b" };
            Some(match &audio_lang {
                Some(audio) => format!("{audio}/{fallback}"),
                None => fallback.to_string(),
            })
        } else if self.picking() {
            let parts: Vec<&str> = [self.video_stream.as_deref(), self.audio_stream.as_deref()]
                .into_iter()
                .flatten()
                .collect();
            Some(parts.join("+"))
        } else {
            match self.quality_choice() {
                Quality::Single => Some("b".to_string()),
                // El tope va en `-S res:N` (más abajo): `res` es el lado corto,
                // así que sirve igual para videos verticales y horizontales.
                Quality::Best | Quality::Upto(_) | Quality::Pick => audio_lang
                    .as_ref()
                    .map(|audio| format!("bv*+{audio}/bv*+ba/b")),
            }
        };
        if let Some(selector) = selector {
            push(&["-f", &selector]);
        }

        if self.audio_only() {
            let format = AUDIO_FORMATS[self.audio_format].0;
            if !format.is_empty() {
                push(&["-x", "--audio-format", format]);
                if self.supports_bitrate() {
                    push(&["--audio-quality", BITRATES[self.bitrate].0]);
                }
                if self.keep_video {
                    push(&["--keep-video"]);
                }
            }
        } else {
            match self.container_value() {
                "" => {}
                // vget los convierte al final; yt-dlp une en MKV, que acepta todo.
                c if container::converted_by_app(c) => push(&["--merge-output-format", "mkv"]),
                c => push(&["--merge-output-format", c, "--remux-video", c]),
            }
            // Orden de yt-dlp: primero el códec preferido, luego la resolución.
            let codec = CODECS.get(self.codec).map_or("", |(v, _)| *v);
            let mut sort: Vec<String> = Vec::new();
            if !self.picking() && !codec.is_empty() {
                sort.push(codec.to_string());
            }
            if let Quality::Upto(p) = self.quality_choice() {
                sort.push(format!("res:{p}"));
            }
            if !sort.is_empty() {
                push(&["-S", &sort.join(",")]);
            }
        }

        // Video suelto o lista.
        if self.is_playlist() {
            push(&["--yes-playlist"]);
            let items = self.playlist_spec();
            if self.playlist_order == 1 {
                push(&["--playlist-items", "::-1"]);
            } else if !items.is_empty() {
                push(&["--playlist-items", &items]);
            }
            if self.playlist_order == 2 {
                push(&["--playlist-random"]);
            }
            if let Some(d) = date(&self.date_after) {
                push(&["--dateafter", &d]);
            }
            if let Some(d) = date(&self.date_before) {
                push(&["--datebefore", &d]);
            }
            if !self.min_size.trim().is_empty() {
                push(&["--min-filesize", &format!("{}M", self.min_size.trim())]);
            }
            if !self.max_size.trim().is_empty() {
                push(&["--max-filesize", &format!("{}M", self.max_size.trim())]);
            }
            let mut filters = Vec::new();
            if self.skip_live {
                filters.push("!is_live & live_status!=is_upcoming".to_string());
            }
            if let Some(seconds) =
                Some(MIN_DURATIONS[self.min_duration].0).filter(|s| !s.is_empty())
            {
                filters.push(format!("duration>=?{seconds}"));
            }
            if !filters.is_empty() {
                push(&["--match-filters", &filters.join(" & ")]);
            }
            if !self.max_downloads.trim().is_empty() {
                push(&["--max-downloads", self.max_downloads.trim()]);
            }
            if let Some(seconds) = Some(SLEEPS[self.sleep].0).filter(|s| !s.is_empty()) {
                push(&["--sleep-interval", seconds]);
            }
            // El título de cada video sin emojis ni espacios dobles.
            push(&["--replace-in-metadata", "title", EMOJI_REGEX, ""]);
            push(&["--replace-in-metadata", "title", r"\s{2,}", " "]);
            push(&["--replace-in-metadata", "title", r"^\s+|\s+$", ""]);
        } else {
            push(&["--no-playlist"]);
        }

        // Recorte.
        if self.clip {
            if let Ok((start, end)) = self.clip_range() {
                push(&[
                    "--download-sections",
                    &format!("*{}-{}", timestamp(start), timestamp(end)),
                ]);
                if self.clip_precise {
                    push(&["--force-keyframes-at-cuts"]);
                }
            }
        }
        if self.info.is_live && self.live_from_start {
            push(&["--live-from-start"]);
        }

        // Subtítulos.
        if !self.audio_only() {
            if self.write_subs {
                push(&["--write-subs"]);
            }
            if self.write_auto_subs {
                push(&["--write-auto-subs"]);
            }
            if (self.write_subs || self.write_auto_subs) && !self.subtitles.is_empty() {
                push(&["--sub-langs", &self.subtitles.join(",")]);
            }
            if self.write_subs || self.write_auto_subs {
                if let Some(format) = Some(SUB_FORMATS[self.sub_format].0).filter(|f| !f.is_empty())
                {
                    push(&["--convert-subs", format]);
                }
                if self.embed_subs {
                    push(&["--embed-subs"]);
                }
            }
        }

        // Metadatos, capítulos y SponsorBlock.
        if self.embed_metadata {
            push(&["--embed-metadata"]);
        }
        if self.embed_thumbnail {
            push(&["--embed-thumbnail"]);
        }
        if self.embed_chapters {
            push(&["--embed-chapters"]);
        }
        if self.split_chapters {
            push(&["--split-chapters"]);
        }
        if !self.remove_chapters.trim().is_empty() {
            push(&[
                "--remove-chapters",
                &format!("(?i){}", regex_escape(self.remove_chapters.trim())),
            ]);
        }
        if self.sponsor > 0 && !self.sponsor_categories.is_empty() {
            let categories = self.sponsor_categories.join(",");
            let flag = if self.sponsor == 1 {
                "--sponsorblock-mark"
            } else {
                "--sponsorblock-remove"
            };
            push(&[flag, &categories]);
        }

        // Archivos junto al video y nombres.
        if self.write_thumbnail {
            push(&[
                "--write-thumbnail",
                "--convert-thumbnails",
                THUMB_FORMATS[self.thumb_format].0,
            ]);
        }
        if self.write_description {
            push(&["--write-description"]);
        }
        if self.write_info_json || self.write_comments {
            push(&["--write-info-json"]);
        }
        if self.write_comments {
            push(&["--write-comments"]);
        }
        if self.write_link {
            push(&["--write-link"]);
        }
        if self.restrict_names {
            push(&["--restrict-filenames"]);
        }
        if self.windows_names {
            push(&["--windows-filenames"]);
        }
        if let Some(length) = Some(TRIMS[self.trim].0).filter(|v| !v.is_empty()) {
            push(&["--trim-filenames", length]);
        }
        push(&[if self.overwrite {
            "--force-overwrites"
        } else {
            "--no-overwrites"
        }]);

        // Transferencia.
        if let Some(count) = Some(CONNECTIONS[self.connections].0).filter(|v| !v.is_empty()) {
            push(&["--concurrent-fragments", count]);
        }
        if !self.referer.trim().is_empty() {
            push(&["--add-headers", &format!("Referer:{}", self.referer.trim())]);
        }
        if !self.user_agent.trim().is_empty() {
            push(&[
                "--add-headers",
                &format!("User-Agent:{}", self.user_agent.trim()),
            ]);
        }
        args
    }
}

/// Corta el texto a `max` bytes sin partir un carácter.
fn truncate_bytes(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].trim_end()
}

/// Tab en "Guardar en": completa con las carpetas que empiezan igual.
pub fn complete_folder(value: &str) -> Option<String> {
    let sep = std::path::MAIN_SEPARATOR;
    let (dir, prefix) = match value.rfind(['/', '\\']) {
        Some(i) => (&value[..=i], &value[i + 1..]),
        None => ("", value),
    };
    let base = folders::resolve(if dir.is_empty() { "~" } else { dir });
    // Windows no distingue mayúsculas en los nombres.
    let starts = |name: &str| {
        if cfg!(windows) {
            name.to_lowercase().starts_with(&prefix.to_lowercase())
        } else {
            name.starts_with(prefix)
        }
    };
    let mut names: Vec<String> = std::fs::read_dir(base)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| starts(n) && (prefix.starts_with('.') || !n.starts_with('.')))
        .collect();
    names.sort();
    let Some(first) = names.first() else {
        // "Imá" en un Windows en español: la carpeta real es Pictures.
        return folders::complete_known(prefix)
            .filter(|_| dir.is_empty())
            .map(|path| format!("{}{sep}", home_short(&path)));
    };
    // Lo que tienen en común todas las que coinciden.
    let common: String = first
        .chars()
        .enumerate()
        .take_while(|(i, c)| names.iter().all(|n| n.chars().nth(*i) == Some(*c)))
        .map(|(_, c)| c)
        .collect();
    let end = if names.len() == 1 {
        sep.to_string()
    } else {
        String::new()
    };
    Some(format!("{dir}{common}{end}"))
}

/// Ayuda que se muestra al editar un texto.
fn text_help(field: Field) -> &'static str {
    match field {
        Field::Title => tr("Es el nombre del archivo. Al guardar se quitan los emojis y los caracteres / \\ : * ? \" < > |."),
        Field::Folder => tr("Basta el nombre (Videos, Imágenes, Música) o la ruta completa. Tab completa. Si no existe, se crea al descargar."),
        Field::ClipStart | Field::ClipEnd => tr("En segundos (90), MM:SS (1:30) o HH:MM:SS (1:02:30)."),
        Field::RemoveChapters => tr("Se quitan los capítulos cuyo título contenga este texto."),
        Field::PlaylistItems => tr("Números (3), rangos (1:10) o saltos (1:20:2), separados por comas."),
        Field::DateAfter | Field::DateBefore => tr("Con el formato AAAA-MM-DD, por ejemplo 2025-03-01."),
        Field::MinSize | Field::MaxSize => tr("En megabytes, por ejemplo 500."),
        Field::MaxDownloads => tr("Cuántos videos bajar como máximo."),
        Field::Referer => tr("La página donde está incrustado el video, si el sitio lo pide."),
        Field::UserAgent => tr("Déjalo vacío para usar el de yt-dlp."),
        _ => "",
    }
}

/// "1:10", "1,3,8", "1:20:2", "-5:": la sintaxis de `--playlist-items`.
fn items_ok(value: &str) -> bool {
    let value: String = value.split_whitespace().collect();
    !value.is_empty()
        && value.len() <= 200
        && value.split(',').all(|part| {
            let pieces: Vec<&str> = part.split([':', '-']).collect();
            !part.is_empty()
                && pieces.len() <= 3
                && pieces.iter().enumerate().all(|(i, p)| {
                    p.is_empty()
                        || p.trim_start_matches('+')
                            .parse::<i64>()
                            .is_ok_and(|n| i < 2 || n != 0)
                        || *p == "inf"
                })
        })
}

/// "2025-03-01" → "20250301", para `--dateafter`.
fn date(value: &str) -> Option<String> {
    let value = value.trim();
    let digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
    let ok = digits.len() == 8
        && value.chars().all(|c| c.is_ascii_digit() || c == '-')
        && (1..=12).contains(&digits[4..6].parse::<u32>().ok()?)
        && (1..=31).contains(&digits[6..8].parse::<u32>().ok()?);
    ok.then_some(digits)
}

/// 62.5 → "00:01:02.500", para `--download-sections`.
fn timestamp(seconds: f64) -> String {
    let ms = (seconds * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms % 3_600_000 / 60_000,
        ms % 60_000 / 1000,
        ms % 1000
    )
}

/// Escapa el texto para usarlo literal en una expresión regular.
fn regex_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if "\\.+*?()|[]{}^$#&-~ ".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `~/Descargas` → ruta completa.
pub fn expand_home(value: &str) -> PathBuf {
    let value = value.trim();
    match (value.strip_prefix('~'), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(value),
    }
}

/// Ejemplo para una carpeta vacía, como se escribe en cada sistema.
pub const FOLDER_EXAMPLE: &str = if cfg!(windows) {
    "Descargas"
} else {
    "~/Descargas"
};

/// Ruta completa → `~/Descargas`. En Windows se deja completa
/// (`C:\Users\…\Downloads`), que es como se usan ahí.
pub fn home_short(path: &Path) -> String {
    if cfg!(windows) {
        return path.display().to_string();
    }
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{AudioTrack, Resolution, Subtitle};

    fn format(id: &str, ext: &str, h: Option<u64>, v: &str, a: &str, kbps: f64) -> Format {
        Format {
            id: id.into(),
            ext: ext.into(),
            height: h,
            vcodec: Some(v.into()),
            acodec: Some(a.into()),
            bitrate: Some(kbps),
            ..Default::default()
        }
    }

    fn info() -> Info {
        Info {
            url: "https://youtu.be/x".into(),
            title: "🔥 Mi video".into(),
            site: Some("youtube.com".into()),
            duration_secs: Some(263.0),
            has_video: true,
            has_chapters: true,
            resolutions: vec![Resolution {
                p: 1080,
                width: Some(1920),
                height: Some(1080),
                fps: Some(30),
                ..Resolution::default()
            }],
            audio_tracks: vec![
                AudioTrack {
                    language: "en".into(),
                    original: true,
                },
                AudioTrack {
                    language: "es".into(),
                    original: false,
                },
            ],
            subtitles: vec![Subtitle {
                key: "es".into(),
                automatic: false,
            }],
            formats: vec![
                format("616", "mp4", Some(1080), "vp09.00.40.08", "none", 4758.0),
                format("137", "mp4", Some(1080), "avc1.640028", "none", 4300.0),
                format("18", "mp4", Some(360), "avc1.42001E", "mp4a.40.2", 600.0),
                format("251", "webm", None, "none", "opus", 135.0),
            ],
            ..Info::default()
        }
    }

    fn key(form: &mut Form, code: KeyCode) -> Action {
        form.on_key(KeyEvent::from(code))
    }

    fn form() -> Form {
        Form::new(info(), hw::Info::default(), true)
    }

    fn gpu_form() -> Form {
        let mut gpu = hw::Info {
            status: hw::Status::Ready,
            ..Default::default()
        };
        for codec in Codec::ALL {
            gpu.encoders.push(hw::Encoder {
                provider: Provider::Nvenc,
                codec,
                decode: Some("cuda"),
                device: None,
            });
        }
        Form::new(
            info(),
            {
                gpu.cpu = Codec::ALL.to_vec();
                gpu
            },
            true,
        )
    }

    #[test]
    fn default_video_uses_yt_dlp_default_format() {
        let form = form();
        let args = form.args().join(" ");
        assert!(!args.contains("-f "), "{args}");
        assert!(
            args.contains("--no-playlist")
                && args.contains("--embed-metadata")
                && args.contains("--no-overwrites")
        );
        assert_eq!(form.title, "Mi video");
        let (text, converts) = form.result();
        assert_eq!(
            text,
            "VP9 1080p + Opus → MKV · sin convertir, tal como se descarga"
        );
        assert!(!converts);
    }

    #[test]
    fn result_explains_conversions() {
        let mut form = form();
        form.choose(Field::Container, 3); // MOV
        let (text, converts) = form.result();
        assert_eq!(
            text,
            "VP9 1080p + Opus → MOV · se convierte: video a H.264, audio a AAC"
        );
        assert!(converts);
        assert!(form.args().join(" ").contains("--merge-output-format mkv"));

        form.choose(Field::Codec, 1); // Preferir H.264
        let (text, _) = form.result();
        assert_eq!(text, "H.264 1080p + Opus → MOV · se convierte: audio a AAC");

        form.choose(Field::Quality, form.quality_index(Quality::Single));
        let (text, converts) = form.result();
        assert_eq!(
            text,
            "H.264 360p + AAC → MOV · solo cambia el contenedor, sin perder calidad"
        );
        assert!(!converts);
    }

    #[test]
    fn capped_quality_and_audio_track() {
        let mut form = form();
        form.choose(Field::Quality, form.quality_index(Quality::Upto(1080)));
        form.audio_track = 2; // Español
        let args = form.args().join(" ");
        assert!(args.contains("-f bv*+ba[language^=es]/bv*+ba/b"), "{args}");
        assert!(args.contains("-S res:1080"), "{args}");
        form.choose(Field::Codec, 1); // Preferir H.264: primero el códec.
        assert!(form.args().join(" ").contains("-S vcodec:avc,res:1080"));
    }

    /// Un reel vertical: la "p" es el lado corto y la lista trae lo que hay.
    #[test]
    fn vertical_video_lists_its_real_resolutions() {
        let json = r#"{"title":"Reel","duration":35,"width":1440,"height":2560,"formats":[
            {"format_id":"a","ext":"m4a","vcodec":"none","acodec":"mp4a.40.5","tbr":66.7},
            {"format_id":"v720","ext":"mp4","vcodec":"av01","acodec":"none","width":720,"height":1280,"tbr":1784.5},
            {"format_id":"v1080","ext":"mp4","vcodec":"av01","acodec":"none","width":1080,"height":1920,"tbr":2462.1},
            {"format_id":"v1440","ext":"mp4","vcodec":"av01","acodec":"none","width":1440,"height":2560,"tbr":2468.0}]}"#;
        let info = crate::media::parse("https://www.facebook.com/reel/1", json).unwrap();
        assert_eq!(info.max_p(), Some(1440));
        assert!(info.vertical());
        let defaults = crate::settings::Settings {
            quality: "2160".into(),
            ..Default::default()
        };
        let mut form = Form::with_defaults(info, hw::Info::default(), true, &defaults);
        let labels: Vec<String> = form
            .options(Field::Quality)
            .0
            .into_iter()
            .map(|o| o.label)
            .collect();
        println!("{labels:#?}");
        assert_eq!(labels[0], "Mejor disponible (1440p vertical)");
        assert_eq!(labels[1], "1440p · 1440×2560 vertical · 2K · ≈ 11.1 MB");
        assert!(labels[2].starts_with("1080p · 1080×1920 vertical · Full HD"));
        assert!(labels[3].starts_with("720p · 720×1280 vertical · HD"));
        // "Hasta 4K" en Ajustes: el reel de 1440×2560 entra (antes bajaba 1080×1920).
        assert_eq!(form.quality_choice(), Quality::Upto(1440));
        assert!(form.args().join(" ").contains("-S res:1440"));
        assert!(form.result().0.contains("1440p"), "{}", form.result().0);
        form.choose(Field::Quality, form.quality_index(Quality::Upto(1080)));
        assert!(form.result().0.contains("1080p"));
        assert!(form.args().join(" ").contains("-S res:1080"));

        // Tamaño bajo el enlace: lo que se baja, y un rango si se convierte.
        form.choose(Field::Quality, form.quality_index(Quality::Upto(1440)));
        assert_eq!(form.size_line().as_deref(), Some("Tamaño aprox.: 11.1 MB"));
        form.hw.cpu = Codec::ALL.to_vec();
        form.hw.status = hw::Status::Ready;
        form.choose(Field::Codec, CODECS.len()); // Convertir a H.264
        form.gpu_quality = 32;
        let line = form.size_line().unwrap();
        println!("{line}");
        assert!(
            line.starts_with("Tamaño aprox.: 11.1 MB · al convertir ≈ "),
            "{line}"
        );
        assert!(line.ends_with(" MB"), "{line}");
        // Con recorte, proporcional.
        form.clip = true;
        form.clip_start = "0".into();
        form.clip_end = "17.5".into();
        let clipped = form.size_line().unwrap();
        assert!(
            clipped.starts_with("Tamaño aprox.: 5.5 MB"),
            "{clipped} {:?}",
            form.clip_range()
        );
        assert!(editable_audio("mp4a.40.2") && !editable_audio("mp4a.40.5"));
        assert!(!editable_audio("opus") && editable_audio("mp3"));
    }

    #[test]
    fn exact_streams_are_joined() {
        let mut form = form();
        form.choose(Field::Quality, form.quality_index(Quality::Pick));
        assert_eq!(form.args()[..2], ["-f".to_string(), "616+251".to_string()]);
        assert!(form.focusable().contains(&Field::VideoStream));
        // Se puede convertir el stream elegido; "preferir" no aplica.
        assert!(form.focusable().contains(&Field::Codec));
        form.hw.cpu = Codec::ALL.to_vec();
        form.hw.status = hw::Status::Ready;
        let (options, _) = form.options(Field::Codec);
        assert!(options[1].disabled && !options[CODECS.len()].disabled);
        form.choose(Field::AudioStream, 0);
        assert_eq!(form.args()[1], "616");
        form.choose(Field::Codec, CODECS.len()); // H.264
        assert_eq!(form.convert().unwrap().codec, Codec::H264);
        assert!(!form.args().contains(&"-S".to_string()));
        form.choose(Field::VideoStream, 0); // solo audio
        assert!(form.convert().is_none());
        assert!(!form.focusable().contains(&Field::Codec));
    }

    #[test]
    fn codec_list_has_each_conversion_once() {
        let mut form = form();
        form.focus = Field::Codec;
        for _ in 0..3 {
            key(&mut form, KeyCode::Right);
        }
        assert_eq!(form.codec, 3);
        key(&mut form, KeyCode::Right);
        assert_eq!(
            form.codec, 0,
            "conversions are skipped while FFmpeg is checked"
        );

        let mut form = gpu_form();
        let (options, _) = form.options(Field::Codec);
        assert_eq!(
            options.len(),
            CODECS.len() + 3,
            "H.264, H.265 and AV1 only once"
        );
        form.choose(Field::Container, 5); // WebM
        let (options, _) = form.options(Field::Codec);
        assert!(options[4].disabled && options[4].label.contains("WEBM no lo acepta"));
        assert!(!options[6].disabled, "AV1 fits in WebM");
        form.choose(Field::Codec, 6);
        let (containers, _) = form.options(Field::Container);
        assert!(containers[4].disabled, "AVI can't hold AV1");
        assert!(!containers[5].disabled);
    }

    #[test]
    fn gpu_conversion_then_container() {
        let mut form = gpu_form();
        form.choose(Field::Codec, CODECS.len() + 2); // AV1
        assert!(form.focusable().contains(&Field::ConvertEngine));
        form.choose(Field::ConvertEngine, 1); // GPU
        form.choose(Field::Container, 5); // WebM
        let Action::Submit(request, false) = form.submit(false) else {
            panic!("should submit")
        };
        let convert = request.convert.unwrap();
        assert_eq!(convert.codec, Codec::Av1);
        assert_eq!(convert.fps, Some(""), "always constant frame rate");
        assert_eq!(
            convert.engine,
            Engine::Gpu {
                provider: Provider::Nvenc,
                decode: Some("cuda"),
                device: None,
            }
        );
        assert_eq!(convert.ext, "mkv");
        assert_eq!(request.container, Some("webm"));
    }

    /// Al elegir convertir viene la GPU si puede con ese códec: convierte y mide
    /// el tamaño mucho más rápido que el procesador.
    #[test]
    fn conversion_starts_on_the_gpu() {
        let mut form = gpu_form();
        form.choose(Field::Codec, CODECS.len()); // H.264, sin tocar "Convertir con"
        assert!(matches!(form.convert().unwrap().engine, Engine::Gpu { .. }));
        assert_eq!(form.options(Field::ConvertEngine).1, 1);
        // Mientras se revisa la GPU no se mide con el procesador.
        form.hw.status = hw::Status::Checking;
        assert!(form.sample_job().is_none());
    }

    #[test]
    fn gpu_choice_needs_a_ready_gpu() {
        let mut form = form();
        form.hw.cpu = Codec::ALL.to_vec();
        form.hw.status = hw::Status::Unavailable("Sin GPU".into());
        form.choose(Field::Codec, CODECS.len() + 1); // H.265
        form.choose(Field::ConvertEngine, 1);
        let (options, index) = form.options(Field::ConvertEngine);
        assert!(options[1].disabled && options[1].label.contains("Sin GPU"));
        assert_eq!(index, 0);
        let convert = form.convert().unwrap();
        assert_eq!(convert.engine, Engine::Cpu { speed: 1 });
        assert_eq!(form.summary(), "1080p · H.265 · CFR");
    }

    #[test]
    fn frame_rate_only_when_converting() {
        let mut form = gpu_form();
        assert!(!form.focusable().contains(&Field::Fps));
        form.choose(Field::Codec, CODECS.len()); // H.264
        assert!(form.focusable().contains(&Field::Fps));
        assert_eq!(form.convert().unwrap().fps, Some(""), "los del original");
        form.choose(Field::Fps, 4); // 29.97
        assert_eq!(form.convert().unwrap().fps, Some("30000/1001"));
        assert!(form.summary().contains("29.97 fps CFR"));
        form.choose(Field::Fps, 9);
        assert!(form.result().0.ends_with("a 119.88 fps constantes"));
        assert_eq!(fps_text("24000/1001"), "23.976");
        assert_eq!(fps_text("60000/1001"), "59.94");
        assert_eq!(fps_text("120"), "120");
    }

    fn playlist_form(count: u64) -> Form {
        let mut info = info();
        info.url = "https://www.youtube.com/playlist?list=PL1".into();
        info.title = "Worlds".into();
        info.playlist = Some(count);
        info.entries = (1..=5)
            .map(|i| crate::playlist::Entry {
                index: i,
                title: format!("Canción {i}"),
                duration: Some(200.0),
                available: i != 4,
                ..Default::default()
            })
            .collect();
        info.playlist_partial = count > 5;
        Form::new(info, hw::Info::default(), true)
    }

    fn items_arg(form: &Form) -> Option<String> {
        let args = form.args();
        args.iter()
            .position(|a| a == "--playlist-items")
            .map(|i| args[i + 1].clone())
    }

    #[test]
    fn playlist_picker_marks_videos() {
        let mut form = playlist_form(5);
        assert!(form.focusable().contains(&Field::PlaylistItems));
        assert_eq!(
            items_arg(&form).as_deref(),
            Some("1:3,5"),
            "skips the private one"
        );
        form.focus = Field::PlaylistItems;
        key(&mut form, KeyCode::Char(' '));
        assert!(form.picker.is_some());
        key(&mut form, KeyCode::Char('n'));
        key(&mut form, KeyCode::Down);
        key(&mut form, KeyCode::Char(' '));
        key(&mut form, KeyCode::Enter);
        assert!(form.picker.is_none());
        assert_eq!(items_arg(&form).as_deref(), Some("2"));
        assert_eq!(form.summary(), "1 de 5 videos · 1080p");

        form.focus = Field::PlaylistItems;
        key(&mut form, KeyCode::Char(' '));
        key(&mut form, KeyCode::Char('n'));
        key(&mut form, KeyCode::Enter);
        assert!(matches!(form.submit(false), Action::None));
        assert_eq!(
            form.notice.as_deref(),
            Some("Marca al menos un video de la lista.")
        );
    }

    #[test]
    fn playlists_can_be_converted() {
        let mut form = playlist_form(5);
        form.hw.cpu = Codec::ALL.to_vec();
        form.hw.status = hw::Status::Ready;
        let (options, _) = form.options(Field::Codec);
        assert!(
            !options[CODECS.len()].disabled,
            "H.264 se puede en una lista"
        );
        form.choose(Field::Container, 1); // MP4
        form.choose(Field::Codec, CODECS.len());
        assert!(form.focusable().contains(&Field::Fps));
        let convert = form.convert().unwrap();
        assert_eq!((convert.codec, convert.ext), (Codec::H264, "mp4"));
        assert_eq!(
            form.result(),
            (
                "cada video se convierte a H.264 con el procesador, con fotogramas constantes"
                    .to_string(),
                true
            )
        );
    }

    /// Los nombres de las filas entran en su columna (19) en todos los idiomas.
    #[test]
    fn row_names_fit_in_every_language() {
        use crate::i18n::{Lang, TEST_LANG};
        for lang in Lang::ALL {
            TEST_LANG.set(Some(lang));
            for mut form in [gpu_form(), playlist_form(5)] {
                form.hw.cpu = Codec::ALL.to_vec();
                form.hw.status = hw::Status::Ready;
                form.codec = CODECS.len();
                form.advanced = true;
                form.write_subs = true;
                form.write_thumbnail = true;
                form.sponsor = 1;
                for row in form.rows() {
                    let width = row.label.chars().count() + if row.indent { 2 } else { 0 };
                    assert!(width <= 19, "{lang:?}: {}", row.label);
                }
            }
        }
        TEST_LANG.set(None);
    }

    #[test]
    fn partial_playlist_keeps_downloading_the_rest() {
        let form = playlist_form(350);
        assert_eq!(items_arg(&form).as_deref(), Some("1:3,5,6:"));
    }

    #[test]
    fn keeping_the_codec_does_not_convert() {
        let form = gpu_form();
        assert!(form.convert().is_none());
        assert!(!form.focusable().contains(&Field::ConvertEngine));
    }

    #[test]
    fn clip_adds_sections_and_name() {
        let mut form = form();
        form.toggle(Field::Clip);
        form.clip_start = "1:00".into();
        form.clip_end = "1:30.5".into();
        let args = form.args().join(" ");
        assert!(
            args.contains(
                "--download-sections *00:01:00.000-00:01:30.500 --force-keyframes-at-cuts"
            ),
            "{args}"
        );
        assert!(form.output_template("A 50%").starts_with("A 50%% (recorte"));
        let long = "ñ".repeat(200);
        let cut = form.output_template(&long);
        assert!(
            cut.starts_with(&"ñ".repeat(75)) && !cut.starts_with(&"ñ".repeat(76)),
            "cut to 150 bytes"
        );
        form.clip_end = "9:00".into();
        assert!(form.problem().is_some(), "end past the video length");
    }

    #[test]
    fn playlists() {
        let mut info = info();
        info.playlist = Some(24);
        info.formats.clear();
        let mut form = Form::new(info, hw::Info::default(), true);
        assert!(form.clip_disabled_reason().is_some());
        let pick = form.quality_index(Quality::Pick);
        assert!(form.options(Field::Quality).0[pick].disabled);
        // En una lista, los topes de siempre (por el lado corto).
        assert!(form.options(Field::Quality).0[2].label.contains("2160p"));
        assert!(matches!(form.submit(false), Action::None), "asks first");
        assert!(form.notice.as_deref().unwrap().contains("24 videos"));
        let Action::Submit(request, _) = form.submit(false) else {
            panic!("second time submits")
        };
        assert_eq!(
            request.output,
            "Mi video/%(playlist_index)03d - %(title).150B.%(ext)s"
        );
        let args = request.args.join(" ");
        assert!(
            args.contains("--yes-playlist") && args.contains("--replace-in-metadata title"),
            "{args}"
        );

        form.playlist_items = "1:10,15".into();
        form.date_after = "2025-01-31".into();
        form.min_duration = 2;
        let args = form.args().join(" ");
        assert!(
            args.contains("--playlist-items 1:10,15 --dateafter 20250131"),
            "{args}"
        );
        assert!(args.contains("--match-filters duration>=?180"));
        assert!(items_ok("1:20:2,-5:") && !items_ok("abc"));
    }

    #[test]
    fn audio_mode_and_advanced_options() {
        let mut form = form();
        form.choose(Field::Mode, 1);
        form.choose(Field::AudioFormat, 1); // MP3
        form.choose(Field::Bitrate, 1);
        form.toggle(Field::KeepVideo);
        form.choose(Field::SponsorBlock, 2);
        form.write_thumbnail = true;
        let args = form.args().join(" ");
        assert!(
            args.contains("-f ba/b -x --audio-format mp3 --audio-quality 320K --keep-video"),
            "{args}"
        );
        assert!(args.contains("--sponsorblock-remove sponsor"));
        assert!(args.contains("--write-thumbnail --convert-thumbnails jpg"));
        assert!(!form.focusable().contains(&Field::Quality));
        assert_eq!(
            form.result().0,
            "Opus 135 kbps → MP3 320 kbps · se convierte el audio"
        );
    }

    #[test]
    fn enter_submits_and_buttons_work() {
        let mut form = form();
        assert!(matches!(
            key(&mut form, KeyCode::Enter),
            Action::Submit(_, false)
        ));
        form.focus = Field::DownloadNow;
        assert!(matches!(
            key(&mut form, KeyCode::Enter),
            Action::Submit(_, true)
        ));
        form.focus = Field::Advanced;
        key(&mut form, KeyCode::Enter);
        assert!(form.focusable().contains(&Field::Connections));
    }

    #[test]
    fn folder_completion_and_cursor_editing() {
        let dir = std::env::temp_dir().join("vget-completar");
        let _ = std::fs::create_dir_all(dir.join("Musica"));
        let base = dir.display().to_string();
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            complete_folder(&format!("{base}{sep}Mu")),
            Some(format!("{base}{sep}Musica{sep}"))
        );

        let mut form = form();
        form.focus = Field::Title;
        key(&mut form, KeyCode::Char(' '));
        key(&mut form, KeyCode::Home);
        for c in "Nuevo ".chars() {
            key(&mut form, KeyCode::Char(c));
        }
        key(&mut form, KeyCode::Enter);
        assert_eq!(form.title, "Nuevo Mi video");
    }

    #[test]
    fn mouse_click_focuses_then_activates() {
        let mut form = form();
        form.click(Field::Container);
        assert_eq!(form.focus, Field::Container);
        assert!(form.chooser.is_none());
        form.click(Field::Container);
        assert!(form.chooser.is_some());
        form.click_option(2);
        assert_eq!(form.container_value(), "mkv");
    }
}
