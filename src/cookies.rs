//! La sesión del navegador para yt-dlp. vget lee las cookies con rookie
//! (vendor/rookie), solo las del sitio del enlace, y se las pasa a yt-dlp en
//! un cookies.txt temporal que solo puede leer el usuario y que se borra al
//! terminar. Nunca se guardan ni se copian a otro lado.

use crate::i18n::{tf, tr};
use rookie::enums::Cookie;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Valor de `cookie_browser`: buscar la sesión sola cuando un sitio la pide.
pub const AUTO: &str = "";
/// Valor de `cookie_browser`: no usar ninguna.
pub const NONE: &str = "none";

/// Navegadores que se revisan en Automático, en este orden.
const AUTO_ORDER: [&str; 8] = [
    "firefox", "chrome", "edge", "brave", "chromium", "opera", "vivaldi", "safari",
];

/// Lo que se le agrega a yt-dlp. El archivo temporal vive mientras esto exista.
#[derive(Default)]
pub struct Access {
    args: Vec<String>,
    _jar: Option<Jar>,
}

impl Access {
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// No se pasa ninguna sesión.
    pub fn is_empty(&self) -> bool {
        self.args.is_empty()
    }

    fn pair(flag: &str, value: String) -> Self {
        Self {
            args: vec![flag.into(), value],
            _jar: None,
        }
    }
}

/// La sesión para `url` según Ajustes. `login`: el sitio ya pidió iniciar
/// sesión; en Automático solo entonces se leen los navegadores.
pub fn access(url: &str, login: bool) -> Result<Access, String> {
    let settings = crate::settings::get();
    let file = settings.cookie_file.trim();
    match settings.cookie_browser.as_str() {
        NONE | AUTO if !file.is_empty() => Ok(Access::pair(
            "--cookies",
            crate::form::expand_home(file).display().to_string(),
        )),
        NONE => Ok(Access::default()),
        AUTO if !login => Ok(Access::default()),
        AUTO => automatic(url),
        browser => chosen(browser, url),
    }
}

/// El navegador que eligió el usuario.
fn chosen(browser: &str, url: &str) -> Result<Access, String> {
    let domains = domains(url);
    let Some(read) = reader(browser) else {
        // rookie no conoce este navegador (Whale): que lo lea yt-dlp.
        return Ok(Access::pair("--cookies-from-browser", browser.into()));
    };
    if domains.is_empty() {
        return Ok(Access::default());
    }
    let cookies =
        read(Some(domains.clone())).map_err(|e| remember(problem(browser, &e.to_string())))?;
    jar(cookies, &domains)
}

/// Automático: el navegador con más cookies del sitio (el que tiene la sesión).
/// Sin ninguna, se avisa del primer problema que impidió leer alguno.
fn automatic(url: &str) -> Result<Access, String> {
    let domains = domains(url);
    if domains.is_empty() {
        return Ok(Access::default());
    }
    let mut best: Vec<Cookie> = Vec::new();
    let mut trouble = None;
    for browser in AUTO_ORDER {
        let Some(read) = reader(browser) else {
            continue;
        };
        match read(Some(domains.clone())) {
            Ok(cookies) => {
                let cookies = matching(cookies, &domains);
                if cookies.len() > best.len() {
                    best = cookies;
                }
            }
            // "No está instalado" no es un problema; bloqueado o protegido sí.
            Err(e) => {
                let e = e.to_string();
                if trouble.is_none() && serious(&e) {
                    trouble = Some(problem(browser, &e));
                }
            }
        }
    }
    match trouble {
        Some(trouble) if best.is_empty() => Err(remember(trouble)),
        _ => jar(best, &domains),
    }
}

type Reader = fn(Option<Vec<String>>) -> rookie::Result<Vec<Cookie>>;

fn reader(browser: &str) -> Option<Reader> {
    Some(match browser {
        "brave" => rookie::brave,
        "chrome" => rookie::chrome,
        "chromium" => rookie::chromium,
        "edge" => rookie::edge,
        "firefox" => rookie::firefox,
        "opera" => rookie::opera,
        "vivaldi" => rookie::vivaldi,
        #[cfg(target_os = "macos")]
        "safari" => rookie::safari,
        _ => return None,
    })
}

