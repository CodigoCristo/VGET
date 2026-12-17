//! Cola de descargas. Cada descarga corre el yt-dlp local en un hilo propio
//! y se lee su progreso línea por línea. Corren a la vez las que diga Ajustes (2 si no se cambió).

use crate::i18n::{tf, tr};
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use serde_json::Value;

use crate::form::{Convert, Engine, Request};
use crate::{container, photos, process, tools};
use std::time::SystemTime;

/// Cuántas descargas corren al mismo tiempo.
/// Marca de las líneas que vget le pide a yt-dlp.
const MARK: &str = "__VGET__";

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Queued,
    Downloading,
    /// FFmpeg uniendo, convirtiendo o incrustando.
    Processing(String),
    Done,
    Failed(String),
    Cancelled,
}

impl State {
    pub fn active(&self) -> bool {
        matches!(self, State::Downloading | State::Processing(_))
    }

    pub fn finished(&self) -> bool {
        matches!(self, State::Done | State::Failed(_) | State::Cancelled)
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    pub id: u64,
    pub request: Request,
    pub state: State,
    /// 0 a 100 del archivo que se está bajando.
    pub percent: Option<f64>,
    /// Bytes por segundo.
    pub speed: Option<f64>,
    pub eta: Option<u64>,
    /// Archivos ya bajados (video y audio van por separado).
    pub parts_done: u32,
    pub file: Option<PathBuf>,
    /// Todos los archivos terminados (una lista deja varios).
    pub files: Vec<PathBuf>,
    /// En una lista: video actual y total.
    pub item: Option<(u32, u32)>,
    /// Lo que yt-dlp y FFmpeg fueron diciendo (las últimas líneas).
    pub log: Vec<String>,
    /// Velocidad de fotogramas del archivo final, por ejemplo "30 fps constantes (CFR)".
    pub frames: Option<String>,
    pub added: SystemTime,
    pub finished: Option<SystemTime>,
    pub started: Option<Instant>,
    /// "Descargar ahora": arranca aunque ya estén todas las de a la vez en marcha.
    pub start_now: bool,
    cancel: Arc<AtomicBool>,
    pid: Option<u32>,
}

impl Job {
    /// En una lista, cuánto va de toda la lista (0 a 100).
    pub fn list_progress(&self) -> Option<f64> {
        let (index, count) = self.item.filter(|(_, c)| *c > 1)?;
        // La conversión de cada video también va de 0 a 100 en `percent`.
        let current = self.percent.unwrap_or(0.0) / 100.0;
        Some(((f64::from(index) - 1.0 + current) / f64::from(count) * 100.0).min(100.0))
    }

