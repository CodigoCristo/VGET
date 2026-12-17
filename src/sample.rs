//! Mide cuánto pesará un video convertido antes de bajarlo: FFmpeg toma 8
//! trozos de 2 s repartidos por el original, desde internet y 4 a la vez, los
//! convierte con los ajustes elegidos y se cuenta lo que pesa cada cuadro
//! (`-f framecrc`), sin guardar nada.
//!
//! Al empezar, cada trozo trae un cuadro completo y el codificador todavía se
//! está ajustando: su primer medio segundo se descarta y los cuadros completos
//! se suman aparte, como los tendrá el video entero (uno cada ~250 cuadros).
//! Probado con un reel de 1440×2560 en NVENC a 22, 32 y 40: entre +1 y +3 %
//! del archivo real, en unos 2,4 s.

use crate::form::{Convert, Engine};
use crate::media::Format;
use std::collections::HashMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

/// Segundos de cada muestra.
const LENGTH: f64 = 2.0;
/// Cuántas muestras, repartidas parejo por el video.
const COUNT: usize = 8;
/// Cuántas a la vez (la GPU y la red aguantan; el procesador, menos).
const PARALLEL_GPU: usize = 4;
const PARALLEL_CPU: usize = 2;
/// Lo que se descarta al empezar cada muestra.
const WARMUP: f64 = 0.5;
/// Cuadros entre cuadros completos, como los ponen x264 y NVENC.
const GOP: f64 = 250.0;
/// Las muestras quedan apenas por encima del archivo real.
pub const BIAS: f64 = 0.98;
/// Margen que se muestra alrededor de lo medido.
pub const MARGIN: f64 = 0.07;

#[derive(Clone, Debug, PartialEq)]
pub enum Sample {
    Measuring,
    /// kbps del video convertido.
    Done(f64),
    Failed,
}

/// Lo medido, por combinación de video y ajustes (no se repite).
pub type Samples = Arc<Mutex<HashMap<String, Sample>>>;

/// Qué se mide: el video, cómo se convierte y qué tramo.
#[derive(Clone, Debug)]
pub struct Job {
    pub key: String,
    pub format: Format,
    pub convert: Convert,
    pub start: f64,
    pub seconds: f64,
}

pub fn get(samples: &Samples, key: &str) -> Option<Sample> {
    samples.lock().ok()?.get(key).cloned()
}

pub fn busy(samples: &Samples) -> bool {
    samples
        .lock()
        .map(|m| m.values().any(|s| *s == Sample::Measuring))
        .unwrap_or(false)
}

/// Empieza a medir en segundo plano.
pub fn start(samples: &Samples, job: Job) {
    if let Ok(mut map) = samples.lock() {
        map.insert(job.key.clone(), Sample::Measuring);
    }
    let samples = Arc::clone(samples);
    thread::spawn(move || {
        let result = measure(&job).map_or(Sample::Failed, Sample::Done);
        if let Ok(mut map) = samples.lock() {
            map.insert(job.key, result);
        }
    });
}

fn measure(job: &Job) -> Result<f64, String> {
    let length = LENGTH.min(job.seconds);
    let starts: Vec<f64> = (0..COUNT)
        .map(|i| {
            let middle = job.start + job.seconds * (i as f64 + 0.5) / COUNT as f64;
            (middle - length / 2.0).clamp(job.start, job.start + job.seconds - length)
        })
        .collect();
    let parallel = match job.convert.engine {
        Engine::Gpu { .. } => PARALLEL_GPU,
        Engine::Cpu { .. } => PARALLEL_CPU,
    };
    // Por tandas: cada hilo convierte un trozo y devuelve el peso de cada cuadro.
    let mut samples: Vec<Vec<u64>> = Vec::new();
    for batch in starts.chunks(parallel) {
        let handles: Vec<_> = batch
            .iter()
            .map(|&at| {
                let job = job.clone();
                thread::spawn(move || piece(&job, at, length))
            })
            .collect();
        for handle in handles {
            samples.push(handle.join().map_err(|_| "hilo")??);
        }
    }
    // Cuadros por segundo de lo convertido, contados en las muestras.
    let frames: usize = samples.iter().map(Vec::len).sum();
    let fps = frames as f64 / (samples.len() as f64 * length);
    let skip = (WARMUP * fps).round() as usize;
    let body: Vec<u64> = samples
        .iter()
        .flat_map(|s| s.iter().skip(skip.min(s.len().saturating_sub(1))).copied())
        .collect();
    let keyframe =
        samples.iter().filter_map(|s| s.first()).sum::<u64>() as f64 / samples.len() as f64;
    if body.is_empty() || fps <= 0.0 {
        return Err("sin cuadros".into());
    }
    let per_frame = body.iter().sum::<u64>() as f64 / body.len() as f64;
    // Bytes por segundo: cuadros normales más un cuadro completo cada GOP.
    let per_second = per_frame * fps + keyframe * fps / GOP;
    Ok(per_second * 8.0 / 1000.0)
}

