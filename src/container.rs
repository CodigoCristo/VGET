//! Conversión propia a MOV, WebM o AVI, como `container.rs` en yt-dlp-tui.
//!
//! Cada uno de estos formatos acepta solo algunos códecs. FFprobe lista las
//! pistas del archivo descargado y cada una se copia (rápido y sin pérdida) o
//! se recodifica si el formato no la acepta. MP4 y MKV aceptan todo, así que
//! de esos se encarga yt-dlp.

use crate::i18n::{tf, tr};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::process;

/// Formatos que convierte vget después de descargar.
pub fn converted_by_app(container: &str) -> bool {
    matches!(container, "mov" | "webm" | "avi")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
    Subtitle,
    Other,
}

/// Una pista del archivo, como la describe FFprobe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    pub index: usize,
    pub kind: Kind,
    /// Nombre de FFmpeg: h264, hevc, vp9, av1, aac, opus, mp3…
    pub codec: String,
    /// Portada incrustada (FFprobe la cuenta como video).
    pub cover: bool,
    /// Fotogramas por segundo: el nominal (`r_frame_rate`) y el promedio real.
    pub rate: Option<String>,
    pub avg_rate: Option<String>,
    /// Perfil del códec: "LC" o "HE-AAC" en AAC.
    pub profile: Option<String>,
}

impl Stream {
    /// Audio que abren los editores (DaVinci Resolve, Premiere) y WhatsApp tal
    /// cual. HE-AAC no: Resolve lo lee a la mitad de su frecuencia y suena lento.
    pub fn editable_audio(&self) -> bool {
        let he = self
            .profile
            .as_deref()
            .is_some_and(|p| p.to_ascii_uppercase().contains("HE"));
        match self.codec.as_str() {
            "aac" => !he,
            "mp3" | "alac" => true,
            c => c.starts_with("pcm_"),
        }
    }
}

/// Velocidad de fotogramas del video, según FFprobe.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameRate {
    /// Promedio, por ejemplo 29.97.
    pub fps: f64,
    /// Como lo escribe FFmpeg, por ejemplo "30000/1001" (sirve para `-r`).
    pub raw: String,
    /// El nominal y el promedio no coinciden: casi seguro es variable (VFR).
    pub variable: bool,
}

impl FrameRate {
    /// "30 fps constantes (CFR)" o "variables (VFR), unos 29.86 fps de promedio"
    pub fn describe(&self) -> String {
        let fps = if (self.fps - self.fps.round()).abs() < 0.01 {
            format!("{}", self.fps.round())
        } else {
            format!("{:.2}", self.fps)
        };
        if self.variable {
            tf!("variables (VFR), unos {fps} fps de promedio", fps = fps)
        } else {
            tf!("{fps} fps constantes (CFR)", fps = fps)
        }
    }
}

fn ratio(text: &str) -> Option<f64> {
    let (a, b) = text.split_once('/').unwrap_or((text, "1"));
    let (a, b) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
    (a > 0.0 && b > 0.0).then_some(a / b)
}

/// La velocidad de fotogramas del primer video (sin contar portadas).
pub fn frame_rate(streams: &[Stream]) -> Option<FrameRate> {
    let video = streams.iter().find(|s| s.kind == Kind::Video && !s.cover)?;
    let nominal = video.rate.as_deref().and_then(ratio);
    let (raw, fps) = match video
        .avg_rate
        .as_deref()
        .and_then(|r| ratio(r).map(|f| (r, f)))
    {
        Some((raw, fps)) => (raw.to_string(), fps),
        None => (video.rate.clone()?, nominal?),
    };
    let variable = nominal.is_some_and(|n| (n - fps).abs() / n > 0.002);
    Some(FrameRate { fps, raw, variable })
}

/// Encoder de FFmpeg, nombre para mostrar y sus opciones.
pub type Encoder = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