    /// En una lista, cuánto falta para terminarla, según lo que va tardando.
    pub fn list_eta(&self) -> Option<u64> {
        let progress = self.list_progress()? / 100.0;
        let elapsed = self.started?.elapsed().as_secs_f64();
        (progress >= 0.02 && elapsed >= 5.0)
            .then(|| (elapsed * (1.0 - progress) / progress).round() as u64)
    }
}

#[derive(Default)]
pub struct Queue {
    pub jobs: Vec<Job>,
    next_id: u64,
}

pub type Shared = Arc<Mutex<Queue>>;

pub fn new() -> Shared {
    Arc::new(Mutex::new(Queue::default()))
}

fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Queue> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn snapshot(shared: &Shared) -> Vec<Job> {
    lock(shared).jobs.clone()
}

pub fn add(shared: &Shared, request: Request, start_now: bool) -> u64 {
    let mut queue = lock(shared);
    queue.next_id += 1;
    let id = queue.next_id;
    queue.jobs.push(Job {
        id,
        request,
        state: State::Queued,
        percent: None,
        speed: None,
        eta: None,
        parts_done: 0,
        file: None,
        files: Vec::new(),
        item: None,
        log: Vec::new(),
        frames: None,
        added: SystemTime::now(),
        finished: None,
        started: None,
        start_now,
        cancel: Arc::new(AtomicBool::new(false)),
        pid: None,
    });
    id
}

/// Arranca descargas en cola mientras haya lugar. Se llama en cada cuadro.
pub fn pump(shared: &Shared) {
    let mut queue = lock(shared);
    let running = queue.jobs.iter().filter(|j| j.state.active()).count();
    let parallel = usize::from(crate::settings::get().parallel.clamp(1, 4));
    let mut free = parallel.saturating_sub(running);
    let mut ids: Vec<u64> = Vec::new();
    for job in queue.jobs.iter().filter(|j| j.state == State::Queued) {
        if job.start_now {
            ids.push(job.id);
        } else if free > 0 {
            free -= 1;
            ids.push(job.id);
        }
    }
    for id in ids {
        if let Some(job) = queue.jobs.iter_mut().find(|j| j.id == id) {
            job.state = State::Downloading;
            job.started = Some(Instant::now());
            job.cancel.store(false, Ordering::Relaxed);
            let request = job.request.clone();
            let cancel = Arc::clone(&job.cancel);
            let shared = Arc::clone(shared);
            thread::spawn(move || run(&shared, id, &request, &cancel));
        }
    }
}

/// Cancela si está en marcha o en cola; si ya terminó, la quita de la lista.
pub fn cancel_or_remove(shared: &Shared, id: u64) {
    let mut queue = lock(shared);
    let Some(index) = queue.jobs.iter().position(|j| j.id == id) else {
        return;
    };
    let job = &mut queue.jobs[index];
    match job.state {
        State::Queued => job.state = State::Cancelled,
        State::Downloading | State::Processing(_) => {
            job.cancel.store(true, Ordering::Relaxed);
            if let Some(pid) = job.pid {
                process::kill_tree(pid);
            }
        }
        _ => {
            queue.jobs.remove(index);
        }
    }
}

pub fn retry(shared: &Shared, id: u64) {
    let mut queue = lock(shared);
    if let Some(job) = queue.jobs.iter_mut().find(|j| j.id == id) {
        if matches!(job.state, State::Failed(_) | State::Cancelled) {
            job.state = State::Queued;
            job.percent = None;
            job.speed = None;
            job.eta = None;
            job.parts_done = 0;
            job.files.clear();
            job.item = None;
            job.log.clear();
            job.frames = None;
            job.finished = None;
        }
    }
}

/// Quita de la lista las terminadas (no borra archivos).
pub fn clear_finished(shared: &Shared) {
    lock(shared).jobs.retain(|j| !j.state.finished());
}

/// Cierra todo lo que esté corriendo, al salir de vget.
pub fn shutdown(shared: &Shared) {
    let queue = lock(shared);
    for job in queue.jobs.iter().filter(|j| j.state.active()) {
        job.cancel.store(true, Ordering::Relaxed);
        if let Some(pid) = job.pid {
            process::kill_tree(pid);
        }
    }
}

fn update(shared: &Shared, id: u64, change: impl FnOnce(&mut Job)) {
    if let Some(job) = lock(shared).jobs.iter_mut().find(|j| j.id == id) {
        change(job);
    }
}

fn run(shared: &Shared, id: u64, request: &Request, cancel: &AtomicBool) {
    // Descargar, después la GPU (si se pidió) y al final el formato (MOV, WebM o AVI).
    let mut result = if request.photos.is_empty() {
        download(shared, id, request, cancel)
    } else {
        download_photos(shared, id, request, cancel)
    };
    if let (Ok(()), Some(convert_to)) = (&result, &request.convert) {
        if !cancel.load(Ordering::Relaxed) {
            result = convert(shared, id, request, convert_to, cancel);
        }
    }
    if let (Ok(()), Some(target)) = (&result, request.container) {
        if !cancel.load(Ordering::Relaxed) {
            result = convert_container(shared, id, target, cancel);
        }
    }
    // Revisa si el video final tiene fotogramas constantes o variables.
    if result.is_ok() && request.photos.is_empty() && !cancel.load(Ordering::Relaxed) {
        if let (Some(ffprobe), Some(file)) =
            (tools::executable("ffprobe"), current_file(shared, id))
        {
            if let Some(rate) = container::probe(&ffprobe, &file)
                .ok()
                .and_then(|(s, _)| container::frame_rate(&s))
            {
                let text = rate.describe();
                update(shared, id, |job| {
                    job.log.push(tf!(
                        "[vget] Fotogramas del archivo final: {text}",
                        text = text
                    ));
                    job.frames = Some(text);
                });
            }
        }
    }
    update(shared, id, |job| {
        job.finished = Some(SystemTime::now());
        job.pid = None;
        job.speed = None;
        job.eta = None;
        job.state = if cancel.load(Ordering::Relaxed) {
            State::Cancelled
        } else {
            match result {
                Ok(()) => {
                    job.percent = Some(100.0);
                    State::Done
                }
                Err(error) => State::Failed(error),
            }
        };
    });
}

/// Baja las fotos de una publicación, numeradas en su carpeta, y después su
/// música con yt-dlp si se pidió.
fn download_photos(
    shared: &Shared,
    id: u64,
    request: &Request,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let folder = photos::fresh_folder(&request.folder);
    std::fs::create_dir_all(&folder).map_err(|e| tf!("No se pudo crear la carpeta: {e}", e = e))?;
    let agent = tools::agent_through(&crate::settings::get().proxy);
    let total = request.photos.len();
    let digits = total.to_string().len().max(2);
    let mut files = Vec::new();
    let mut failed = None;
    for (n, photo) in request.photos.iter().enumerate() {
        let name = format!("{:0digits$}", n + 1);
        update(shared, id, |job| {
            job.state = State::Downloading;
            job.item = Some((n as u32 + 1, total as u32));
            job.percent = Some(0.0);
        });
        let mut progress = |done: u64, size: u64, speed: f64| {
            update(shared, id, |job| {
                job.speed = Some(speed);
                if size > 0 {
                    job.percent = Some((done as f64 / size as f64 * 100.0).min(100.0));
                }
            });
        };
        // La mejor calidad viene en partes; si algo falla, el MP4 de siempre.
        let best = photo
            .dash
            .as_ref()
            .filter(|_| request.best)
            .and_then(|dash| {
                let joined = download_dash(&agent, dash, &folder, &name, cancel, &mut progress);
                if let Err(error) = &joined {
                    update(shared, id, |job| {
                        push_log(
                            job,
                            tf!("[vget] No se pudo la mejor calidad: {error}", error = error),
                        )
                    });
                }
                joined.ok()
            });
        let saved = match best {
            Some(path) => Ok(path),
            None if photo.urls.is_empty() => Err(tr("El sitio no devolvió una imagen").into()),
            None => photos::download(&agent, photo, &folder, &name, cancel, &mut progress),
        };
        match saved {
            Ok(path) => files.push(path),
            Err(error) => {
                failed = Some(tf!(
                    "No se pudo bajar la foto {0}: {error}",
                    0 = n + 1,
                    error = error
                ));
                break;
            }
        }
    }
    if failed.is_some() || cancel.load(Ordering::Relaxed) {
        // A medias no sirve, y al reintentar se baja todo de nuevo.
        for file in &files {
            let _ = std::fs::remove_file(file);
        }
        let _ = std::fs::remove_dir(&folder);
        return failed.map_or(Ok(()), Err);
    }
    let first = files.first().cloned();
    update(shared, id, |job| {
        push_log(
            job,
            tf!("[vget] Fotos guardadas en {0}", 0 = folder.display()),
        );
        job.files = files;
        job.file = first.clone();
        job.item = None;
        job.speed = None;
    });
    if !request.media {
        return Ok(());
    }
    let music = Request {
        folder,
        ..request.clone()
    };
    let result = download(shared, id, &music, cancel);
    // "Abrir archivo" abre la primera foto.
    update(shared, id, |job| job.file = first);
    result.map_err(|e| tf!("Las fotos se guardaron, pero la música falló: {e}", e = e))
}

/// Video y sonido por separado, unidos con FFmpeg sin recodificar.
fn download_dash(
    agent: &ureq::Agent,
    dash: &photos::Dash,
    folder: &std::path::Path,
    name: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64, f64),
) -> Result<PathBuf, String> {
    let ffmpeg = tools::executable("ffmpeg").ok_or(tr("FFmpeg no está instalado"))?;
    let video = folder.join(format!(".{name}.video.part"));
    let audio = folder.join(format!(".{name}.audio.part"));
    let output = folder.join(format!("{name}.mp4"));
    let result = (|| {
        photos::download_file(agent, &dash.video, &video, cancel, progress)?;
        if let Some(url) = &dash.audio {
            photos::download_file(agent, url, &audio, cancel, progress)?;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(String::new());
        }
        let audio = dash.audio.as_ref().map(|_| audio.as_path());
        photos::merge(&ffmpeg, &video, audio, &output)
    })();
    let _ = std::fs::remove_file(&video);
    let _ = std::fs::remove_file(&audio);
    if result.is_err() {
        let _ = std::fs::remove_file(&output);
    }
    result.map(|()| output)
}

