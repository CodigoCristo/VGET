//! Lo que yt-dlp cuenta de un video: datos para mostrar y para elegir.
//! Se arma con la salida de `yt-dlp --dump-single-json`.

use crate::i18n::{tf, tr};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// El enlace tal como lo pegó el usuario.
    pub url: String,
    pub title: String,
    pub uploader: Option<String>,
    /// Por ejemplo `youtube.com`.
    pub site: Option<String>,
    /// Por ejemplo `7:30` o `1:02:05`.
    pub duration: Option<String>,
    pub duration_secs: Option<f64>,
    /// Avisos de yt-dlp al analizar (sin el "WARNING:").
    pub warnings: Vec<String>,
    pub is_live: bool,
    pub has_chapters: bool,
    /// Es una lista de reproducción o un canal, con cuántos videos.
    pub playlist: Option<u64>,
    /// Se pidió analizar la lista entera (enlace de un video dentro de una lista).
    pub whole_list: bool,
    /// Los videos de la lista que se leyeron (hasta `playlist::LIMIT`).
    pub entries: Vec<crate::playlist::Entry>,
    /// La lista tiene más videos de los que se leyeron.
    pub playlist_partial: bool,
    /// Falso solo si todos los formatos son de audio.
    pub has_video: bool,
    /// Resoluciones con video, de mayor a menor.
    pub resolutions: Vec<Resolution>,
    /// Idiomas de audio; la pista original va primero.
    pub audio_tracks: Vec<AudioTrack>,
    /// Subtítulos escritos por personas y transcripciones automáticas originales.
    pub subtitles: Vec<Subtitle>,
    /// Todos los formatos que ofrece el sitio: video primero, de mayor a menor.
    pub formats: Vec<Format>,
    /// Una publicación de fotos de TikTok; los formatos son su música.
    pub photos: Vec<crate::photos::Photo>,
    /// Solo se pudo ver con la sesión del navegador (Automático la buscó).
    pub cookies: bool,
}

impl Info {
    /// La mejor resolución, en "p" (el lado corto: 1440×2560 es 1440p).
    pub fn max_p(&self) -> Option<u64> {
        self.resolutions.first().map(|r| r.p)
    }

    /// El video se ve parado (reels, shorts, historias).
    pub fn vertical(&self) -> bool {
        self.resolutions.first().is_some_and(Resolution::vertical)
    }

    /// El enlace apunta a un video que además está en una lista.
    pub fn video_in_list(&self) -> bool {
        video_in_list(&self.url)
    }

    /// Streams con video: mayor resolución y bitrate primero.
    pub fn video_streams(&self) -> Vec<&Format> {
        self.formats.iter().filter(|f| f.has_video()).collect()
    }

    /// Streams de solo audio: mayor bitrate primero.
    pub fn audio_streams(&self) -> Vec<&Format> {
        let mut audio: Vec<&Format> = self
            .formats
            .iter()
            .filter(|f| !f.has_video() && f.has_audio())
            .collect();
        audio.sort_by(|a, b| {
            b.bitrate
                .unwrap_or(0.0)
                .total_cmp(&a.bitrate.unwrap_or(0.0))
        });
        audio
    }
}

/// Un formato tal como lo ofrece el sitio.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Format {
    pub id: String,
    pub ext: String,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub fps: Option<u64>,
    pub hdr: bool,
    /// Sin códec: `None`. Con `none` el formato no trae esa parte.
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    /// kbps
    pub bitrate: Option<f64>,
    /// Bytes, exacto o aproximado.
    pub size: Option<u64>,
    pub language: Option<String>,
    pub note: Option<String>,
    /// Dirección directa y cabeceras que pide el sitio (para medir muestras).
    pub url: Option<String>,
    pub headers: Vec<(String, String)>,
}

impl Format {
    pub fn has_video(&self) -> bool {
        self.vcodec.as_deref() != Some("none")
    }

    pub fn has_audio(&self) -> bool {
        self.acodec.as_deref() != Some("none")
    }