/// Convierte un trozo y devuelve lo que pesa cada cuadro. Si la GPU no puede
/// leer el video, se lee con el procesador.
fn piece(job: &Job, at: f64, length: f64) -> Result<Vec<u64>, String> {
    let decode = match job.convert.engine {
        Engine::Gpu { decode, .. } => decode,
        Engine::Cpu { .. } => None,
    };
    match run(job, at, length, decode) {
        Err(_) if decode.is_some() => run(job, at, length, None),
        result => result,
    }
}

fn run(job: &Job, at: f64, length: f64, decode: Option<&str>) -> Result<Vec<u64>, String> {
    let ffmpeg = crate::tools::executable("ffmpeg").ok_or("sin FFmpeg")?;
    let url = job.format.url.as_deref().ok_or("sin dirección")?;
    let headers: String = job
        .format
        .headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}\r\n"))
        .collect();
    let mut command = Command::new(&ffmpeg);
    command.args(["-hide_banner", "-nostdin", "-loglevel", "error"]);
    if let Engine::Gpu {
        provider, device, ..
    } = job.convert.engine
    {
        command.args(provider.input_args(device, decode));
    }
    if !headers.is_empty() {
        command.arg("-headers").arg(&headers);
    }
    command.args(["-ss", &format!("{at:.2}"), "-i", url]).args([
        "-t",
        &format!("{length:.2}"),
        "-an",
        "-sn",
        "-map",
        "0:v:0",
    ]);
    match job.convert.engine {
        Engine::Gpu { provider, .. } => {
            if let Some(filter) = provider.filter(decode) {
                command.args(["-vf", filter]);
            }
            command
                .args(["-c:v", provider.encoder(job.convert.codec)])
                .args(provider.options(job.convert.codec, job.convert.quality));
        }
        Engine::Cpu { speed } => {
            command
                .args(["-c:v", crate::hw::cpu_encoder(job.convert.codec)])
                .args(crate::hw::cpu_options(
                    job.convert.codec,
                    job.convert.quality,
                    speed,
                ));
        }
    }
    if let Some(rate) = job.convert.fps.filter(|r| !r.is_empty()) {
        command.args(["-fps_mode", "cfr", "-r", rate]);
    }
    // Una línea por cuadro: "0, dts, pts, duración, tamaño, crc".
    command
        .args(["-f", "framecrc", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::process::background(&mut command);
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let mut text = String::new();
    child
        .stdout
        .take()
        .ok_or("sin salida")?
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if !child.wait().map_err(|e| e.to_string())?.success() {
        return Err("FFmpeg no pudo".into());
    }
    let sizes = frame_sizes(&text);
    if sizes.is_empty() {
        return Err("sin cuadros".into());
    }
    Ok(sizes)
}

/// Los tamaños de la salida de `framecrc`.
fn frame_sizes(text: &str) -> Vec<u64> {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split(',').nth(4)?.trim().parse().ok())
        .collect()
}

/// Bytes estimados del video convertido y su margen, a partir de lo medido.
pub fn range(kbps: f64, seconds: f64, audio: u64) -> (u64, u64) {
    let total = crate::estimate::bytes(kbps * BIAS, seconds) as f64 + audio as f64;
    (
        (total * (1.0 - MARGIN)) as u64,
        (total * (1.0 + MARGIN)) as u64,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_measured_reel_falls_inside() {
        // Lo medido en el reel (NVENC H.264, 32) con 8 muestras: ~6420 kbps;
        // el archivo real pesó 28.8 MB.
        let (low, high) = range(6420.0, 35.17, crate::estimate::bytes(192.0, 35.17));
        assert!(low <= 28_800_000 && 28_800_000 <= high, "{low}–{high}");
        assert_eq!(crate::estimate::range_label(low, high), "27–30 MB");
    }

    #[test]
    fn reads_frame_sizes() {
        let text = "#tb 0: 1/1000\n#media_type 0: video\n0,          0,          0,       33,    29038, 0x1a2b3c4d\n0,         33,         33,       33,      812, 0x00000000\n";
        assert_eq!(frame_sizes(text), [29038, 812]);
    }
}