fn download(
    shared: &Shared,
    id: u64,
    request: &Request,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let yt_dlp = tools::executable("yt-dlp").ok_or(tr("yt-dlp no está instalado"))?;
    let mut command = Command::new(yt_dlp);
    // En Windows, con la salida en un pipe, Python escribe en la página de
    // códigos del sistema: "Región" no llegaría en UTF-8.
    command.env("PYTHONIOENCODING", "utf-8");
    command.args([
        "--ignore-config",
        "--newline",
        "--color",
        "never",
        // `--print` deja a yt-dlp en silencio: estas dos lo mantienen bajando y mostrando el progreso.
        "--no-simulate",
        "--no-quiet",
        "--progress",
        "--progress-delta",
        "0.3",
        "--continue",
        "--progress-template",
        &format!(
            r#"download:{MARK}{{"kind":"download","status":%(progress.status|null)j,"done":%(progress.downloaded_bytes|null)j,"total":%(progress.total_bytes|null)j,"estimate":%(progress.total_bytes_estimate|null)j,"speed":%(progress.speed|null)j,"eta":%(progress.eta|null)j,"index":%(info.playlist_autonumber|null)j,"count":%(info.n_entries|null)j}}"#
        ),
        "--progress-template",
        &format!(r#"postprocess:{MARK}{{"kind":"postprocess","name":%(progress.postprocessor|null)j,"index":%(info.playlist_autonumber|null)j,"count":%(info.n_entries|null)j}}"#),
        "--print",
        &format!(r#"after_move:{MARK}{{"kind":"file","path":%(filepath|null)j,"index":%(playlist_autonumber|null)j,"count":%(n_entries|null)j}}"#),
    ]);
    // El nombre ya viene armado y escapado desde el formulario.
    command.arg("-o").arg(&request.output);
    command.arg("-P").arg(&request.folder);
    if let Some(ffmpeg) = tools::executable("ffmpeg") {
        command.arg("--ffmpeg-location").arg(ffmpeg);
    }
    if let Some(deno) = tools::executable("deno") {
        command
            .arg("--js-runtimes")
            .arg(format!("deno:{}", deno.display()));
    }
    let settings = crate::settings::get();
    // Vive hasta que yt-dlp termina: el cookies.txt temporal se borra al soltarlo.
    let access = crate::cookies::access(&request.url, request.cookies)?;
    command
        .args(settings.network_args())
        .args(access.args())
        .args(settings.download_args())
        .args(&request.args)
        .arg("--")
        .arg(&request.url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process::background(&mut command);

    let mut child = command
        .spawn()
        .map_err(|e| tf!("No se pudo abrir yt-dlp: {e}", e = e))?;
    let pid = child.id();
    update(shared, id, |job| job.pid = Some(pid));
    if cancel.load(Ordering::Relaxed) {
        process::kill_tree(pid);
    }

    // Con recorte (o en directos) yt-dlp le pasa la descarga a FFmpeg, que solo
    // cuenta su avance en stderr ("time=00:00:12.34 … speed=1.5x"): se lee en vivo.
    let stderr = child.stderr.take().expect("stderr con pipe");
    let worker = Arc::clone(shared);
    let errors = thread::spawn(move || {
        let mut text = String::new();
        let mut reader = BufReader::new(stderr);
        let mut buf = Vec::new();
        while read_segment(&mut reader, &mut buf).unwrap_or(0) > 0 {
            let line = String::from_utf8_lossy(&buf);
            let line = line.trim();
            if let Some(progress) = FfmpegProgress::parse(line) {
                update(&worker, id, |job| progress.apply(job));
            } else if !line.is_empty() {
                text.push_str(line);
                text.push('\n');
            }
        }
        text
    });
    // Se lee todo aunque alguna línea no sea UTF-8: si vget dejara de leer,
    // la siguiente escritura de yt-dlp fallaría (en Windows, "[Errno 22]
    // Invalid argument") y la descarga se cortaría.
    let mut reader = BufReader::new(child.stdout.take().expect("stdout con pipe"));
    let mut buf = Vec::new();
    while read_segment(&mut reader, &mut buf).unwrap_or(0) > 0 {
        let line = String::from_utf8_lossy(&buf);
        if let Some(index) = line.find(MARK) {
            if let Ok(value) = serde_json::from_str::<Value>(&line[index + MARK.len()..]) {
                update(shared, id, |job| apply(job, &value));
            }
        } else if !line.trim().is_empty() {
            // Lo que yt-dlp cuenta mientras trabaja ([download] Destination…, [Merger]…).
            let line = line.trim_end().to_string();
            update(shared, id, |job| push_log(job, line));
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let errors = errors.join().unwrap_or_default();
    keep_log(shared, id, &errors);
    if status.success() {
        Ok(())
    } else {
        Err(crate::probe::explain(crate::probe::clean_error(&errors)))
    }
}

/// Recodifica el video descargado con el procesador (libx264, libx265,
/// libsvtav1) o con la GPU (NVENC o AMF), como yt-dlp-tui: el resto de pistas
/// se copia, y el original se borra solo si todo salió bien.
fn convert(
    shared: &Shared,
    id: u64,
    request: &Request,
    convert_to: &Convert,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let ffmpeg = tools::executable("ffmpeg").ok_or(tr("FFmpeg no está instalado"))?;
    let files = finished_files(shared, id);
    if files.is_empty() {
        return Err(tr("No se encontró el archivo descargado para convertirlo").into());
    }
    let who = match convert_to.engine {
        Engine::Gpu { provider, .. } => provider.label().to_string(),
        Engine::Cpu { .. } => tr("el procesador").to_string(),
    };
    // Un video suelto: como siempre. Una lista: uno por uno; si uno falla, se
    // guarda su original y se sigue con los demás.
    if files.len() == 1 {
        let output = convert_file(
            shared,
            id,
            &ffmpeg,
            &files[0],
            request.duration,
            convert_to,
            cancel,
        )
        .map_err(|e| {
            tf!(
                "La conversión con {who} falló; se guardó el original. {e}",
                who = who,
                e = e
            )
        })?;
        update(shared, id, |job| job.files = vec![output]);
        return Ok(());
    }
    let total = files.len();
    let mut done = Vec::new();
    let mut failed = 0;
    for (n, input) in files.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            done.push(input);
            continue;
        }
        update(shared, id, |job| {
            job.item = Some((n as u32 + 1, total as u32))
        });
        // La duración de cada video la mide `convert_file` con FFprobe.
        match convert_file(shared, id, &ffmpeg, &input, None, convert_to, cancel) {
            Ok(output) => done.push(output),
            Err(error) => {
                failed += 1;
                let name = input
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                update(shared, id, |job| {
                    push_log(
                        job,
                        tf!(
                            "[vget] No se pudo convertir {name}: {error}",
                            name = name,
                            error = error
                        ),
                    )
                });
                done.push(input);
            }
        }
    }
    update(shared, id, |job| {
        job.file = done.last().cloned();
        job.files = done;
    });
    if failed > 0 {
        return Err(tf!("No se pudieron convertir {failed} de {total} videos con {who}; se guardaron sus originales.", failed = failed, total = total, who = who));
    }
    Ok(())
}

/// Recodifica un archivo; devuelve el convertido (el original se borra si todo salió bien).
fn convert_file(
    shared: &Shared,
    id: u64,
    ffmpeg: &std::path::Path,
    input: &std::path::Path,
    duration: Option<f64>,
    convert_to: &Convert,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let input = input.to_path_buf();
    let parent = input.parent().map(PathBuf::from).unwrap_or_default();
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".into());
    let tag = match convert_to.engine {
        Engine::Gpu { provider, .. } => provider.short().to_string(),
        Engine::Cpu { .. } => convert_to.codec.label().to_string(),
    };
    let output = (1..=100)
        .map(|n| {
            let tag = if n == 1 {
                tag.clone()
            } else {
                format!("{tag} {n}")
            };
            parent.join(format!("{stem} [{tag}].{}", convert_to.ext))
        })
        .find(|p| !p.exists())
        .ok_or(tr("No se pudo elegir un nombre para el archivo convertido"))?;
    let temp = parent.join(format!(
        ".{stem}.{}.part.{}",
        std::process::id(),
        convert_to.ext
    ));
    let label = match convert_to.engine {
        Engine::Gpu { .. } => tf!("{0} en GPU", 0 = convert_to.codec.label()),
        Engine::Cpu { .. } => tf!("Convirtiendo a {0}", 0 = convert_to.codec.label()),
    };

    // Fotogramas constantes: los mismos del original (se leen con FFprobe) o los elegidos.
    // FFprobe dice la velocidad del original y cuánto dura (para la barra, si
    // no se sabía: en una lista no viene del formulario).
    let probed =
        tools::executable("ffprobe").and_then(|ffprobe| container::probe(&ffprobe, &input).ok());
    let duration = duration.or_else(|| probed.as_ref().and_then(|(_, d)| *d));
    let rate = match convert_to.fps {
        None => None,
        Some("") => probed
            .as_ref()
            .and_then(|(streams, _)| container::frame_rate(streams))
            .map(|r| r.raw)
            .or_else(|| Some("30".into())),
        Some(rate) => Some(rate.to_string()),
    };
    let what = convert_to.describe();
    update(shared, id, |job| {
        push_log(
            job,
            tf!("[vget] Convirtiendo el video a {what}", what = what),
        )
    });

    let command = |decode: Option<&str>| {
        let mut command = Command::new(ffmpeg);
        command.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"]);
        if let Engine::Gpu {
            provider, device, ..
        } = convert_to.engine
        {
            command.args(provider.input_args(device, decode));
        }
        command.arg("-i").arg(&input);
        if convert_to.ext == "mkv" {
            command.args(["-map", "0", "-c", "copy"]);
        } else {
            // MP4: subtítulos como texto mov_text.
            command.args([
                "-map", "0:v:0", "-map", "0:a?", "-map", "0:s?", "-c", "copy", "-c:s", "mov_text",
            ]);
        }
        match convert_to.engine {
            Engine::Gpu { provider, .. } => {
                // Solo al video que se convierte (el resto de pistas se copia).
                if let Some(filter) = provider.filter(decode) {
                    command.args(["-filter:v:0", filter]);
                }
                command
                    .args(["-c:v:0", provider.encoder(convert_to.codec)])
                    .args(provider.options(convert_to.codec, convert_to.quality));
            }
            Engine::Cpu { speed } => {
                command
                    .args(["-c:v:0", crate::hw::cpu_encoder(convert_to.codec)])
                    .args(crate::hw::cpu_options(
                        convert_to.codec,
                        convert_to.quality,
                        speed,
                    ));
            }
        }
        if let Some(rate) = &rate {
            command.args(["-fps_mode:v:0", "cfr", "-r:v:0", rate]);
        }
        // El audio se copia si los editores lo abren tal cual. HE-AAC (Facebook),
        // Opus (YouTube) y los demás pasan a AAC normal: en DaVinci Resolve el
        // HE-AAC suena lento y el Opus no siempre se importa.
        let audio = probed
            .iter()
            .flat_map(|(streams, _)| streams)
            .filter(|s| s.kind == container::Kind::Audio);
        for (n, stream) in audio.enumerate() {
            if !stream.editable_audio() {
                command
                    .arg(format!("-c:a:{n}"))
                    .arg("aac")
                    .arg(format!("-b:a:{n}"))
                    .arg("192k");
            }
        }
        if convert_to.ext == "mp4" {
            // El índice al inicio: WhatsApp y los navegadores lo reproducen sin descargarlo entero.
            command.args(["-movflags", "+faststart"]);
            // H.265 marcado como hvc1: así lo abren QuickTime, el iPhone y las apps de Apple.
            if convert_to.codec == crate::hw::Codec::Hevc {
                command.args(["-tag:v:0", "hvc1"]);
            }
        }
        command
            .args(["-map_metadata", "0", "-max_muxing_queue_size", "4096"])
            .arg(&temp);
        command
    };
    let decode = match convert_to.engine {
        Engine::Gpu { decode, .. } => decode,
        Engine::Cpu { .. } => None,
    };
    // Si la GPU no puede leer este video, se intenta de nuevo leyéndolo con el procesador.
    let mut result = run_ffmpeg(shared, id, command(decode), &label, duration, cancel);
    if result.is_err() && decode.is_some() && !cancel.load(Ordering::Relaxed) {
        update(shared, id, |job| {
            push_log(
                job,
                tr("[vget] La GPU no pudo leer el video; se reintenta con el procesador").into(),
            )
        });
        result = run_ffmpeg(shared, id, command(None), &label, duration, cancel);
    }
    finish(shared, id, result, &input, &temp, &output, cancel)
}

/// Lleva cada archivo terminado a MOV, WebM o AVI: copia las pistas que el
/// formato acepta y recodifica las demás.
fn convert_container(
    shared: &Shared,
    id: u64,
    target: &str,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let ffmpeg = tools::executable("ffmpeg").ok_or(tr("FFmpeg no está instalado"))?;
    let ffprobe = tools::executable("ffprobe").ok_or(tr("FFprobe no está instalado"))?;
    let files = finished_files(shared, id);
    if files.is_empty() {
        return Err(tr("No se encontró el archivo descargado para convertirlo").into());
    }
    let total = files.len();
    let mut done = Vec::new();
    for (n, input) in files.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let ext = input
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let (streams, duration) = container::probe(&ffprobe, &input)?;
        let (map, reencoded) = container::conversion_args(target, &streams);
        // Ya está en ese formato y no hay que tocar nada.
        if ext == target && reencoded.is_empty() {
            done.push(input);
            continue;
        }
        let output = container::output_path(&input, target);
        let stem = input
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "video".into());
        let temp = input.with_file_name(format!(".{stem}.{}.part.{target}", std::process::id()));
        let item = if total > 1 {
            format!(" {}/{total}", n + 1)
        } else {
            String::new()
        };
        let format = target.to_uppercase();
        let label = if reencoded.is_empty() {
            tf!("Pasando a {0}{item}", 0 = format, item = item)
        } else {
            tf!("Convirtiendo a {0}{item}", 0 = format, item = item)
        };
        let mut command = Command::new(&ffmpeg);
        command
            .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-i"])
            .arg(&input)
            .args(&map)
            .args(["-map_metadata", "0", "-max_muxing_queue_size", "4096"])
            .arg(&temp);
        let result = run_ffmpeg(shared, id, command, &label, duration, cancel);
        let output = finish(shared, id, result, &input, &temp, &output, cancel).map_err(|e| {
            tf!(
                "No se pudo pasar a {0}; se guardó el original. {e}",
                0 = target.to_uppercase(),
                e = e
            )
        })?;
        done.push(output);
    }
    update(shared, id, |job| {
        job.file = done.last().cloned().or(job.file.take());
        job.files = done;
    });
    Ok(())
}

const LOG_LINES: usize = 300;

fn push_log(job: &mut Job, line: String) {
    job.log.push(line);
    if job.log.len() > LOG_LINES {
        let extra = job.log.len() - LOG_LINES;
        job.log.drain(..extra);
    }
}

/// Lee hasta el próximo salto de línea o `\r` (FFmpeg reescribe su línea de
/// avance con `\r`). Devuelve cuántos bytes leyó; 0 al terminar.
fn read_segment(reader: &mut impl BufRead, out: &mut Vec<u8>) -> std::io::Result<usize> {
    out.clear();
    let mut total = 0;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(total);
        }
        match available.iter().position(|b| *b == b'\n' || *b == b'\r') {
            Some(end) => {
                out.extend_from_slice(&available[..end]);
                reader.consume(end + 1);
                return Ok(total + end + 1);
            }
            None => {
                let len = available.len();
                out.extend_from_slice(available);
                reader.consume(len);
                total += len;
            }
        }
    }
}