    /// "1080p60", o "" si es solo audio.
    /// La resolución en "p": el lado corto, como se nombra siempre (un video
    /// vertical de 1080×1920 es 1080p, no 1920p).
    pub fn p(&self) -> Option<u64> {
        if !self.has_video() {
            return None;
        }
        match (self.width, self.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => Some(w.min(h)),
            (_, h) => h,
        }
    }

    pub fn resolution(&self) -> String {
        match self.p() {
            Some(h) => {
                let fps = self
                    .fps
                    .filter(|f| *f > 30)
                    .map(|f| f.to_string())
                    .unwrap_or_default();
                let hdr = if self.hdr { " HDR" } else { "" };
                format!("{h}p{fps}{hdr}")
            }
            _ => String::new(),
        }
    }

    /// Códec principal sin detalles: "avc1", "vp9", "opus".
    pub fn codec(&self) -> String {
        let codec = if self.has_video() {
            &self.vcodec
        } else {
            &self.acodec
        };
        codec
            .as_deref()
            .unwrap_or("")
            .split('.')
            .next()
            .unwrap_or("")
            .to_string()
    }

    /// "1080p60, MP4, avc1, 4758 kbps, 4.4 MB, HDR, Español (ID 616)".
    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if let Some(p) = self.p() {
            let fps = self
                .fps
                .filter(|f| *f > 30)
                .map(|f| f.to_string())
                .unwrap_or_default();
            match (self.width, self.height) {
                (Some(w), Some(h)) => parts.push(format!("{p}p{fps} {w}×{h}")),
                _ => parts.push(format!("{p}p{fps}")),
            }
        }
        parts.push(self.ext.to_uppercase());
        let codec = self.codec();
        if !codec.is_empty() {
            parts.push(codec);
        }
        if let Some(kbps) = self.bitrate {
            parts.push(format!("{kbps:.0} kbps"));
        }
        if let Some(bytes) = self.size {
            parts.push(size_label(bytes));
        }
        if self.hdr {
            parts.push("HDR".into());
        }
        if let Some(language) = &self.language {
            parts.push(language_name(language));
        }
        format!("{} (ID {})", parts.join(", "), self.id)
    }
}

/// Una resolución que ofrece el video, con lo mejor que trae en ella.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolution {
    /// El lado corto: 1440×2560 es 1440p.
    pub p: u64,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub fps: Option<u64>,
    pub hdr: bool,
    /// Del mejor video en esta resolución, para estimar cuánto pesa.
    pub kbps: Option<f64>,
    pub bytes: Option<u64>,
}

impl Resolution {
    pub fn vertical(&self) -> bool {
        matches!((self.width, self.height), (Some(w), Some(h)) if h > w)
    }

    pub fn square(&self) -> bool {
        matches!((self.width, self.height), (Some(w), Some(h)) if h == w)
    }