const H264: Encoder = (
    "libx264",
    "H.264",
    &[("preset", "fast"), ("crf", "20"), ("pix_fmt", "yuv420p")],
);
const VP9: Encoder = (
    "libvpx-vp9",
    "VP9",
    &[
        ("crf", "32"),
        ("b", "0"),
        ("row-mt", "1"),
        ("deadline", "good"),
        ("cpu-used", "4"),
    ],
);
// Xvid y MP3 es lo que esperan los reproductores antiguos dentro de AVI.
const XVID: Encoder = (
    "libxvid",
    "Xvid",
    &[("q", "3"), ("pix_fmt", "yuv420p"), ("tag", "XVID")],
);
const AAC: Encoder = ("aac", "AAC", &[("b", "192k")]);
const OPUS: Encoder = ("libopus", "Opus", &[("b", "160k")]);
const MP3: Encoder = ("libmp3lame", "MP3", &[("b", "192k")]);
const MOV_TEXT: Encoder = ("mov_text", "mov_text", &[]);
const WEBVTT: Encoder = ("webvtt", "WebVTT", &[]);
const TEXT_SUBTITLES: [&str; 6] = ["subrip", "srt", "ass", "ssa", "webvtt", "mov_text"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Handling {
    Copy,
    Encode(Encoder),
    Drop,
}

/// Qué pasa con una pista al llevarla a `container`.
pub fn handling(container: &str, kind: Kind, codec: &str, cover: bool) -> Handling {
    use Handling::{Copy, Drop, Encode};
    let text = TEXT_SUBTITLES.contains(&codec);
    match (container, kind) {
        ("mp4" | "mkv" | "", Kind::Video | Kind::Audio | Kind::Subtitle) => Copy,
        ("mov", Kind::Video) if cover => match codec {
            "mjpeg" | "png" => Copy,
            _ => Drop,
        },
        ("webm" | "avi", Kind::Video) if cover => Drop,
        ("mov", Kind::Video) => match codec {
            "h264" | "hevc" | "mpeg4" | "prores" => Copy,
            _ => Encode(H264),
        },
        ("mov", Kind::Audio) => match codec {
            "aac" | "mp3" | "alac" => Copy,
            c if c.starts_with("pcm_") => Copy,
            _ => Encode(AAC),
        },
        ("mov", Kind::Subtitle) if codec == "mov_text" => Copy,
        ("mov", Kind::Subtitle) if text => Encode(MOV_TEXT),
        ("webm", Kind::Video) => match codec {
            "vp8" | "vp9" | "av1" => Copy,
            _ => Encode(VP9),
        },
        ("webm", Kind::Audio) => match codec {
            "opus" | "vorbis" => Copy,
            _ => Encode(OPUS),
        },
        ("webm", Kind::Subtitle) if codec == "webvtt" => Copy,
        ("webm", Kind::Subtitle) if text => Encode(WEBVTT),
        ("avi", Kind::Video) if codec == "mpeg4" => Copy,
        ("avi", Kind::Video) => Encode(XVID),
        ("avi", Kind::Audio) if codec == "mp3" => Copy,
        ("avi", Kind::Audio) => Encode(MP3),
        // AVI no lleva subtítulos; los de imagen y los adjuntos no entran en ninguno.
        _ => Drop,
    }
}

/// Nombre de FFmpeg para el códec como lo informa yt-dlp ("avc1.640028" → "h264").
pub fn ffmpeg_codec(yt_dlp: &str) -> &'static str {
    let base = yt_dlp.split('.').next().unwrap_or("").to_ascii_lowercase();
    match base.as_str() {
        "avc" | "avc1" | "avc3" | "h264" => "h264",
        "hev1" | "hvc1" | "hevc" | "h265" => "hevc",
        "vp09" | "vp9" => "vp9",
        "vp8" => "vp8",
        "av01" | "av1" => "av1",
        "mp4a" | "aac" => "aac",
        "opus" => "opus",
        "vorbis" => "vorbis",
        "mp3" => "mp3",
        "flac" => "flac",
        _ => "",
    }
}

