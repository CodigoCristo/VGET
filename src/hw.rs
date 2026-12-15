//! Aceleración por GPU con FFmpeg, según el sistema:
//!
//! - Linux: NVIDIA NVENC, AMD AMF y VAAPI (AMD e Intel con Mesa, el camino
//!   normal para AMD en Linux).
//! - Windows: NVIDIA NVENC y AMD AMF.
//! - macOS: Apple VideoToolbox (H.264 y H.265).
//!
//! Un encoder cuenta como disponible solo si está compilado en FFmpeg **y**
//! codifica de verdad un par de cuadros de prueba (así se detecta que falta
//! la GPU o el driver). La decodificación por hardware se prueba leyendo ese
//! mismo clip con CUDA, D3D11VA, VAAPI o VideoToolbox.

use crate::i18n::tr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::process;

const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
    Av1,
}

impl Codec {
    pub const ALL: [Codec; 3] = [Codec::H264, Codec::Hevc, Codec::Av1];

    pub fn label(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::Hevc => "H.265",
            Codec::Av1 => "AV1",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Nvenc,
    Amf,
    /// AMD o Intel en Linux, por `/dev/dri/renderD*`.
    Vaapi,
    /// Apple (Apple Silicon e Intel con T2): solo H.264 y H.265.
    VideoToolbox,
}

impl Provider {
    /// Nombre del encoder en FFmpeg. VideoToolbox no codifica AV1: el nombre no
    /// existe en `ffmpeg -encoders` y la detección lo descarta.
    pub fn encoder(self, codec: Codec) -> &'static str {
        match (self, codec) {
            (Provider::Nvenc, Codec::H264) => "h264_nvenc",
            (Provider::Nvenc, Codec::Hevc) => "hevc_nvenc",
            (Provider::Nvenc, Codec::Av1) => "av1_nvenc",
            (Provider::Amf, Codec::H264) => "h264_amf",
            (Provider::Amf, Codec::Hevc) => "hevc_amf",
            (Provider::Amf, Codec::Av1) => "av1_amf",
            (Provider::Vaapi, Codec::H264) => "h264_vaapi",
            (Provider::Vaapi, Codec::Hevc) => "hevc_vaapi",
            (Provider::Vaapi, Codec::Av1) => "av1_vaapi",
            (Provider::VideoToolbox, Codec::H264) => "h264_videotoolbox",
            (Provider::VideoToolbox, Codec::Hevc) => "hevc_videotoolbox",
            (Provider::VideoToolbox, Codec::Av1) => "av1_videotoolbox",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::Nvenc => "NVIDIA NVENC",
            Provider::Amf => "AMD AMF",
            Provider::Vaapi => tr("VAAPI, AMD o Intel"),
            Provider::VideoToolbox => "Apple VideoToolbox",
        }
    }