/// Una línea de avance de FFmpeg:
/// `frame=  450 fps=30 q=-1.0 size=  764KiB time=00:00:15.01 bitrate=417kbits/s speed=1.5x elapsed=0:00:10.00`
#[derive(Debug, PartialEq)]
struct FfmpegProgress {
    /// Segundos ya escritos.
    time: f64,
    bytes: Option<f64>,
    /// Segundos que lleva FFmpeg.
    elapsed: Option<f64>,
    /// Veces el tiempo real.
    speed: Option<f64>,
}

impl FfmpegProgress {
    fn parse(line: &str) -> Option<Self> {
        if !(line.starts_with("frame=") || line.starts_with("size=")) {
            return None;
        }
        // "clave=   valor": se juntan para leer cada par.
        let mut compact = String::with_capacity(line.len());
        let mut after_equals = false;
        for c in line.chars() {
            if after_equals && c == ' ' {
                continue;
            }
            after_equals = c == '=';
            compact.push(c);
        }
        let field = |key: &str| {
            compact
                .split_whitespace()
                .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
        };
        let clock = |text: &str| -> Option<f64> {
            let mut seconds = 0.0;
            for part in text.split(':') {
                seconds = seconds * 60.0 + part.parse::<f64>().ok()?;
            }
            Some(seconds)
        };
        let time = clock(field("time")?)?;
        let bytes = field("size").or_else(|| field("Lsize")).and_then(|size| {
            let digits = size.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let value: f64 = digits.parse().ok()?;
            let unit = match &size[digits.len()..] {
                "KiB" => 1024.0,
                "kB" => 1000.0,
                "MiB" => 1_048_576.0,
                "MB" => 1e6,
                "GiB" => 1_073_741_824.0,
                "B" | "" => 1.0,
                _ => return None,
            };
            Some(value * unit)
        });
        Some(Self {
            time,
            bytes,
            elapsed: field("elapsed").and_then(clock),
            speed: field("speed")
                .and_then(|s| s.trim_end_matches('x').parse().ok())
                .filter(|s: &f64| *s > 0.0),
        })
    }