/// Nombre para mostrar de un códec de FFmpeg.
pub fn codec_name(ffmpeg: &str) -> &'static str {
    match ffmpeg {
        "h264" => "H.264",
        "hevc" => "H.265",
        "vp9" => "VP9",
        "vp8" => "VP8",
        "av1" => "AV1",
        "aac" => "AAC",
        "opus" => "Opus",
        "vorbis" => "Vorbis",
        "mp3" => "MP3",
        "flac" => "FLAC",
        _ => "",
    }
}

/// Pistas y duración del archivo, con FFprobe.
pub fn probe(ffprobe: &Path, file: &Path) -> Result<(Vec<Stream>, Option<f64>), String> {
    let mut command = Command::new(ffprobe);
    command
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    process::background(&mut command);
    let output = command
        .output()
        .map_err(|e| tf!("No se pudo abrir FFprobe: {e}", e = e))?;
    if !output.status.success() {
        return Err(tr("FFprobe no pudo leer el archivo descargado").into());
    }
    parse_probe(&output.stdout)
}

pub fn parse_probe(json: &[u8]) -> Result<(Vec<Stream>, Option<f64>), String> {
    let value: Value = serde_json::from_slice(json)
        .map_err(|_| tr("FFprobe respondió algo que no se entiende"))?;
    let streams = value
        .get("streams")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let index = s.get("index")?.as_u64()? as usize;
            let kind = match s.get("codec_type").and_then(Value::as_str) {
                Some("video") => Kind::Video,
                Some("audio") => Kind::Audio,
                Some("subtitle") => Kind::Subtitle,
                _ => Kind::Other,
            };
            let codec = s
                .get("codec_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let cover = s
                .get("disposition")
                .and_then(|d| d.get("attached_pic"))
                .and_then(Value::as_u64)
                == Some(1);
            let rate = s
                .get("r_frame_rate")
                .and_then(Value::as_str)
                .map(String::from);
            let avg_rate = s
                .get("avg_frame_rate")
                .and_then(Value::as_str)
                .map(String::from);
            let profile = s.get("profile").and_then(Value::as_str).map(String::from);
            Some(Stream {
                index,
                kind,
                codec,
                cover,
                rate,
                avg_rate,
                profile,
            })
        })
        .collect();
    let duration = value
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(Value::as_str)
        .and_then(|d| d.parse().ok());
    Ok((streams, duration))
}

/// Argumentos de FFmpeg (desde `-map` en adelante) y qué se recodifica.
pub fn conversion_args(container: &str, streams: &[Stream]) -> (Vec<String>, Vec<&'static str>) {
    let mut args = Vec::new();
    let mut reencoded = Vec::new();
    let mut output = 0;
    for stream in streams {
        // En MOV (para editores) el HE-AAC se pasa a AAC normal.
        let codec = if container == "mov" && stream.kind == Kind::Audio && !stream.editable_audio()
        {
            "he-aac"
        } else {
            stream.codec.as_str()
        };
        let encoder = match handling(container, stream.kind, codec, stream.cover) {
            Handling::Drop => continue,
            Handling::Copy => None,
            Handling::Encode(encoder) => Some(encoder),
        };
        args.extend(["-map".to_string(), format!("0:{}", stream.index)]);
        match encoder {
            None => args.extend([format!("-c:{output}"), "copy".into()]),
            Some((name, label, options)) => {
                args.extend([format!("-c:{output}"), name.to_string()]);
                for (key, value) in options {
                    args.extend([format!("-{key}:{output}"), value.to_string()]);
                }
                if !reencoded.contains(&label) {
                    reencoded.push(label);
                }
            }
        }
        output += 1;
    }
    (args, reencoded)
}