    /// Para el nombre del archivo convertido: "video [NVENC].mkv".
    pub fn short(self) -> &'static str {
        match self {
            Provider::Nvenc => "NVENC",
            Provider::Amf => "AMF",
            Provider::Vaapi => "VAAPI",
            Provider::VideoToolbox => "VideoToolbox",
        }
    }

    /// Opciones de calidad de cada fabricante. `quality` va de 1 a 51 (menos
    /// es mejor, como el CRF) y se lleva a la escala de cada uno.
    pub fn options(self, codec: Codec, quality: u8) -> Vec<String> {
        let q = quality.to_string();
        let list: Vec<String> = match self {
            Provider::Nvenc => [
                "-preset", "p5", "-tune", "hq", "-rc", "vbr", "-cq", &q, "-b:v", "0",
            ]
            .map(String::from)
            .to_vec(),
            // QP constante: lo aceptan todas las GPU de AMD. QVBR solo existe en
            // las recientes y en las demás `Init()` falla con el error 5.
            // En AV1 el QP va de 0 a 255; HEVC y AV1 no tienen QP de cuadros B.
            Provider::Amf => {
                let qp = match codec {
                    Codec::Av1 => (u32::from(quality) * 5).min(255),
                    _ => u32::from(quality),
                }
                .to_string();
                let mut list: Vec<String> = [
                    "-usage",
                    "transcoding",
                    "-quality",
                    "quality",
                    "-rc",
                    "cqp",
                    "-qp_i",
                    &qp,
                    "-qp_p",
                    &qp,
                ]
                .map(String::from)
                .to_vec();
                if codec == Codec::H264 {
                    list.extend(["-qp_b".to_string(), qp]);
                }
                list
            }
            // Calidad constante (CQP): la que aceptan AMD e Intel con Mesa.
            // En AV1 el QP va de 0 a 255.
            Provider::Vaapi => {
                let qp = match codec {
                    Codec::Av1 => (u32::from(quality) * 5).min(255),
                    _ => u32::from(quality),
                };
                vec![
                    "-rc_mode".into(),
                    "CQP".into(),
                    "-qp".into(),
                    qp.to_string(),
                ]
            }
            // Calidad constante de 1 a 100 (más es mejor); 22 queda en 57.
            Provider::VideoToolbox => {
                let level = 100.0 - f64::from(quality) * 99.0 / 51.0;
                vec![
                    "-q:v".into(),
                    (level.round() as u32).clamp(1, 100).to_string(),
                ]
            }
        };
        list
    }

    /// Lo que va antes de `-i`: el dispositivo y, si se pidió, leer con la GPU.
    pub fn input_args(self, device: Option<&str>, decode: Option<&str>) -> Vec<String> {
        let mut args = Vec::new();
        match decode {
            Some(backend) => {
                args.extend(["-hwaccel".to_string(), backend.to_string()]);
                if let Some(device) = device {
                    args.extend(["-hwaccel_device".to_string(), device.to_string()]);
                }
                args.extend([
                    "-hwaccel_output_format".to_string(),
                    hw_frames(backend).to_string(),
                ]);
            }
            // VAAPI necesita su dispositivo para subir los cuadros a la GPU.
            None if self == Provider::Vaapi => {
                if let Some(device) = device {
                    args.extend(["-vaapi_device".to_string(), device.to_string()]);
                }
            }
            None => {}
        }
        args
    }

    /// Filtro para el video convertido: VAAPI codifica cuadros que ya están en
    /// la GPU, así que los que leyó el procesador se suben (en 8 bits, NV12).
    pub fn filter(self, decode: Option<&str>) -> Option<&'static str> {
        (self == Provider::Vaapi && decode.is_none()).then_some("format=nv12|vaapi,hwupload")
    }
}

/// Formato de los cuadros que deja cada lector por GPU.
pub fn hw_frames(backend: &str) -> &'static str {
    match backend {
        "cuda" => "cuda",
        "vaapi" => "vaapi",
        "videotoolbox" => "videotoolbox_vld",
        _ => "d3d11",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Encoder {
    pub provider: Provider,
    pub codec: Codec,
    /// Lee el video en la GPU; si no, lo lee el procesador.
    pub decode: Option<&'static str>,
    /// Dispositivo de VAAPI, por ejemplo `/dev/dri/renderD128`.
    pub device: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Checking,
    Ready,
    /// Motivo por el que no hay GPU, en una frase.
    Unavailable(String),
}

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub status: Status,
    pub encoders: Vec<Encoder>,
    /// Códecs que FFmpeg puede convertir con el procesador (libx264, libx265, libsvtav1).
    pub cpu: Vec<Codec>,
}

impl Info {
    pub fn cpu_has(&self, codec: Codec) -> bool {
        self.cpu.contains(&codec)
    }

    /// El encoder que se usará para `codec` (NVENC primero).
    pub fn encoder_for(&self, codec: Codec) -> Option<&Encoder> {
        self.encoders.iter().find(|e| e.codec == codec)
    }

    /// "NVIDIA NVENC, AMD AMF" con lo que funcione.
    pub fn vendors(&self) -> String {
        let mut names: Vec<&str> = Vec::new();
        for encoder in &self.encoders {
            if !names.contains(&encoder.provider.label()) {
                names.push(encoder.provider.label());
            }
        }
        names.join(", ")
    }
}

