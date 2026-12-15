//! Consulta un enlace con el yt-dlp local, en un hilo aparte para no
//! congelar la interfaz. Devuelve todo lo que se puede elegir del video.

use crate::i18n::{tf, tr};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::media::{self, Info};
use crate::photos;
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
    let first = attempt(url, whole_list, slot, false);
    // Automático: sin sesión primero; si el sitio la pide, con la del navegador.
    let error = match first {
        Err(error) if crate::settings::get().automatic_session() && Session::login(&error) => error,
        answer => return answer,
    };
    let access = crate::cookies::access(url, true)?;
    if access.is_empty() {
        return Err(error);
    }
    drop(access);
    match attempt(url, whole_list, slot, true) {
        Ok(mut info) => {
            info.cookies = true;
            Ok(info)
        }
        Err(error) => Err(crate::cookies::with_session(error)),
    }
}

fn attempt(url: &str, whole_list: bool, slot: &Mutex<Option<Child>>, login: bool) -> Answer {
    // Las fotos de TikTok se piden con el enlace de video; un enlace corto
    // recién se sabe que es de fotos por el error de yt-dlp.
    if let Some(video) = photos::video_url(url) {
        return query(&video, whole_list, slot, login);
    }
    match query(url, whole_list, slot, login) {
        Err(error) => match photos::video_url_in(&error) {
            Some(video) => query(&video, whole_list, slot, login),
            None => Err(error),
        },
        answer => answer,
    }
}

/// Un error que se arregla eligiendo otras cookies en Ajustes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Session {
    /// El sitio pide iniciar sesión y no hay ninguna elegida.
    Needed,
    /// Hay una elegida, pero el sitio no la acepta para esto.
    Rejected,
    /// No se pudieron leer las cookies del navegador elegido.
    Unreadable,
}

impl Session {
    pub fn of(error: &str) -> Option<Self> {
        if crate::cookies::is_problem(error) {
            return Some(Self::Unreadable);
        }
        let used = crate::settings::get().has_session() || crate::cookies::used_session(error);
        Self::with(error, used)
    }

    /// El sitio pide iniciar sesión.
    pub fn login(error: &str) -> bool {
        Self::with(error, false) == Some(Self::Needed)
    }

    fn with(error: &str, has_session: bool) -> Option<Self> {
        const UNREADABLE: [&str; 4] = [
            "cookies database",
            "cookie database",
            "dpapi",
            "failed to decrypt",
        ];
        const LOGIN: [&str; 17] = [
            // Facebook manda a iniciar sesión en vez de mostrar la historia.
            "facebook.com/login",
            "login required",
            "log in",
            "logged-in",
            "logged in",
            "sign in",
            "requires authentication",
            "--cookies",
            "registered users",
            "private video",
            "account is private",
            "this post is private",
            "age-restricted",
            "confirm your age",
            "available to everyone",
            "certain audiences",
            "empty media response",
        ];
        let lower = error.to_lowercase();
        let has = |clues: &[&str]| clues.iter().any(|clue| lower.contains(clue));
        if has(&UNREADABLE) {
            Some(Self::Unreadable)
        } else if !has(&LOGIN) {
            None
        } else if has_session {
            Some(Self::Rejected)
        } else {
            Some(Self::Needed)
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::Needed => tr("Este contenido pide iniciar sesión. Elige el navegador en Ajustes > Red > Cookies del navegador."),
            Self::Rejected => tr("Tu sesión no puede ver este contenido o ya venció. Comprueba en tu navegador que se abra."),
            Self::Unreadable => tr("No se pudieron leer las cookies de ese navegador. Elige otro o ninguno."),
        }
    }
}

/// El mismo aviso para una descarga que falló, con el mensaje original.
pub fn explain(error: String) -> String {
    match Session::of(&error) {
        _ if crate::cookies::is_problem(&error) => error,
        Some(session) => format!("{} ({error})", session.text()),
        None => error,
    }
}