    fn apply(&self, job: &mut Job) {
        job.state = State::Downloading;
        if let Some(total) = job.request.duration.filter(|d| *d > 0.0) {
            job.percent = Some((self.time / total * 100.0).clamp(0.0, 99.9));
            job.eta = self
                .speed
                .map(|speed| ((total - self.time).max(0.0) / speed).round() as u64);
        }
        job.speed = self
            .bytes
            .zip(self.elapsed)
            .filter(|(_, elapsed)| *elapsed > 0.0)
            .map(|(bytes, elapsed)| bytes / elapsed);
    }
}

/// Agrega la salida de errores al registro, para verla con Espacio.
fn keep_log(shared: &Shared, id: u64, text: &str) {
    let lines: Vec<String> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .map(String::from)
        .collect();
    update(shared, id, |job| {
        for line in lines {
            push_log(job, line);
        }
    });
}

/// Los archivos que dejó la descarga (una lista deja varios), los que existen.
fn finished_files(shared: &Shared, id: u64) -> Vec<PathBuf> {
    lock(shared)
        .jobs
        .iter()
        .find(|j| j.id == id)
        .map(|j| {
            if j.files.is_empty() {
                j.file.iter().cloned().collect()
            } else {
                j.files.clone()
            }
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|f| f.is_file())
        .collect()
}

fn current_file(shared: &Shared, id: u64) -> Option<PathBuf> {
    lock(shared)
        .jobs
        .iter()
        .find(|j| j.id == id)
        .and_then(|j| j.file.clone())
        .filter(|f| f.is_file())
}

/// Si la conversión salió bien, el temporal pasa a ser el archivo final y se
/// borra el original; si no, se borra el temporal. Devuelve el archivo final.
fn finish(
    shared: &Shared,
    id: u64,
    result: Result<(), String>,
    input: &std::path::Path,
    temp: &std::path::Path,
    output: &std::path::Path,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    match result {
        Ok(()) if !cancel.load(Ordering::Relaxed) => {
            std::fs::rename(temp, output).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(input);
            let output = output.to_path_buf();
            update(shared, id, |job| job.file = Some(output.clone()));
            Ok(output)
        }
        Ok(()) => {
            let _ = std::fs::remove_file(temp);
            Ok(input.to_path_buf())
        }
        Err(error) => {
            let _ = std::fs::remove_file(temp);
            Err(error)
        }
    }
}

/// Corre FFmpeg mostrando `label` y el porcentaje en la lista.
fn run_ffmpeg(
    shared: &Shared,
    id: u64,
    mut command: Command,
    label: &str,
    duration: Option<f64>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    command
        .args(["-progress", "pipe:1", "-nostats"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process::background(&mut command);
    update(shared, id, |job| {
        job.percent = Some(0.0);
        job.speed = None;
        job.eta = None;
        job.state = State::Processing(label.to_string());
    });
    let mut child = command
        .spawn()
        .map_err(|e| tf!("No se pudo abrir FFmpeg: {e}", e = e))?;
    let pid = child.id();
    update(shared, id, |job| job.pid = Some(pid));
    if cancel.load(Ordering::Relaxed) {
        process::kill_tree(pid);
    }
    let mut stderr = child.stderr.take().expect("stderr con pipe");
    let errors = thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let mut reader = BufReader::new(child.stdout.take().expect("stdout con pipe"));
    let mut buf = Vec::new();
    // Lo escrito hasta ahora: con eso se proyecta cuánto pesará al terminar.
    let mut written: Option<f64> = None;
    while read_segment(&mut reader, &mut buf).unwrap_or(0) > 0 {
        let line = String::from_utf8_lossy(&buf);
        if let Some(size) = line.strip_prefix("total_size=") {
            written = size.trim().parse().ok();
        }
        if let (Some(us), Some(total)) = (
            line.strip_prefix("out_time_us="),
            duration.filter(|d| *d > 0.0),
        ) {
            if let Ok(us) = us.trim().parse::<f64>() {
                let seconds = us / 1_000_000.0;
                let percent = (seconds / total * 100.0).clamp(0.0, 100.0);
                let projected = projected_size(written, seconds, total);
                update(shared, id, |job| {
                    job.percent = Some(percent);
                    if let Some(bytes) = projected {
                        job.state = State::Processing(tf!(
                            "{label} · ≈ {size} al terminar",
                            label = label,
                            size = crate::media::size_label(bytes)
                        ));
                    }
                });
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let errors = errors.join().unwrap_or_default();
    keep_log(shared, id, &errors);
    if status.success() {
        Ok(())
    } else {
        Err(errors
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_string())
    }
}

/// Cuánto pesará lo que convierte FFmpeg, según lo que lleva escrito. Se
/// espera a tener un poco (3 s o el 5 %) para que no salte al principio.
fn projected_size(written: Option<f64>, seconds: f64, total: f64) -> Option<u64> {
    let written = written.filter(|w| *w > 0.0)?;
    (seconds >= 3.0_f64.min(total * 0.5) && seconds >= total * 0.05 && seconds < total)
        .then(|| (written * total / seconds) as u64)
}

/// Aplica una línea de progreso de yt-dlp a la descarga.
fn apply(job: &mut Job, value: &Value) {
    let number = |key: &str| value.get(key).and_then(Value::as_f64);
    // En una lista: en qué video va. Si yt-dlp no sabe el total, se usa el del formulario.
    if let Some(index) = number("index").filter(|i| *i >= 1.0) {
        let count = number("count")
            .map(|c| c as u32)
            .or(job.request.list_total)
            .unwrap_or(0)
            .max(index as u32);
        job.item = Some((index as u32, count));
    }
    match value.get("kind").and_then(Value::as_str) {
        Some("download") => {
            let status = value.get("status").and_then(Value::as_str);
            if status == Some("finished") {
                job.parts_done += 1;
                job.percent = Some(100.0);
                return;
            }
            job.state = State::Downloading;
            let total = number("total").or_else(|| number("estimate"));
            job.percent = number("done")
                .zip(total)
                .filter(|(_, total)| *total > 0.0)
                .map(|(done, total)| (done / total * 100.0).min(100.0));
            job.speed = number("speed");
            job.eta = number("eta").map(|s| s.max(0.0) as u64);
        }
        Some("postprocess") => {
            let name = value.get("name").and_then(Value::as_str).unwrap_or("");
            job.speed = None;
            job.eta = None;
            job.state = State::Processing(postprocess_label(name).into());
        }
        Some("file") => {
            if let Some(path) = value.get("path").and_then(Value::as_str) {
                let path = PathBuf::from(path);
                job.files.push(path.clone());
                job.file = Some(path);
                // En una lista, cada video vuelve a bajar video y audio por separado.
                job.parts_done = 0;
            }
        }
        _ => {}
    }
}

/// Nombre del paso de FFmpeg que entiende cualquiera.
fn postprocess_label(name: &str) -> &'static str {
    match name {
        "Merger" => tr("Uniendo"),
        "ExtractAudio" => tr("Convirtiendo"),
        "VideoRemuxer" | "VideoConvertor" => tr("Convirtiendo"),
        "EmbedThumbnail" => tr("Añadiendo portada"),
        "FFmpegMetadata" => tr("Añadiendo datos"),
        "FFmpegEmbedSubtitle" => tr("Añadiendo subtítulos"),
        "SponsorBlock" | "ModifyChapters" => "SponsorBlock",
        _ => tr("Procesando"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        Job {
            id: 1,
            request: Request {
                url: String::new(),
                title: String::new(),
                folder: PathBuf::new(),
                output: String::new(),
                summary: String::new(),
                args: Vec::new(),
                convert: None,
                container: None,
                duration: None,
                list_total: Some(73),
                photos: Vec::new(),
                media: true,
                best: true,
                cookies: false,
            },
            state: State::Queued,
            percent: None,
            speed: None,
            eta: None,
            parts_done: 0,
            file: None,
            files: Vec::new(),
            item: None,
            log: Vec::new(),
            frames: None,
            added: SystemTime::now(),
            finished: None,
            started: None,
            start_now: false,
            cancel: Arc::new(AtomicBool::new(false)),
            pid: None,
        }
    }

    #[test]
    fn projects_the_final_size() {
        assert_eq!(
            projected_size(Some(1_000_000.0), 1.0, 60.0),
            None,
            "muy pronto"
        );
        assert_eq!(
            projected_size(Some(5_000_000.0), 6.0, 60.0),
            Some(50_000_000)
        );
        assert_eq!(projected_size(None, 30.0, 60.0), None);
        assert_eq!(projected_size(Some(9.0), 60.0, 60.0), None, "ya terminó");
    }

    #[test]
    fn reads_progress_lines() {
        let mut job = job();
        let line: Value = serde_json::from_str(
            r#"{"kind":"download","status":"downloading","done":390,"total":null,"estimate":1000,"speed":20800000.5,"eta":2}"#,
        )
        .unwrap();
        apply(&mut job, &line);
        assert_eq!(job.percent.map(|p| p.round()), Some(39.0));
        assert_eq!(job.eta, Some(2));
        apply(
            &mut job,
            &serde_json::json!({"kind":"download","status":"finished"}),
        );
        assert_eq!(job.parts_done, 1);
        apply(
            &mut job,
            &serde_json::json!({"kind":"postprocess","name":"Merger"}),
        );
        assert_eq!(job.state, State::Processing("Uniendo".into()));
        apply(
            &mut job,
            &serde_json::json!({"kind":"file","path":"/tmp/a.mp4"}),
        );
        assert_eq!(job.file, Some(PathBuf::from("/tmp/a.mp4")));
    }

    #[test]
    fn reads_ffmpeg_progress_of_a_clip() {
        let line = "frame=  450 fps= 30 q=-1.0 size=     764KiB time=00:00:15.00 bitrate= 417.0kbits/s speed=1.5x elapsed=0:00:10.00";
        let progress = FfmpegProgress::parse(line).unwrap();
        assert_eq!(progress.time, 15.0);
        assert_eq!(progress.bytes, Some(764.0 * 1024.0));
        assert_eq!((progress.elapsed, progress.speed), (Some(10.0), Some(1.5)));
        let mut job = job();
        job.request.duration = Some(60.0);
        progress.apply(&mut job);
        assert_eq!(job.percent, Some(25.0));
        assert_eq!(job.eta, Some(30));
        assert_eq!(job.speed.map(|s| s.round()), Some(78234.0));
        // La línea final real de una prueba con recorte.
        let last = FfmpegProgress::parse("frame=  450 fps=0.0 q=-1.0 Lsize=     764KiB time=00:00:15.01 bitrate= 417.0kbits/s speed= 229x elapsed=0:00:00.06").unwrap();
        assert_eq!((last.time, last.speed), (15.01, Some(229.0)));
        assert_eq!(last.bytes, Some(764.0 * 1024.0));
        assert!(FfmpegProgress::parse("size=N/A time=N/A bitrate=N/A speed=N/A").is_none());
        assert!(FfmpegProgress::parse("[download] Destination: a.mp4").is_none());

        let mut reader =
            BufReader::new(&b"frame=1 time=00:00:01.00\rframe=2 time=00:00:02.00\nfin"[..]);
        let mut buf = Vec::new();
        let mut parts = Vec::new();
        while read_segment(&mut reader, &mut buf).unwrap() > 0 {
            parts.push(String::from_utf8_lossy(&buf).into_owned());
        }
        assert_eq!(
            parts,
            [
                "frame=1 time=00:00:01.00",
                "frame=2 time=00:00:02.00",
                "fin"
            ]
        );

        // Una línea que no es UTF-8 (yt-dlp en Windows con la página de
        // códigos 1252) no corta la lectura: se sigue hasta el final.
        let mut reader = BufReader::new(&b"[download] Destination: Regi\xf3n.mp4\nsigue\n"[..]);
        let mut parts = Vec::new();
        while read_segment(&mut reader, &mut buf).unwrap() > 0 {
            parts.push(String::from_utf8_lossy(&buf).into_owned());
        }
        assert_eq!(
            parts,
            ["[download] Destination: Regi\u{fffd}n.mp4", "sigue"]
        );
    }

    /// Convierte de verdad dos videos de una lista con el FFmpeg de vget (si está).
    #[test]
    fn converts_every_video_of_a_list() {
        let Some(ffmpeg) = tools::executable("ffmpeg") else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("vget-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut files = Vec::new();
        for (name, rate) in [("uno", "30"), ("dos", "24000/1001")] {
            let path = dir.join(format!("{name}.mkv"));
            let ok = Command::new(&ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                ])
                .arg(format!("testsrc=size=160x120:rate={rate}:duration=2"))
                .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
                .arg(&path)
                .status()
                .unwrap()
                .success();
            assert!(ok);
            files.push(path);
        }
        let shared = new();
        let mut request = job().request;
        request.list_total = Some(2);
        let id = add(&shared, request.clone(), false);
        update(&shared, id, |job| {
            job.files = files.clone();
            job.file = files.last().cloned();
        });
        let convert_to = Convert {
            engine: Engine::Cpu { speed: 0 },
            codec: crate::hw::Codec::H264,
            quality: 22,
            fps: Some(""),
            ext: "mp4",
        };
        let result = convert(&shared, id, &request, &convert_to, &AtomicBool::new(false));
        let job = snapshot(&shared).remove(0);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(result, Ok(()), "{:?}", job.log);
        assert_eq!(job.files.len(), 2);
        assert!(job
            .files
            .iter()
            .all(|f| f.to_string_lossy().ends_with("[H.264].mp4")));
        assert_eq!(job.item, Some((2, 2)));
        // La barra avanzó aunque el formulario no sabía la duración (como en una lista).
        assert!(job.percent.unwrap_or(0.0) > 90.0, "{:?}", job.percent);

        // Un solo video de la lista, a 119.88 fps: FFmpeg acepta la fracción.
        let dir = std::env::temp_dir().join(format!("vget-one-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tres.mkv");
        assert!(Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i"
            ])
            .arg("testsrc=size=160x120:rate=30:duration=2")
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&path)
            .status()
            .unwrap()
            .success());
        let id = add(&shared, request.clone(), false);
        update(&shared, id, |job| job.file = Some(path.clone()));
        let fast = Convert {
            fps: Some("120000/1001"),
            ..convert_to
        };
        let result = convert(&shared, id, &request, &fast, &AtomicBool::new(false));
        let job = snapshot(&shared).remove(1);
        let rate = tools::executable("ffprobe")
            .and_then(|p| container::probe(&p, job.file.as_ref()?).ok())
            .and_then(|(s, _)| container::frame_rate(&s))
            .map(|r| r.raw);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(result, Ok(()), "{:?}", job.log);
        assert!(job.percent.unwrap_or(0.0) > 90.0, "{:?}", job.percent);
        assert_eq!(rate.as_deref(), Some("120000/1001"));
    }

    #[test]
    fn follows_the_video_of_a_list() {
        let mut job = job();
        apply(
            &mut job,
            &serde_json::json!({"kind":"download","status":"downloading","done":50,"total":100,"index":3,"count":null}),
        );
        assert_eq!(job.item, Some((3, 73)), "total from the form");
        apply(
            &mut job,
            &serde_json::json!({"kind":"postprocess","name":"ExtractAudio","index":4,"count":70}),
        );
        assert_eq!(job.item, Some((4, 70)), "also while converting");
        assert_eq!(job.list_progress().map(|p| p.round()), Some(5.0));
    }
}