/// Archivo de salida libre junto al original: "video.mov", "video (2).mov"…
pub fn output_path(input: &Path, container: &str) -> PathBuf {
    let parent = input.parent().map(PathBuf::from).unwrap_or_default();
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".into());
    (1..)
        .map(|n| {
            let name = if n == 1 {
                format!("{stem}.{container}")
            } else {
                format!("{stem} ({n}).{container}")
            };
            parent.join(name)
        })
        .find(|p| p != input && !p.exists())
        .expect("siempre hay un nombre libre")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(index: usize, kind: Kind, codec: &str) -> Stream {
        Stream {
            index,
            kind,
            codec: codec.into(),
            cover: false,
            rate: None,
            avg_rate: None,
            profile: None,
        }
    }

    #[test]
    fn he_aac_is_not_for_editors() {
        let mut he = stream(1, Kind::Audio, "aac");
        he.profile = Some("HE-AAC".into());
        assert!(!he.editable_audio());
        let mut lc = stream(1, Kind::Audio, "aac");
        lc.profile = Some("LC".into());
        assert!(lc.editable_audio());
        assert!(!stream(1, Kind::Audio, "opus").editable_audio());
        let (args, reencoded) = conversion_args("mov", &[stream(0, Kind::Video, "h264"), he]);
        assert_eq!(
            args.join(" "),
            "-map 0:0 -c:0 copy -map 0:1 -c:1 aac -b:1 192k"
        );
        assert_eq!(reencoded, ["AAC"]);
        let (_, reencoded) = conversion_args("mov", &[lc]);
        assert!(reencoded.is_empty());
    }

    #[test]
    fn copies_what_fits_and_reencodes_the_rest() {
        let streams = [
            stream(0, Kind::Video, "vp9"),
            stream(1, Kind::Audio, "opus"),
            stream(2, Kind::Subtitle, "webvtt"),
        ];
        let (args, reencoded) = conversion_args("mov", &streams);
        let joined = args.join(" ");
        assert!(
            joined.starts_with("-map 0:0 -c:0 libx264 -preset:0 fast"),
            "{joined}"
        );
        assert!(joined.contains("-map 0:1 -c:1 aac -b:1 192k"));
        assert!(joined.contains("-map 0:2 -c:2 mov_text"));
        assert_eq!(reencoded, ["H.264", "AAC", "mov_text"]);

        let (args, reencoded) = conversion_args("webm", &streams);
        assert_eq!(
            args.join(" "),
            "-map 0:0 -c:0 copy -map 0:1 -c:1 copy -map 0:2 -c:2 copy"
        );
        assert!(reencoded.is_empty());

        let (args, _) = conversion_args("avi", &streams);
        let joined = args.join(" ");
        assert!(
            joined.contains("-c:0 libxvid")
                && joined.contains("-tag:0 XVID")
                && joined.contains("-c:1 libmp3lame")
        );
        assert!(!joined.contains("0:2"), "AVI drops subtitles");
    }

    #[test]
    fn reads_ffprobe_output() {
        let json = br#"{"streams":[{"index":0,"codec_type":"video","codec_name":"h264"},
            {"index":1,"codec_type":"video","codec_name":"mjpeg","disposition":{"attached_pic":1}}],
            "format":{"duration":"12.5"}}"#;
        let (streams, duration) = parse_probe(json).unwrap();
        assert_eq!(duration, Some(12.5));
        assert!(streams[1].cover);
        assert_eq!(handling("mov", Kind::Video, "mjpeg", true), Handling::Copy);
        assert_eq!(handling("webm", Kind::Video, "mjpeg", true), Handling::Drop);
    }

    #[test]
    fn detects_variable_frame_rate() {
        let mut video = stream(0, Kind::Video, "h264");
        video.rate = Some("30/1".into());
        video.avg_rate = Some("1792500/60023".into());
        let rate = frame_rate(&[video.clone()]).unwrap();
        assert!(rate.variable, "{rate:?}");
        assert!(
            rate.describe().starts_with("variables (VFR), unos 29.86"),
            "{}",
            rate.describe()
        );
        video.avg_rate = Some("30/1".into());
        assert_eq!(
            frame_rate(&[video]).unwrap().describe(),
            "30 fps constantes (CFR)"
        );
    }

    #[test]
    fn maps_yt_dlp_codec_names() {
        assert_eq!(ffmpeg_codec("avc1.640028"), "h264");
        assert_eq!(ffmpeg_codec("vp09.00.40.08"), "vp9");
        assert_eq!(ffmpeg_codec("mp4a.40.2"), "aac");
    }
}
