//! Consulta un enlace con el yt-dlp local, en un hilo aparte para no
//! congelar la interfaz. Devuelve todo lo que se puede elegir del video.

use crate::i18n::{tf, tr};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::media::{self, Info};
use crate::tools;

pub type Answer = Result<Info, String>;

/// Una consulta en marcha. Al soltarla se cancela.
pub struct Probe {
    answer: Receiver<Answer>,
    child: Arc<Mutex<Option<Child>>>,
}

impl Probe {
    /// `whole_list`: si el enlace es de un video dentro de una lista, analizar la lista entera.
    pub fn start(url: &str, whole_list: bool) -> Self {
        let (send, answer) = mpsc::channel();
        let child = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&child);
        let url = url.trim().to_string();
        thread::spawn(move || {
            let _ = send.send(run(&url, whole_list, &slot).map(|mut info| {
                info.whole_list = whole_list;
                info
            }));
        });
        Self { answer, child }
    }

    /// La respuesta, si ya llegó.
    pub fn poll(&self) -> Option<Answer> {
        self.answer.try_recv().ok()
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.child.lock() {
            if let Some(child) = slot.as_mut() {
                crate::process::kill_tree(child.id());
                let _ = child.kill();
            }
        }
    }
}

fn run(url: &str, whole_list: bool, slot: &Mutex<Option<Child>>) -> Answer {
    let yt_dlp = tools::executable("yt-dlp").ok_or(tr("yt-dlp no está instalado"))?;
    let mut command = Command::new(yt_dlp);
    command.args([
        // Solo lo que vget le pide, sin la configuración que haya en el sistema.
        "--ignore-config",
        "--skip-download",
        "--no-progress",
        // Todo en un JSON, para sacar la calidad máxima de la lista de formatos.
        "--dump-single-json",
    ]);
    // Un video dentro de una lista se analiza solo, salvo que se pida la lista.
    // Una lista o un canal se lee "plano": solo los títulos, hasta playlist::LIMIT.
    if media::video_in_list(url) && !whole_list {
        command.arg("--no-playlist");
    } else {
        command
            .args(["--yes-playlist", "--flat-playlist", "--playlist-items"])
            .arg(format!(":{}", crate::playlist::LIMIT));
    }
    // YouTube necesita un motor de JavaScript: el deno de vget.
    if let Some(deno) = tools::executable("deno") {
        command
            .arg("--js-runtimes")
            .arg(format!("deno:{}", deno.display()));
    }
    if let Some(ffmpeg) = tools::executable("ffmpeg") {
        command.arg("--ffmpeg-location").arg(ffmpeg);
    }
    command
        .args(crate::settings::get().network_args())
        .arg("--")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::process::background(&mut command);

    let mut child = command
        .spawn()
        .map_err(|e| tf!("No se pudo abrir yt-dlp: {e}", e = e))?;
    let mut stdout = child.stdout.take().expect("stdout con pipe");
    let mut stderr = child.stderr.take().expect("stderr con pipe");
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(child);
    }

    // stderr se lee en otro hilo para que ninguno de los dos se llene y bloquee.
    let errors = thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let mut out = String::new();
    let _ = stdout.read_to_string(&mut out);
    let errors = errors.join().unwrap_or_default();

    let status = slot
        .lock()
        .ok()
        .and_then(|mut guard| guard.take())
        .and_then(|mut child| child.wait().ok());

    match status {
        Some(status) if status.success() => media::parse(url, &out).map(|mut info| {
            info.warnings = errors
                .lines()
                .filter_map(|line| line.trim().strip_prefix("WARNING:"))
                .map(|line| line.trim().to_string())
                .take(3)
                .collect();
            info
        }),
        _ => Err(clean_error(&errors)),
    }
}

/// La última línea `ERROR:` de yt-dlp, sin el texto que pide reportar el fallo.
pub fn clean_error(stderr: &str) -> String {
    let line = stderr
        .lines()
        .rev()
        .find(|line| line.starts_with("ERROR:"))
        .or_else(|| stderr.lines().rev().find(|line| !line.trim().is_empty()))
        .unwrap_or(tr("yt-dlp no devolvió nada"));
    let line = line.trim_start_matches("ERROR:").trim();
    let line = line.split("; please report").next().unwrap_or(line);
    let line = line.split(" (caused by").next().unwrap_or(line);
    line.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_useful_part_of_the_error() {
        let stderr = "WARNING: algo\nERROR: [youtube] abc: Video unavailable (caused by X); please report this issue";
        assert_eq!(clean_error(stderr), "[youtube] abc: Video unavailable");
    }
}