/// Nombre para mostrar.
fn label(browser: &str) -> String {
    let mut chars = browser.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Un error de rookie que el usuario puede arreglar (no "no está instalado").
fn serious(error: &str) -> bool {
    let e = error.to_lowercase();
    e.contains("admin") || e.contains("keychain") || e.contains("not permitted") || locked(&e)
}

fn locked(error: &str) -> bool {
    let e = error.to_lowercase();
    e.contains("locked") || e.contains("os error 32") || e.contains("being used by another")
}

/// El error de rookie, en palabras del usuario.
fn problem(browser: &str, error: &str) -> String {
    let name = label(browser);
    let e = error.to_lowercase();
    if e.contains("admin") {
        tf!(
            "{browser} protege sus cookies en Windows: abre vget como administrador o usa otro navegador.",
            browser = name
        )
    } else if e.contains("keychain") {
        // macOS pregunta si vget puede usar la clave de "Chrome Safe Storage".
        tf!(
            "macOS no dejó leer la clave de {browser} en el Llavero. Vuelve a intentarlo y elige «Permitir siempre».",
            browser = name
        )
    } else if e.contains("not permitted") {
        // Safari guarda sus cookies en una carpeta protegida.
        tr("Para leer las cookies de Safari, da a tu terminal «Acceso total al disco» en Ajustes del Sistema > Privacidad y seguridad.").into()
    } else if locked(&e) {
        tf!(
            "{browser} tiene sus cookies en uso. Ciérralo del todo, vuelve a intentarlo y después ábrelo otra vez.",
            browser = name
        )
    } else if e.contains("can't find") || e.contains("cannot find") || e.contains("not found") {
        tf!(
            "No se encontraron las cookies de {browser}. ¿Está instalado y abriste al menos una vez?",
            browser = name
        )
    } else {
        tf!(
            "No se pudieron leer las cookies de {browser}: {error}",
            browser = name,
            error = error.trim()
        )
    }
}

/// Mensajes de este módulo ya mostrados, para reconocerlos después.
static PROBLEMS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn remember(message: String) -> String {
    if let Ok(mut list) = PROBLEMS.lock() {
        if !list.contains(&message) {
            list.push(message.clone());
        }
    }
    message
}

/// Errores de yt-dlp que llegaron aunque se pasó la sesión del navegador.
static WITH_SESSION: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Anota que `error` llegó con sesión (Automático la encontró, pero no alcanzó).
pub fn with_session(error: String) -> String {
    if let Ok(mut list) = WITH_SESSION.lock() {
        if !list.contains(&error) {
            list.push(error.clone());
        }
    }
    error
}

pub fn used_session(error: &str) -> bool {
    WITH_SESSION
        .lock()
        .map(|list| list.iter().any(|m| error.contains(m.as_str())))
        .unwrap_or(false)
}

/// El error viene de leer las cookies del navegador (y no de yt-dlp).
pub fn is_problem(error: &str) -> bool {
    PROBLEMS
        .lock()
        .map(|list| list.iter().any(|m| error.contains(m.as_str())))
        .unwrap_or(false)
}

/// Dominios cuyas cookies sirven para `url`: `www.youtube.com/…` → `youtube.com`.
pub fn domains(url: &str) -> Vec<String> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase();
    // Solo letras, números, puntos y guiones: el dominio va a una consulta SQL.
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return Vec::new();
    }
    let labels: Vec<&str> = host.split('.').filter(|l| !l.is_empty()).collect();
    if labels.len() < 2 {
        return Vec::new();
    }
    // bbc.co.uk, algo.com.br: tres partes.
    let short = |l: &str| {
        l.len() <= 3
            && matches!(
                l,
                "co" | "com" | "org" | "net" | "gov" | "edu" | "ac" | "or" | "ne" | "go"
            )
    };
    let keep = if labels.len() >= 3 && short(labels[labels.len() - 2]) {
        3
    } else {
        2
    };
    let base = labels[labels.len() - keep..].join(".");
    let same: &[&str] = match base.as_str() {
        "youtu.be" | "youtube.com" | "youtube-nocookie.com" => &["youtube.com"],
        "fb.watch" | "facebook.com" | "fb.com" => &["facebook.com"],
        "instagr.am" | "instagram.com" => &["instagram.com"],
        "x.com" | "twitter.com" => &["x.com", "twitter.com"],
        _ => &[],
    };
    if same.is_empty() {
        vec![base]
    } else {
        same.iter().map(|d| d.to_string()).collect()
    }
}

/// Solo las del sitio (rookie busca por "contiene": `x.com` también trae `netflix.com`).
fn matching(cookies: Vec<Cookie>, domains: &[String]) -> Vec<Cookie> {
    cookies
        .into_iter()
        .filter(|c| {
            let host = c.domain.trim_start_matches('.').to_ascii_lowercase();
            domains
                .iter()
                .any(|d| host == *d || host.ends_with(&format!(".{d}")))
        })
        .collect()
}

/// Un cookies.txt temporal; se borra al soltarlo.
struct Jar(PathBuf);