pub type Shared = Arc<Mutex<Info>>;

/// Empieza a revisar la GPU en segundo plano.
pub fn start(ffmpeg: Option<PathBuf>) -> Shared {
    let shared: Shared = Arc::default();
    let worker = Arc::clone(&shared);
    thread::spawn(move || {
        let info = detect(ffmpeg.as_deref());
        if let Ok(mut slot) = worker.lock() {
            *slot = info;
        }
    });
    shared
}

pub fn snapshot(shared: &Shared) -> Info {
    shared.lock().map(|i| i.clone()).unwrap_or_default()
}

fn detect(ffmpeg: Option<&Path>) -> Info {
    let Some(ffmpeg) = ffmpeg else {
        return unavailable(tr("Falta FFmpeg para revisar la GPU"));
    };
    let text = |args: &[&str]| {
        run(ffmpeg, args).map(|o| {
            String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
        })
    };
    let Some(encoders_list) = text(&["-hide_banner", "-encoders"]) else {
        return unavailable(tr("FFmpeg no respondió"));
    };
    let mut info = detect_gpu(ffmpeg, &encoders_list, text);
    info.cpu = Codec::ALL
        .into_iter()
        .filter(|codec| compiled(&encoders_list, cpu_encoder(*codec)))
        .collect();
    info
}

/// Encoder de FFmpeg para convertir con el procesador.
pub fn cpu_encoder(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "libx264",
        Codec::Hevc => "libx265",
        Codec::Av1 => "libsvtav1",
    }
}

/// Opciones del encoder del procesador: `speed` 0 rápida, 1 equilibrada, 2 lenta.
pub fn cpu_options(codec: Codec, quality: u8, speed: usize) -> Vec<String> {
    let preset = match codec {
        Codec::Av1 => ["10", "8", "5"][speed.min(2)],
        _ => ["veryfast", "medium", "slow"][speed.min(2)],
    };
    [
        "-preset",
        preset,
        "-crf",
        &quality.to_string(),
        "-pix_fmt",
        "yuv420p",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

fn detect_gpu(
    ffmpeg: &Path,
    encoders_list: &str,
    text: impl Fn(&[&str]) -> Option<String>,
) -> Info {
    let hwaccels = text(&["-hide_banner", "-hwaccels"]).unwrap_or_default();
    let has_accel = |name: &str| {
        hwaccels
            .lines()
            .any(|l| l.trim().eq_ignore_ascii_case(name))
    };
    let providers: &[Provider] = if cfg!(target_os = "macos") {
        &[Provider::VideoToolbox]
    } else if cfg!(windows) {
        &[Provider::Nvenc, Provider::Amf]
    } else {
        &[Provider::Nvenc, Provider::Amf, Provider::Vaapi]
    };

    let mut encoders = Vec::new();
    let mut compiled_any = false;
    for &provider in providers {
        let backend = match provider {
            Provider::Nvenc => has_accel("cuda").then_some("cuda"),
            Provider::Amf => (cfg!(windows) && has_accel("d3d11va")).then_some("d3d11va"),
            Provider::Vaapi => has_accel("vaapi").then_some("vaapi"),
            Provider::VideoToolbox => has_accel("videotoolbox").then_some("videotoolbox"),
        };
        if !Codec::ALL
            .iter()
            .any(|c| compiled(encoders_list, provider.encoder(*c)))
        {
            continue;
        }
        compiled_any = true;
        // VAAPI: cada GPU es un /dev/dri/renderD*; vale la primera que codifique
        // (con NVIDIA, su VAAPI solo lee video y se descarta sola).
        let devices: Vec<Option<&'static str>> = if provider == Provider::Vaapi {
            render_nodes().into_iter().map(Some).collect()
        } else {
            vec![None]
        };
        for device in devices {
            let found = probe_provider(ffmpeg, encoders_list, provider, device, backend);
            if !found.is_empty() {
                encoders.extend(found);
                break;
            }
        }
    }

    if !encoders.is_empty() {
        Info {
            status: Status::Ready,
            encoders,
            cpu: Vec::new(),
        }
    } else if compiled_any {
        unavailable(if cfg!(target_os = "macos") {
            tr("VideoToolbox no respondió (en Mac con Intel puede no tener calidad constante)")
        } else {
            tr("No se encontró una GPU que FFmpeg pueda usar; revisa el driver")
        })
    } else {
        unavailable(tr("Este FFmpeg no trae encoders de GPU"))
    }
}

/// Los encoders que funcionan de un fabricante en un dispositivo.
fn probe_provider(
    ffmpeg: &Path,
    encoders_list: &str,
    provider: Provider,
    device: Option<&'static str>,
    backend: Option<&'static str>,
) -> Vec<Encoder> {
    let mut found = Vec::new();
    let mut decode_ok = false;
    let mut tested_decode = false;
    for codec in Codec::ALL {
        if !compiled(encoders_list, provider.encoder(codec)) {
            continue;
        }
        // El primer encoder que funcione deja un clip para probar la lectura por GPU.
        let sample = (!tested_decode && backend.is_some()).then(|| {
            std::env::temp_dir().join(format!(
                "vget-gpu-{}-{}.mkv",
                std::process::id(),
                provider.short()
            ))
        });
        if !encodes(ffmpeg, provider, codec, device, sample.as_deref()) {
            if let Some(sample) = sample {
                let _ = std::fs::remove_file(sample);
            }
            continue;
        }
        if let (Some(sample), Some(backend)) = (sample.as_deref(), backend) {
            decode_ok = decodes(ffmpeg, sample, backend, device);
            tested_decode = true;
            let _ = std::fs::remove_file(sample);
        }
        found.push(Encoder {
            provider,
            codec,
            decode: None,
            device,
        });
    }
    // La lectura se prueba una vez por fabricante y vale para todos sus códecs.
    if decode_ok {
        for encoder in &mut found {
            encoder.decode = backend;
        }
    }
    found
}

/// Los dispositivos de render de Linux (`/dev/dri/renderD128`, …), en orden.
fn render_nodes() -> Vec<&'static str> {
    let mut nodes: Vec<String> = std::fs::read_dir("/dev/dri")
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("renderD"))
        })
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    nodes.sort();
    // Se detecta una vez por sesión: guardarlos como `&'static str` es barato.
    nodes
        .into_iter()
        .map(|n| &*Box::leak(n.into_boxed_str()))
        .collect()
}