    /// 8K, 4K, 2K, Full HD, HD.
    pub fn tag(&self) -> Option<&'static str> {
        Some(match self.p {
            p if p >= 4320 => "8K",
            p if p >= 2160 => "4K",
            p if p >= 1440 => "2K",
            p if p >= 1080 => "Full HD",
            p if p >= 720 => "HD",
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioTrack {
    pub language: String,
    pub original: bool,
}

impl AudioTrack {
    pub fn label(&self) -> String {
        let name = language_name(&self.language);
        if self.original {
            format!("{name} (original)")
        } else {
            name
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Subtitle {
    /// Clave para `--sub-langs`, por ejemplo `es` o `en-orig`.
    pub key: String,
    pub automatic: bool,
}

impl Subtitle {
    pub fn label(&self) -> String {
        let name = language_name(&self.key);
        match (self.automatic, self.key.ends_with("-orig")) {
            (false, _) => name,
            (true, true) => tf!("{name} · automáticos, original", name = name),
            (true, false) => tf!("{name} · traducción automática", name = name),
        }
    }
}

/// "watch?v=…&list=…": un video que también está en una lista.
pub fn video_in_list(url: &str) -> bool {
    let has = |key: &str| url.contains(&format!("?{key}=")) || url.contains(&format!("&{key}="));
    has("list") && (has("v") || url.contains("youtu.be/"))
}

pub fn parse(url: &str, json: &str) -> Result<Info, String> {
    let value: Value = serde_json::from_str(json)
        .map_err(|_| tr("yt-dlp respondió algo que no se entiende").to_string())?;
    let title = text(&value, "title").ok_or(tr("El video no tiene título"))?;
    let formats: Vec<&Value> = value
        .get("formats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| text(f, "ext").as_deref() != Some("mhtml"))
        .collect();

    // Las resoluciones salen de `all`, más abajo.
    let mut resolutions: Vec<Resolution> = Vec::new();

    // Idiomas de audio; YouTube marca la pista original en la nota del formato.
    let mut audio_tracks: Vec<AudioTrack> = Vec::new();
    for format in formats.iter().filter(|f| has_codec(f, "acodec")) {
        let Some(language) = text(format, "language") else {
            continue;
        };
        let original = text(format, "format_note").is_some_and(|n| n.contains("original"))
            || format
                .get("language_preference")
                .and_then(Value::as_i64)
                .is_some_and(|p| p >= 10);
        match audio_tracks.iter_mut().find(|t| t.language == language) {
            Some(track) => track.original |= original,
            None => audio_tracks.push(AudioTrack { language, original }),
        }
    }
    audio_tracks.sort_by_key(|t| !t.original);

    let mut subtitles: Vec<Subtitle> = keys(&value, "subtitles")
        .filter(|key| key != "live_chat")
        .map(|key| Subtitle {
            key,
            automatic: false,
        })
        .collect();
    // Automáticos: la transcripción original y sus traducciones automáticas.
    subtitles.extend(
        keys(&value, "automatic_captions")
            .filter(|key| key != "live_chat")
            .map(|key| Subtitle {
                key,
                automatic: true,
            }),
    );

    let mut all: Vec<Format> = formats
        .iter()
        .map(|f| Format {
            id: text(f, "format_id").unwrap_or_default(),
            ext: text(f, "ext").unwrap_or_else(|| "?".into()),
            width: f.get("width").and_then(Value::as_u64),
            height: f.get("height").and_then(Value::as_u64),
            fps: f
                .get("fps")
                .and_then(Value::as_f64)
                .map(|v| v.round() as u64),
            hdr: text(f, "dynamic_range").is_some_and(|r| r != "SDR"),
            vcodec: text(f, "vcodec"),
            acodec: text(f, "acodec"),
            bitrate: f.get("tbr").and_then(Value::as_f64),
            size: f
                .get("filesize")
                .and_then(Value::as_u64)
                .or_else(|| f.get("filesize_approx").and_then(Value::as_u64)),
            language: text(f, "language"),
            note: text(f, "format_note"),
            url: text(f, "url").filter(|u| u.starts_with("https://") || u.starts_with("http://")),
            headers: f
                .get("http_headers")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                // Sin saltos de línea: van juntas en `-headers`.
                .filter(|(k, v)| !(k.contains(['\r', '\n']) || v.contains(['\r', '\n'])))
                .collect(),
        })
        .collect();
    // Video primero (mayor resolución y bitrate), luego audio (mayor bitrate).
    all.sort_by(|a, b| {
        b.has_video()
            .cmp(&a.has_video())
            .then(b.p().cmp(&a.p()))
            .then(
                b.bitrate
                    .unwrap_or(0.0)
                    .total_cmp(&a.bitrate.unwrap_or(0.0)),
            )
    });

    // Una resolución por "p" (lado corto): sus medidas, los mejores fps, si hay
    // HDR y el video más pesado (para estimar el tamaño).
    for format in all.iter().filter(|f| f.has_video() && f.vcodec.is_some()) {
        // (También los sin ID: no se pueden pedir, pero dicen qué resoluciones hay.)
        let Some(p) = format.p() else { continue };
        match resolutions.iter_mut().find(|r| r.p == p) {
            Some(r) => {
                r.fps = r.fps.max(format.fps);
                r.hdr |= format.hdr;
                if format.bitrate.unwrap_or(0.0) > r.kbps.unwrap_or(0.0) {
                    r.kbps = format.bitrate;
                    r.bytes = format.size.or(r.bytes);
                }
                if r.width.is_none() {
                    (r.width, r.height) = (format.width, format.height);
                }
            }
            None => resolutions.push(Resolution {
                p,
                width: format.width,
                height: format.height,
                fps: format.fps,
                hdr: format.hdr,
                kbps: format.bitrate,
                bytes: format.size,
            }),
        }
    }
    if resolutions.is_empty() {
        let width = value.get("width").and_then(Value::as_u64);
        if let Some(height) = value.get("height").and_then(Value::as_u64) {
            resolutions.push(Resolution {
                p: width.map_or(height, |w| w.min(height)),
                width,
                height: Some(height),
                ..Resolution::default()
            });
        }
    }
    resolutions.sort_by(|a, b| b.p.cmp(&a.p));

    // Sin ID no se pueden pedir a yt-dlp.
    all.retain(|f| !f.id.is_empty());

    // Por nombre del idioma; los automáticos al final.
    subtitles.sort_by_key(|s| (s.automatic, !s.key.ends_with("-orig"), s.label()));

    Ok(Info {
        url: url.to_string(),
        title,
        uploader: text(&value, "uploader").or_else(|| text(&value, "channel")),
        site: text(&value, "webpage_url_domain").or_else(|| text(&value, "extractor_key")),
        duration_secs: value
            .get("duration")
            .and_then(Value::as_f64)
            .filter(|s| *s > 0.0),
        warnings: Vec::new(),
        duration: value
            .get("duration")
            .and_then(Value::as_f64)
            .filter(|s| *s > 0.0)
            .map(format_duration),
        playlist: value
            .get("entries")
            .and_then(Value::as_array)
            .map(|entries| {
                value
                    .get("playlist_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(entries.len() as u64)
            }),
        whole_list: false,
        photos: Vec::new(),
        entries: crate::playlist::entries(&value),
        playlist_partial: value.get("entries").and_then(Value::as_array).is_some_and(
            |e| match value.get("playlist_count").and_then(Value::as_u64) {
                Some(count) => (e.len() as u64) < count,
                None => e.len() >= crate::playlist::LIMIT,
            },
        ),
        is_live: value
            .get("is_live")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        // Sin datos del códec (enlaces directos), se asume que hay video.
        has_video: formats.is_empty()
            || formats
                .iter()
                .any(|f| text(f, "vcodec").as_deref() != Some("none")),
        has_chapters: value
            .get("chapters")
            .and_then(Value::as_array)
            .is_some_and(|c| !c.is_empty()),
        resolutions,
        audio_tracks,
        subtitles,
        formats: all,
        cookies: false,
    })
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

fn keys<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = String> + 'a {
    value
        .get(key)
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|map| map.keys().cloned())
}

fn has_codec(format: &Value, key: &str) -> bool {
    text(format, key).is_some_and(|c| c != "none")
}

/// Quita emojis y caracteres que no pueden ir en un nombre de archivo, y
/// junta los espacios que queden repetidos.
pub fn clean_title(title: &str) -> String {
    let kept: String = title
        .chars()
        .filter(|c| !is_emoji(*c))
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let joined = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    // Sin puntos ni espacios al final (Windows no los acepta).
    let clean = joined.trim_end_matches(['.', ' ']).to_string();
    // Windows reserva estos nombres (aunque lleven extensión): "CON.mp4" falla.
    let base = clean
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base[3..].chars().all(|c| c.is_ascii_digit() && c != '0'));
    if reserved {
        format!("{clean}_")
    } else {
        clean
    }
}

/// Letras como máximo en el nombre que propone vget (se puede editar).
const TITLE_CHARS: usize = 80;

/// El título limpio y corto para el nombre del archivo. Facebook usa como
/// título toda la descripción, con "23K views · 867 reactions" delante: eso
/// se quita, y lo que pase de `TITLE_CHARS` se corta en un espacio.
pub fn short_title(title: &str) -> String {
    let clean = clean_title(title);
    // Solo si es una lista de contadores ("… views · …"): "1984 views of
    // Orwell" se queda igual.
    let mut rest = clean.as_str();
    if skip_counter(rest).is_some_and(|next| next.trim_start().starts_with('·')) {
        while let Some(next) = skip_counter(rest) {
            rest = next;
        }
    }
    let rest = rest.trim_start_matches(['·', '|', '-', ' ']);
    let title = if rest.is_empty() {
        clean.as_str()
    } else {
        rest
    };
    if title.chars().count() <= TITLE_CHARS {
        return title.to_string();
    }
    let cut: String = title.chars().take(TITLE_CHARS).collect();
    // En el último espacio, si no queda demasiado corto.
    let cut = match cut.rfind(' ') {
        Some(space) if cut[..space].chars().count() >= TITLE_CHARS / 2 => &cut[..space],
        _ => cut.as_str(),
    };
    cut.trim_end_matches(['.', ',', ';', '·', '|', '-', ' '])
        .to_string()
}

/// "23K views · " o "1,2 mil reacciones " al inicio: devuelve lo que sigue.
fn skip_counter(text: &str) -> Option<&str> {
    let text = text.trim_start_matches(['·', '|', ' ']);
    let number = text
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | 'K' | 'M' | 'B' | 'k')))
        .unwrap_or(text.len());
    if number == 0 || !text.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut rest = text[number..].trim_start();
    if let Some(after) = rest.strip_prefix("mil ") {
        rest = after;
    }
    let word_end = rest.find(' ').unwrap_or(rest.len());
    let word = rest[..word_end].to_lowercase();
    const WORDS: [&str; 12] = [
        "views",
        "view",
        "reactions",
        "reaction",
        "comments",
        "shares",
        "plays",
        "likes",
        "visualizaciones",
        "reproducciones",
        "reacciones",
        "comentarios",
    ];
    WORDS.contains(&word.as_str()).then(|| &rest[word_end..])
}

pub fn is_emoji(c: char) -> bool {
    matches!(c as u32,
        0x1F000..=0x1FAFF   // emojis, banderas, símbolos y pictogramas
        | 0x2600..=0x27BF   // símbolos varios y dingbats
        | 0x2300..=0x23FF   // ⌚ ⏰ y similares
        | 0x2B00..=0x2BFF   // ⭐ ⬆ y flechas decoradas
        | 0xFE00..=0xFE0F   // variantes de presentación
        | 0x200D            // unión de emojis
        | 0x20E3            // tecla 1️⃣
        | 0xE0020..=0xE007F // etiquetas de banderas
        | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0x00A9 | 0x00AE | 0x2122
    )
}

/// 4400000 → "4.4 MB"
pub fn size_label(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        format!("{:.2} GB", mb / 1000.0)
    } else {
        format!("{mb:.1} MB")
    }
}

/// "1:02.5" o "90" → segundos. Acepta segundos, MM:SS y HH:MM:SS (con decimales al final).
pub fn parse_timecode(value: &str) -> Option<f64> {
    let input = value.trim();
    let parts: Vec<&str> = input.split(':').collect();
    if input.is_empty() || parts.len() > 3 {
        return None;
    }
    let last = parts.len() - 1;
    let mut values = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let (whole, fraction) = part.split_once('.').unwrap_or((part, ""));
        let ok = !whole.is_empty()
            && whole.chars().all(|c| c.is_ascii_digit())
            && ((fraction.is_empty() && !part.ends_with('.'))
                || (i == last
                    && (1..=3).contains(&fraction.len())
                    && fraction.chars().all(|c| c.is_ascii_digit())));
        if !ok {
            return None;
        }
        values.push(part.parse::<f64>().ok()?);
    }
    let seconds = values[last];
    let minutes = if parts.len() > 1 {
        values[last - 1]
    } else {
        0.0
    };
    let hours = if parts.len() > 2 { values[0] } else { 0.0 };
    if (parts.len() > 1 && seconds >= 60.0) || (parts.len() > 2 && minutes >= 60.0) {
        return None;
    }
    Some(hours * 3600.0 + minutes * 60.0 + seconds)
}

/// 62.5 → "1:02.5", 3725 → "1:02:05"
pub fn format_timecode(seconds: f64) -> String {
    let ms = (seconds.max(0.0) * 1000.0).round() as u64;
    let (h, m, s, rest) = (
        ms / 3_600_000,
        ms % 3_600_000 / 60_000,
        ms % 60_000 / 1000,
        ms % 1000,
    );
    let fraction = if rest > 0 {
        format!(".{rest:03}").trim_end_matches('0').to_string()
    } else {
        String::new()
    };
    if h > 0 {
        format!("{h}:{m:02}:{s:02}{fraction}")
    } else {
        format!("{m}:{s:02}{fraction}")
    }
}

/// 450 → "7:30", 3725 → "1:02:05"
pub fn format_duration(seconds: f64) -> String {
    let total = seconds.round() as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "es" → "Español", "en-US" → "Inglés (en-US)". Si no se conoce, el código.
pub fn language_name(code: &str) -> String {
    let clean = code.trim_end_matches("-orig");
    let base = clean
        .split(['-', '_'])
        .next()
        .unwrap_or(clean)
        .to_ascii_lowercase();
    let name = match base.as_str() {
        "es" => tr("Español"),
        "en" => tr("Inglés"),
        "pt" => tr("Portugués"),
        "fr" => tr("Francés"),
        "de" => tr("Alemán"),
        "it" => tr("Italiano"),
        "ja" => tr("Japonés"),
        "ko" => tr("Coreano"),
        "zh" => tr("Chino"),
        "ru" => tr("Ruso"),
        "ar" => tr("Árabe"),
        "hi" => tr("Hindi"),
        "tr" => tr("Turco"),
        "pl" => tr("Polaco"),
        "nl" => tr("Neerlandés"),
        "sv" => tr("Sueco"),
        "uk" => tr("Ucraniano"),
        "id" => tr("Indonesio"),
        "vi" => tr("Vietnamita"),
        "th" => tr("Tailandés"),
        "he" | "iw" => tr("Hebreo"),
        "el" => tr("Griego"),
        "cs" => tr("Checo"),
        "ro" => tr("Rumano"),
        "hu" => tr("Húngaro"),
        "ca" => tr("Catalán"),
        "eu" => tr("Euskera"),
        "gl" => tr("Gallego"),
        "qu" => tr("Quechua"),
        _ => return clean.to_string(),
    };
    if clean.len() > base.len() {
        format!("{name} ({clean})")
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_everything_needed_to_choose() {
        let json = r#"{"title":"Enjoy The Silence","uploader":"Depeche Mode",
            "webpage_url_domain":"youtube.com","duration":450,
            "chapters":[{"title":"a"}],
            "formats":[
              {"ext":"m4a","vcodec":"none","acodec":"mp4a","language":"en","format_note":"English original (default), medium"},
              {"format_id":"140-1","ext":"m4a","vcodec":"none","acodec":"mp4a.40.2","tbr":129.5,"language":"es","format_note":"Spanish, medium"},
              {"ext":"mp4","vcodec":"avc1","acodec":"none","height":720,"fps":30},
              {"format_id":"303","ext":"webm","vcodec":"vp9","acodec":"none","height":1080,"fps":60,"dynamic_range":"HDR10"},
              {"ext":"mp4","vcodec":"avc1","acodec":"none","height":1080,"fps":30}],
            "subtitles":{"es":[{"ext":"vtt"}],"live_chat":[]},
            "automatic_captions":{"en-orig":[{"ext":"vtt"}],"fr":[{"ext":"vtt"}]}}"#;
        let info = parse("u", json).unwrap();
        assert_eq!(info.duration.as_deref(), Some("7:30"));
        assert_eq!(
            (
                info.resolutions[0].p,
                info.resolutions[0].fps,
                info.resolutions[0].hdr
            ),
            (1080, Some(60), true)
        );
        assert_eq!(info.resolutions[1].p, 720);
        assert_eq!(info.audio_tracks[0].label(), "Inglés (original)");
        assert_eq!(info.audio_tracks.len(), 2);
        assert_eq!(
            info.subtitles
                .iter()
                .map(|s| s.key.as_str())
                .collect::<Vec<_>>(),
            ["es", "en-orig", "fr"]
        );
        assert!(info.has_chapters);
        assert_eq!(format_duration(3725.0), "1:02:05");
        assert_eq!(info.formats[0].label(), "1080p60, WEBM, vp9, HDR (ID 303)");
        assert_eq!(
            info.audio_streams()[0].label(),
            "M4A, mp4a, 130 kbps, Español (ID 140-1)"
        );
    }

    #[test]
    fn reads_playlists() {
        let json = r#"{"title":"Mix","uploader":"Canal","entries":[{"title":"a"},{"title":"b"}],"playlist_count":24}"#;
        let info = parse("https://youtube.com/playlist?list=PL1", json).unwrap();
        assert_eq!(info.playlist, Some(24));
        assert!(!info.video_in_list());
        assert!(video_in_list(
            "https://www.youtube.com/watch?v=abc&list=PL1"
        ));
        assert!(video_in_list("https://youtu.be/abc?list=PL1"));
        assert!(!video_in_list("https://youtu.be/abc?si=x"));
    }

    #[test]
    fn reads_timecodes() {
        assert_eq!(parse_timecode("90"), Some(90.0));
        assert_eq!(parse_timecode("1:02.5"), Some(62.5));
        assert_eq!(parse_timecode("1:00:05"), Some(3605.0));
        assert_eq!(parse_timecode("1:60"), None);
        assert_eq!(parse_timecode("abc"), None);
        assert_eq!(format_timecode(62.5), "1:02.5");
        assert_eq!(format_timecode(3725.0), "1:02:05");
    }

    #[test]
    fn removes_emojis_and_unsafe_characters() {
        assert_eq!(
            clean_title("🔥 Lofi Girl 🎧 | Beats ✨ to Relax/Study"),
            "Lofi Girl Beats to Relax Study"
        );
        assert_eq!(clean_title("Mañana: ¿qué? 😀👍🏽"), "Mañana ¿qué");
        assert_eq!(clean_title("Hola 🇵🇪 Perú..."), "Hola Perú");
        // Nombres que Windows reserva.
        assert_eq!(clean_title("CON"), "CON_");
        assert_eq!(clean_title("nul.txt"), "nul.txt_");
        assert_eq!(clean_title("com1"), "com1_");
        assert_eq!(clean_title("Con mi gente"), "Con mi gente");
        assert_eq!(clean_title("COM10"), "COM10");

        let facebook = "23K views · 867 reactions #EnVivo Región Piura, hoy me encuentro reunido con las autoridades provinciales y distritales electas, con el presidente";
        let short = short_title(facebook);
        assert!(short.starts_with("#EnVivo Región Piura"), "{short}");
        assert!(
            short.chars().count() <= 80 && !short.ends_with(' '),
            "{short}"
        );
        assert!(short.ends_with("autoridades provinciales"), "{short}");
        assert_eq!(short_title("Enjoy The Silence"), "Enjoy The Silence");
        assert_eq!(short_title("1984 views of Orwell"), "1984 views of Orwell");
        assert_eq!(short_title("2 views"), "2 views");
    }
}