/// Carpeta temporal para la página que pide yt-dlp; se borra al soltarla.
struct Pages(PathBuf);

impl Pages {
    fn new() -> Option<Self> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("vget-pagina-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).ok()?;
        Some(Self(dir))
    }

    fn post(&self, url: &str) -> Option<photos::Post> {
        std::fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| std::fs::read(entry.path()).ok())
            .find_map(|page| photos::from_page(url, &String::from_utf8_lossy(&page)))
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn query(url: &str, whole_list: bool, slot: &Mutex<Option<Child>>, login: bool) -> Answer {
    // Vive hasta que yt-dlp termina: el cookies.txt temporal se borra al soltarlo.
    let access = crate::cookies::access(url, login)?;
    let yt_dlp = tools::executable("yt-dlp").ok_or(tr("yt-dlp no está instalado"))?;
    let mut command = Command::new(yt_dlp);
    // El JSON en UTF-8 también en Windows (con un pipe, Python usa la página de códigos).
    command.env("PYTHONIOENCODING", "utf-8");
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
    let pages = photos::may_have_photos(url).then(Pages::new).flatten();
    if let Some(pages) = &pages {
        // Guarda la página en la carpeta donde corre. Sin música no hay
        // formatos, pero las fotos igual sirven.
        command
            .args(["--write-pages", "--ignore-no-formats-error"])
            .current_dir(&pages.0);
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
        .args(access.args())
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
        Some(status) if status.success() => media::parse(url, &out).and_then(|mut info| {
            if let Some(pages) = &pages {
                if let Some(post) = pages.post(url) {
                    // Para yt-dlp puede ser una lista de videos sin formatos.
                    info.photos = post.items;
                    info.title = post.title.unwrap_or(info.title);
                    info.has_video = false;
                    info.playlist = None;
                    info.playlist_partial = false;
                    info.entries.clear();
                    return Ok(info);
                }
                if info.formats.is_empty() && info.playlist.is_none() {
                    return Err(clean_error(&errors.replace("WARNING:", "ERROR:")));
                }
            }
            info.warnings = errors
                .lines()
                .filter_map(|line| line.trim().strip_prefix("WARNING:"))
                .map(|line| line.trim().to_string())
                .take(3)
                .collect();
            Ok(info)
        }),
        // yt-dlp no conoce las historias de Facebook (y en Instagram descarta
        // las fotos), pero la página guardada sí las trae (con sesión).
        _ => match pages.as_ref().and_then(|pages| pages.post(url)) {
            Some(post) => Ok(Info {
                url: url.to_string(),
                title: post.title.unwrap_or_else(|| tr("Historia").into()),
                site: crate::cookies::domains(url).into_iter().next(),
                photos: post.items,
                ..Info::default()
            }),
            None => Err(clean_error(&errors)),
        },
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
    fn knows_when_a_session_is_needed() {
        let private = "[Instagram] Dgz: This content isn't available to everyone: It can't be seen by certain audiences.";
        assert_eq!(Session::with(private, false), Some(Session::Needed));
        assert_eq!(Session::with(private, true), Some(Session::Rejected));
        let locked = "could not find chrome cookies database in \"/home/a\"";
        assert_eq!(Session::with(locked, true), Some(Session::Unreadable));
        let story = "Unsupported URL: https://www.facebook.com/login.php?next=https%3A%2F%2Fwww.facebook.com%2Fstories";
        assert_eq!(Session::with(story, false), Some(Session::Needed));
        assert_eq!(
            Session::with("[youtube] abc: Video unavailable", true),
            None
        );
    }

    #[test]
    fn keeps_only_the_useful_part_of_the_error() {
        let stderr = "WARNING: algo\nERROR: [youtube] abc: Video unavailable (caused by X); please report this issue";
        assert_eq!(clean_error(stderr), "[youtube] abc: Video unavailable");
    }
}