impl Drop for Jar {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn jar(cookies: Vec<Cookie>, domains: &[String]) -> Result<Access, String> {
    let text = netscape(&matching(cookies, domains));
    if text.lines().count() <= 1 {
        return Ok(Access::default());
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path =
        std::env::temp_dir().join(format!("vget-cookies-{}-{stamp}.txt", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let jar = Jar(path);
    let mut file = options
        .open(&jar.0)
        .map_err(|e| tf!("No se pudo preparar la sesión: {e}", e = e))?;
    file.write_all(text.as_bytes())
        .map_err(|e| tf!("No se pudo preparar la sesión: {e}", e = e))?;
    Ok(Access {
        args: vec!["--cookies".into(), jar.0.display().to_string()],
        _jar: Some(jar),
    })
}

/// Formato Netscape, el que lee yt-dlp con `--cookies`.
fn netscape(cookies: &[Cookie]) -> String {
    let mut text = String::from("# Netscape HTTP Cookie File\n");
    for c in cookies {
        let bad = |s: &str| s.contains(['\t', '\n', '\r']);
        if c.name.is_empty() || bad(&c.name) || bad(&c.value) || bad(&c.domain) || bad(&c.path) {
            continue;
        }
        let flag = |b: bool| if b { "TRUE" } else { "FALSE" };
        let prefix = if c.http_only { "#HttpOnly_" } else { "" };
        let path = if c.path.is_empty() { "/" } else { &c.path };
        text.push_str(&format!(
            "{prefix}{}\t{}\t{path}\t{}\t{}\t{}\t{}\n",
            c.domain,
            flag(c.domain.starts_with('.')),
            flag(c.secure),
            c.expires.unwrap_or(0),
            c.name,
            c.value
        ));
    }
    text
}

/// Lo que se ve en Ajustes bajo "Cookies del navegador".
pub fn hint(browser: &str) -> &'static str {
    match browser {
        AUTO => tr("Si un sitio pide iniciar sesión, vget usa la de tu navegador."),
        NONE => tr("No se usa ninguna sesión: solo lo que se ve sin iniciar sesión."),
        _ => tr("Si acabas de iniciar sesión, cierra el navegador y vuelve a abrirlo para que surta efecto."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(domain: &str, name: &str) -> Cookie {
        Cookie {
            domain: domain.into(),
            path: "/".into(),
            secure: true,
            expires: Some(2_000_000_000),
            name: name.into(),
            value: "v".into(),
            http_only: name == "sid",
            same_site: 0,
        }
    }

    #[test]
    fn domains_of_links() {
        assert_eq!(
            domains("https://www.youtube.com/watch?v=1"),
            ["youtube.com"]
        );
        assert_eq!(domains("https://youtu.be/abc"), ["youtube.com"]);
        assert_eq!(
            domains("https://m.facebook.com/stories/1"),
            ["facebook.com"]
        );
        assert_eq!(domains("https://vm.tiktok.com/ZM1/"), ["tiktok.com"]);
        assert_eq!(
            domains("https://x.com/a/status/1"),
            ["x.com", "twitter.com"]
        );
        assert_eq!(domains("https://www.bbc.co.uk/iplayer"), ["bbc.co.uk"]);
        assert_eq!(domains("https://user@vimeo.com:443/1"), ["vimeo.com"]);
        assert!(domains("https://evil.com'--/").is_empty());
        assert!(domains("localhost").is_empty());
    }

    #[test]
    fn only_the_site() {
        let all = vec![
            cookie(".x.com", "a"),
            cookie("netflix.com", "b"),
            cookie("api.x.com", "c"),
        ];
        let names: Vec<_> = matching(all, &["x.com".into()])
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, ["a", "c"]);
    }

    #[test]
    fn netscape_lines() {
        let text = netscape(&[
            cookie(".youtube.com", "sid"),
            cookie("youtube.com", "b\tad"),
        ]);
        assert_eq!(
            text,
            "# Netscape HTTP Cookie File\n#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t2000000000\tsid\tv\n"
        );
    }

    #[test]
    fn temporary_file_is_removed() {
        let access = jar(vec![cookie(".youtube.com", "a")], &["youtube.com".into()]).unwrap();
        let path = PathBuf::from(&access.args()[1]);
        assert!(path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        drop(access);
        assert!(!path.exists());
    }

    #[test]
    fn problems_are_recognized() {
        let message = remember(problem("chrome", "database is locked"));
        assert!(message.contains("Chrome"));
        assert!(is_problem(&format!("{message} (algo)")));
        assert!(!is_problem("ERROR: otra cosa"));
    }
}