fn unavailable(why: &str) -> Info {
    Info {
        status: Status::Unavailable(why.into()),
        encoders: Vec::new(),
        cpu: Vec::new(),
    }
}

/// El encoder aparece como nombre (segunda columna) en `ffmpeg -encoders`.
fn compiled(list: &str, encoder: &str) -> bool {
    list.lines().any(|line| {
        let mut fields = line.split_whitespace();
        let flags = fields.next().unwrap_or_default();
        flags.len() >= 6 && fields.next() == Some(encoder)
    })
}

/// Codifica un par de cuadros negros: falla si no hay GPU o driver. Con
/// `sample`, los deja en un MKV para probar después la lectura por GPU.
fn encodes(
    ffmpeg: &Path,
    provider: Provider,
    codec: Codec,
    device: Option<&str>,
    sample: Option<&Path>,
) -> bool {
    let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-loglevel", "error"]
        .map(String::from)
        .to_vec();
    args.extend(provider.input_args(device, None));
    args.extend(
        [
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=256x256:r=25",
            "-frames:v",
            "2",
            "-an",
        ]
        .map(String::from),
    );
    if let Some(filter) = provider.filter(None) {
        args.extend(["-vf".to_string(), filter.to_string()]);
    }
    args.extend(["-c:v".to_string(), provider.encoder(codec).to_string()]);
    args.extend(provider.options(codec, 22));
    match sample {
        Some(path) => {
            args.extend(["-f", "matroska", "-y"].map(String::from));
            args.push(path.to_string_lossy().into_owned());
        }
        None => args.extend(["-f", "null", "-"].map(String::from)),
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run(ffmpeg, &refs).is_some_and(|o| o.status.success())
}

/// Lee el clip de prueba con la GPU y baja un cuadro a la memoria normal.
fn decodes(ffmpeg: &Path, sample: &Path, backend: &str, device: Option<&str>) -> bool {
    let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-loglevel", "error", "-hwaccel"]
        .map(String::from)
        .to_vec();
    args.push(backend.into());
    if let Some(device) = device {
        args.extend(["-hwaccel_device".to_string(), device.to_string()]);
    }
    args.extend([
        "-hwaccel_output_format".to_string(),
        hw_frames(backend).to_string(),
    ]);
    args.extend(["-i".to_string(), sample.to_string_lossy().into_owned()]);
    args.extend(
        [
            "-frames:v",
            "1",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            "hwdownload,format=nv12",
            "-f",
            "null",
            "-",
        ]
        .map(String::from),
    );
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run(ffmpeg, &refs).is_some_and(|o| o.status.success())
}

/// Corre FFmpeg con límite de tiempo; `None` si no arrancó o tardó demasiado.
fn run(ffmpeg: &Path, args: &[&str]) -> Option<Output> {
    let mut command = Command::new(ffmpeg);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process::background(&mut command);
    let child = command.spawn().ok()?;
    let pid = child.id();
    let started = Instant::now();
    let (send, receive) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(child.wait_with_output());
    });
    loop {
        if let Ok(result) = receive.try_recv() {
            return result.ok();
        }
        if started.elapsed() > PROBE_TIMEOUT {
            process::kill_tree(pid);
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_encoders_by_name_not_by_substring() {
        let list = " V....D h264_nvenc NVIDIA NVENC H.264 encoder\n V....D hevc_amf AMD AMF HEVC";
        assert!(compiled(list, "h264_nvenc"));
        assert!(compiled(list, "hevc_amf"));
        assert!(!compiled(list, "av1_nvenc"));
    }

    #[test]
    fn each_vendor_has_its_quality_options() {
        let has = |list: Vec<String>, pair: [&str; 2]| list.windows(2).any(|p| p == pair);
        assert!(has(Provider::Nvenc.options(Codec::H264, 21), ["-cq", "21"]));
        assert!(has(Provider::Amf.options(Codec::Hevc, 24), ["-qp_p", "24"]));
        assert!(has(Provider::Amf.options(Codec::Av1, 22), ["-qp_i", "110"]));
        assert!(has(Provider::Amf.options(Codec::H264, 22), ["-qp_b", "22"]));
        assert!(!Provider::Amf
            .options(Codec::Hevc, 22)
            .contains(&"-qp_b".to_string()));
        assert!(has(Provider::Vaapi.options(Codec::H264, 22), ["-qp", "22"]));
        assert!(has(Provider::Vaapi.options(Codec::Av1, 22), ["-qp", "110"]));
        assert!(has(
            Provider::VideoToolbox.options(Codec::Hevc, 22),
            ["-q:v", "57"]
        ));
    }

    #[test]
    fn vaapi_uploads_frames_read_by_the_processor() {
        let dev = Some("/dev/dri/renderD128");
        assert_eq!(
            Provider::Vaapi.input_args(dev, None),
            ["-vaapi_device", "/dev/dri/renderD128"]
        );
        assert_eq!(
            Provider::Vaapi.filter(None),
            Some("format=nv12|vaapi,hwupload")
        );
        assert_eq!(
            Provider::Vaapi.input_args(dev, Some("vaapi")),
            [
                "-hwaccel",
                "vaapi",
                "-hwaccel_device",
                "/dev/dri/renderD128",
                "-hwaccel_output_format",
                "vaapi"
            ]
        );
        assert_eq!(Provider::Vaapi.filter(Some("vaapi")), None);
        assert_eq!(
            Provider::VideoToolbox.input_args(None, Some("videotoolbox")),
            [
                "-hwaccel",
                "videotoolbox",
                "-hwaccel_output_format",
                "videotoolbox_vld"
            ]
        );
        assert!(Provider::Nvenc.input_args(None, None).is_empty());
    }
}
