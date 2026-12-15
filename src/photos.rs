//! Publicaciones de fotos de TikTok (`/photo/…`) e Instagram (`/p/…`), e
//! historias de Facebook e Instagram (`/stories/…`, solo con sesión).
//!
//! yt-dlp no las soporta: de TikTok solo da la música, y solo con el enlace
//! `/video/…`; en Instagram espera que todo sea video. Las respuestas que pide
//! para eso traen las fotos originales, así que se leen de ahí y vget las baja.

use crate::i18n::{tf, tr};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Más que cualquier foto o video de una publicación; evita llenar el disco si
/// algo responde mal.
const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Photo {
    /// La misma foto en varios servidores: si uno falla, se prueba el otro.
    pub urls: Vec<String>,
    /// En Instagram, una publicación puede mezclar fotos y videos.
    pub video: bool,
    /// Historias de Facebook: el video en su mejor calidad, en partes.
    pub dash: Option<Dash>,
}

/// Video y sonido por separado, como los sirve Facebook en su mejor calidad.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dash {
    pub video: String,
    pub audio: Option<String>,
    /// El lado corto: un video vertical de 1080x1920 es 1080p.
    pub height: u64,
}

/// Lo que trae la página de una publicación con fotos.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Post {
    pub items: Vec<Photo>,
    /// Autor y descripción, si el título de yt-dlp no los da.
    pub title: Option<String>,
}

/// "1 foto", "8 fotos", "15 fotos y 1 video"
pub fn count_text(items: &[Photo]) -> String {
    let videos = items.iter().filter(|item| item.video).count();
    let photos = match items.len() - videos {
        0 if videos == 1 => return tr("1 video").to_string(),
        0 => return tf!("{0} videos", 0 = videos),
        1 => tr("1 foto").to_string(),
        n => tf!("{0} fotos", 0 = n),
    };
    match videos {
        0 => photos,
        1 => tf!("{photos} y 1 video", photos = photos),
        n => tf!("{photos} y {0} videos", 0 = n, photos = photos),
    }
}

fn is_site(url: &str, site: &str) -> bool {
    let Some((scheme, rest)) = url.trim().split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.to_ascii_lowercase();
    matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        && (host == site || host.ends_with(&format!(".{site}")))
}

/// Un sitio con publicaciones de fotos que vget sabe leer.
pub fn may_have_photos(url: &str) -> bool {
    is_tiktok(url) || is_site(url, "instagram.com") || story_card(url).is_some()
}

/// La historia de un enlace de Facebook: `/stories/<grupo>/<historia>/` o
/// `/stories/?card_id=<historia>`.
fn story_card(url: &str) -> Option<String> {
    if !is_site(url, "facebook.com") {
        return None;
    }
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let mut parts = path.split('/').skip(3);
    parts.find(|part| *part == "stories")?;
    let card = parts.nth(1).filter(|card| !card.is_empty()).or_else(|| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix("card_id="))
    })?;
    Some(card.replace("%3D", "=").replace("%3d", "="))
}

/// Un enlace de TikTok, también los cortos (`vm.tiktok.com`).
pub fn is_tiktok(url: &str) -> bool {
    is_site(url, "tiktok.com")
}

/// `…/@autor/photo/123` → `…/@autor/video/123`, el que entiende yt-dlp.
pub fn video_url(url: &str) -> Option<String> {
    let url = url.trim();
    let path = url.split(['?', '#']).next()?;
    (is_tiktok(url) && path.contains("/photo/")).then(|| path.replacen("/photo/", "/video/", 1))
}

/// Los enlaces cortos llevan a uno de fotos, y yt-dlp lo dice en su error:
/// "Unsupported URL: https://www.tiktok.com/@autor/photo/123".
pub fn video_url_in(error: &str) -> Option<String> {
    error.split_whitespace().find_map(video_url)
}

/// Las fotos de una respuesta guardada; `None` si no es una publicación con fotos.
pub fn from_page(url: &str, page: &str) -> Option<Post> {
    if is_tiktok(url) {
        from_tiktok(page)
    } else if let Some(card) = story_card(url) {
        from_facebook_story(&card, page)
    } else if let Some(reel) = instagram_reel(url) {
        from_instagram_stories(&reel, page)
    } else {
        from_instagram(shortcode(url)?, page)
    }
}

/// Las historias vienen en los datos de la página (`<script … data-sjs>`):
/// el grupo del enlace con todas las de esa persona, fotos y videos, y otros
/// grupos de contactos sin el video. Se toma el grupo que tiene la del enlace.
fn from_facebook_story(card: &str, html: &str) -> Option<Post> {
    let mut found = Vec::new();
    for json in html
        .split("<script type=\"application/json\"")
        .skip(1)
        .filter_map(|chunk| {
            let (_, rest) = chunk.split_once('>')?;
            let (json, _) = rest.split_once("</script>")?;
            serde_json::from_str::<Value>(json).ok()
        })
    {
        find_stories(&json, card, &mut found);
    }
    // El mismo grupo aparece varias veces; a veces sin los videos.
    found.into_iter().max_by_key(|post| post.items.len())
}

fn find_stories(json: &Value, card: &str, found: &mut Vec<Post>) {
    match json {
        Value::Object(map) => {
            if let Some(edges) = map
                .get("unified_stories_with_notes")
                .and_then(|stories| stories["edges"].as_array())
            {
                if edges
                    .iter()
                    .any(|edge| edge["node"]["id"].as_str() == Some(card))
                {
                    let owner = map
                        .get("story_bucket_owner")
                        .and_then(|owner| owner["name"].as_str());
                    if let Some(post) = bucket(edges, owner) {
                        found.push(post);
                    }
                }
            }
            for value in map.values() {
                find_stories(value, card, found);
            }
        }
        Value::Array(list) => {
            for value in list {
                find_stories(value, card, found);
            }
        }
        _ => {}
    }
}

/// Todas las historias de un grupo, de la más antigua a la más nueva.
fn bucket(edges: &[Value], owner: Option<&str>) -> Option<Post> {
    let mut items = Vec::new();
    let mut first = None;
    for edge in edges {
        let node = &edge["node"];
        let media = &node["attachments"][0]["media"];
        let Some(item) = media.as_object().and_then(|_| facebook_item(media)) else {
            continue;
        };
        first = first.or(node["creation_time"].as_i64());
        items.push(item);
    }
    if items.is_empty() {
        return None;
    }
    let when = first
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H.%M")
                .to_string()
        });
    let title = [owner.map(String::from), when]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" - ");
    let kind = if items.len() == 1 {
        tr("historia")
    } else {
        tr("historias")
    };
    Some(Post {
        items,
        title: (!title.is_empty()).then(|| format!("{title} ({kind})")),
    })
}

fn facebook_item(media: &Value) -> Option<Photo> {
    match media["__typename"].as_str()? {
        "Photo" => Some(Photo {
            urls: secure(&media["image"]["uri"]).into_iter().collect(),
            ..Default::default()
        }),
        "Video" => {
            let result = &media["videoDeliveryResponseFragment"]["videoDeliveryResponseResult"];
            // El .mp4 de siempre: HD primero; si no viene, el de antes.
            let mut progressive: Vec<(bool, String)> = result["progressive_urls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    let hd = item["metadata"]["quality"].as_str() == Some("HD");
                    Some((hd, secure(&item["progressive_url"])?))
                })
                .collect();
            progressive.sort_by_key(|(hd, _)| !hd);
            let mut urls: Vec<String> = progressive.into_iter().map(|(_, url)| url).collect();
            if urls.is_empty() {
                urls.extend(secure(&media["playable_url"]));
            }
            let dash = result["dash_manifests"][0]["manifest_xml"]
                .as_str()
                .and_then(best_dash);
            (!urls.is_empty() || dash.is_some()).then_some(Photo {
                urls,
                video: true,
                dash,
            })
        }
        _ => None,
    }
}

/// El video más alto y el sonido de un manifiesto DASH de Facebook.
fn best_dash(manifest: &str) -> Option<Dash> {
    let mut video: Option<(u64, String)> = None;
    let mut audio = None;
    for representation in manifest.split("<Representation").skip(1) {
        let head = representation.split('>').next().unwrap_or("");
        let attribute = |name: &str| {
            head.split(&format!(" {name}=\""))
                .nth(1)
                .and_then(|rest| rest.split('"').next())
        };
        let Some(url) = representation
            .split("<BaseURL>")
            .nth(1)
            .and_then(|rest| rest.split("</BaseURL>").next())
            .map(|url| url.replace("&amp;", "&"))
            .filter(|url| url.starts_with("https://"))
        else {
            continue;
        };
        let mime = attribute("mimeType").unwrap_or("");
        if mime.starts_with("audio/") {
            audio.get_or_insert(url);
        } else if mime.starts_with("video/") {
            let side = |name| attribute(name).and_then(|v| v.parse::<u64>().ok());
            let height = match (side("width"), side("height")) {
                (Some(w), Some(h)) => w.min(h),
                (w, h) => w.or(h).unwrap_or(0),
            };
            if video.as_ref().is_none_or(|(best, _)| height > *best) {
                video = Some((height, url));
            }
        }
    }
    let (height, video) = video?;
    Some(Dash {
        video,
        audio,
        height,
    })
}

/// Baja un archivo entero a `path`; devuelve su extensión según el contenido.
pub fn download_file(
    agent: &ureq::Agent,
    url: &str,
    path: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64, f64),
) -> Result<&'static str, String> {
    fetch(agent, url, path, cancel, progress)
}

/// Une video y sonido sin recodificar, en un MP4 que se abre en cualquier lado.
pub fn merge(
    ffmpeg: &Path,
    video: &Path,
    audio: Option<&Path>,
    output: &Path,
) -> Result<(), String> {
    let mut command = std::process::Command::new(ffmpeg);
    command
        .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-i"])
        .arg(video);
    if let Some(audio) = audio {
        command
            .arg("-i")
            .arg(audio)
            .args(["-map", "0:v:0", "-map", "1:a:0"]);
    }
    command
        .args(["-c", "copy", "-movflags", "+faststart"])
        .arg(output)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    crate::process::background(&mut command);
    let result = command.output().map_err(|e| e.to_string())?;
    if result.status.success() {
        Ok(())
    } else {
        Err(crate::probe::clean_error(&String::from_utf8_lossy(
            &result.stderr,
        )))
    }
}

fn from_tiktok(html: &str) -> Option<Post> {
    const ID: &str = "id=\"__UNIVERSAL_DATA_FOR_REHYDRATION__\"";
    let (_, rest) = html.split_once(ID)?;
    let (_, rest) = rest.split_once('>')?;
    let (json, _) = rest.split_once("</script>")?;
    let json: Value = serde_json::from_str(json).ok()?;
    let items: Vec<Photo> = json["__DEFAULT_SCOPE__"]["webapp.video-detail"]["itemInfo"]
        ["itemStruct"]["imagePost"]["images"]
        .as_array()?
        .iter()
        .map(|image| Photo {
            dash: None,
            urls: image["imageURL"]["urlList"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(secure)
                .collect(),
            video: false,
        })
        .filter(|photo| !photo.urls.is_empty())
        .collect();
    (!items.is_empty()).then_some(Post { items, title: None })
}

/// El código de la publicación: `instagram.com/p/<código>/` (o `reel`, `tv`).
fn shortcode(url: &str) -> Option<&str> {
    let path = url.split(['?', '#']).next()?;
    let mut parts = path.split('/').skip(3);
    parts.find(|part| matches!(*part, "p" | "reel" | "reels" | "tv"))?;
    parts.next().filter(|code| !code.is_empty())
}

/// La historia de Instagram del enlace: `/stories/<usuario>/<id>/` (todas las
/// de esa persona) o `/stories/highlights/<id>/` (una historia destacada).
#[derive(Debug, PartialEq)]
enum Reel {
    User(String),
    Highlight(String),
}

fn instagram_reel(url: &str) -> Option<Reel> {
    if !is_site(url, "instagram.com") {
        return None;
    }
    let path = url.split(['?', '#']).next()?;
    let mut parts = path.split('/').skip(3).filter(|part| !part.is_empty());
    if parts.next()? != "stories" {
        return None;
    }
    match (parts.next()?, parts.next()) {
        ("highlights", Some(id)) => Some(Reel::Highlight(id.to_string())),
        (user, _) => Some(Reel::User(user.to_ascii_lowercase())),
    }
}

/// Las historias vienen dentro de la página (`xdt_api__v1__feed__reels_media`,
/// en un `<script type="application/json">`) o en la respuesta de
/// `feed/reels_media` que pide yt-dlp, que ya no siempre llega. yt-dlp además
/// se queda solo con los videos: aquí se leen fotos y videos, en orden.
fn from_instagram_stories(reel: &Reel, page: &str) -> Option<Post> {
    let mut reels = Vec::new();
    match serde_json::from_str::<Value>(page) {
        Ok(json) => collect_reels(&json, &mut reels),
        Err(_) => {
            for json in page
                .split("<script type=\"application/json\"")
                .skip(1)
                .filter_map(|chunk| {
                    let (_, rest) = chunk.split_once('>')?;
                    let (json, _) = rest.split_once("</script>")?;
                    serde_json::from_str::<Value>(json).ok()
                })
            {
                collect_reels(&json, &mut reels);
            }
        }
    }
    let found = reels
        .into_iter()
        .filter(|candidate| match reel {
            Reel::Highlight(id) => {
                let key = candidate["id"].as_str().unwrap_or_default();
                key == format!("highlight:{id}") || key == id
            }
            Reel::User(name) => candidate["user"]["username"]
                .as_str()
                .is_some_and(|user| user.eq_ignore_ascii_case(name)),
        })
        // La misma historia puede venir dos veces; la más completa.
        .max_by_key(|candidate| candidate["items"].as_array().map_or(0, Vec::len))?;
    let list = found["items"].as_array()?;
    let items: Vec<Photo> = list.iter().filter_map(instagram_item).collect();
    if items.is_empty() {
        return None;
    }
    let user = found["user"]["username"].as_str();
    let when = list
        .first()
        .and_then(|item| item["taken_at"].as_i64())
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H.%M")
                .to_string()
        });
    let name = match (reel, found["title"].as_str()) {
        (Reel::Highlight(_), Some(title)) => Some(title.to_string()),
        _ => when,
    };
    let title = [user.map(String::from), name]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" - ");
    let kind = if items.len() == 1 {
        tr("historia")
    } else {
        tr("historias")
    };
    Some(Post {
        items,
        title: (!title.is_empty()).then(|| format!("{title} ({kind})")),
    })
}

/// Los grupos de historias (`reels` o `reels_media`), estén donde estén.
fn collect_reels(json: &Value, out: &mut Vec<Value>) {
    match json {
        Value::Object(map) => {
            if let Some(Value::Object(reels)) = map.get("reels") {
                out.extend(reels.values().cloned());
            }
            if let Some(Value::Array(reels)) = map.get("reels_media") {
                out.extend(reels.iter().cloned());
            }
            for value in map.values() {
                collect_reels(value, out);
            }
        }
        Value::Array(list) => {
            for value in list {
                collect_reels(value, out);
            }
        }
        _ => {}
    }
}

fn from_instagram(code: &str, page: &str) -> Option<Post> {
    let json: Value = serde_json::from_str(page).ok()?;
    let post = find_post(&json, code)?;
    let items: Vec<Photo> = match post["carousel_media"].as_array() {
        Some(media) if !media.is_empty() => media.iter().filter_map(instagram_item).collect(),
        _ => instagram_item(post).into_iter().collect(),
    };
    // Si todo es video, yt-dlp lo hace mejor: elige calidad, convierte…
    if items.iter().all(|item| item.video) {
        return None;
    }
    let caption = post["caption"]["text"]
        .as_str()
        .and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()));
    let title = match (post["user"]["username"].as_str(), caption) {
        (Some(user), Some(caption)) => Some(format!("{user} - {caption}")),
        // Sin descripción, el código distingue una publicación de otra.
        (Some(user), None) => Some(format!("{user} - {code}")),
        (None, caption) => caption.map(String::from),
    };
    Some(Post { items, title })
}

/// Busca la publicación en la respuesta: dónde viene cambia con y sin sesión.
fn find_post<'a>(json: &'a Value, code: &str) -> Option<&'a Value> {
    match json {
        Value::Object(map) => {
            if map.get("code").and_then(Value::as_str) == Some(code)
                && (map.contains_key("image_versions2") || map.contains_key("carousel_media"))
            {
                return Some(json);
            }
            map.values().find_map(|value| find_post(value, code))
        }
        Value::Array(list) => list.iter().find_map(|value| find_post(value, code)),
        _ => None,
    }
}

fn instagram_item(media: &Value) -> Option<Photo> {
    let videos = media["video_versions"].as_array().filter(|v| !v.is_empty());
    let versions = videos.or_else(|| media["image_versions2"]["candidates"].as_array())?;
    // La más grande primero. Sin sesión no dicen el tamaño, pero ya vienen así:
    // el orden se mantiene entre iguales.
    let mut versions: Vec<&Value> = versions.iter().collect();
    versions.sort_by_key(|v| std::cmp::Reverse(v["width"].as_u64().unwrap_or(0)));
    let urls: Vec<String> = versions
        .into_iter()
        .filter_map(|version| secure(&version["url"]))
        .take(2)
        .collect();
    (!urls.is_empty()).then_some(Photo {
        urls,
        video: videos.is_some(),
        dash: None,
    })
}

fn secure(url: &Value) -> Option<String> {
    url.as_str()
        .filter(|url| url.starts_with("https://"))
        .map(String::from)
}

/// Una carpeta que no se mezcle con otra publicación del mismo título.
pub fn fresh_folder(wanted: &Path) -> PathBuf {
    let used = |path: &Path| {
        path.exists() && fs::read_dir(path).map_or(true, |mut files| files.next().is_some())
    };
    let name = wanted
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    (1..)
        .map(|n| match n {
            1 => wanted.to_path_buf(),
            n => wanted.with_file_name(format!("{name} ({n})")),
        })
        .find(|path| !used(path))
        .unwrap_or_else(|| wanted.to_path_buf())
}

/// La extensión según el contenido: el enlace no siempre dice la verdad.
fn extension(start: &[u8]) -> Option<&'static str> {
    match start {
        [0xFF, 0xD8, 0xFF, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [b'G', b'I', b'F', b'8', ..] => Some("gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        // La misma estructura para fotos y videos: la marca dice cuál es.
        [_, _, _, _, b'f', b't', b'y', b'p', brand @ ..] if brand.len() >= 4 => {
            Some(match &brand[..4] {
                b"avif" | b"avis" => "avif",
                b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => "heic",
                _ => "mp4",
            })
        }
        _ => None,
    }
}

/// Baja una foto como `dir/<name>.<extensión>`. `progress` recibe los bytes
/// bajados, el total (0 si no se sabe) y los bytes por segundo.
pub fn download(
    agent: &ureq::Agent,
    photo: &Photo,
    dir: &Path,
    name: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64, f64),
) -> Result<PathBuf, String> {
    let part = dir.join(format!("{name}.part"));
    let mut error = String::new();
    for url in &photo.urls {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match fetch(agent, url, &part, cancel, progress) {
            Ok(ext) => {
                let path = dir.join(format!("{name}.{ext}"));
                return fs::rename(&part, &path)
                    .map(|()| path)
                    .map_err(|e| e.to_string());
            }
            Err(e) => error = e,
        }
    }
    let _ = fs::remove_file(&part);
    Err(error)
}

fn fetch(
    agent: &ureq::Agent,
    url: &str,
    part: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64, f64),
) -> Result<&'static str, String> {
    let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(0);
    let mut reader = response.body_mut().with_config().limit(MAX_BYTES).reader();
    let mut file = fs::File::create(part).map_err(|e| e.to_string())?;
    let mut start = Vec::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let (mut done, began) = (0_u64, Instant::now());
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(String::new());
        }
        let read = reader
            .read(&mut buffer)
            .map_err(|e| tf!("Se cortó la descarga: {e}", e = e))?;
        if read == 0 {
            break;
        }
        if start.len() < 16 {
            start.extend_from_slice(&buffer[..read.min(16)]);
        }
        file.write_all(&buffer[..read]).map_err(|e| e.to_string())?;
        done += read as u64;
        let seconds = began.elapsed().max(Duration::from_millis(1)).as_secs_f64();
        progress(done, total, done as f64 / seconds);
    }
    extension(&start).ok_or_else(|| tr("El sitio no devolvió una imagen").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_photo_links() {
        assert_eq!(
            video_url("https://www.tiktok.com/@ana_1/photo/7703?is_from_webapp=1").as_deref(),
            Some("https://www.tiktok.com/@ana_1/video/7703")
        );
        assert_eq!(video_url("https://www.tiktok.com/@ana/video/7703"), None);
        assert_eq!(video_url("https://example.com/tiktok.com/photo/1"), None);
        assert_eq!(video_url("https://nottiktok.com/@a/photo/1"), None);
        assert!(is_tiktok("https://vm.tiktok.com/ZM123/"));
        assert_eq!(
            video_url_in("Unsupported URL: https://www.tiktok.com/@ana/photo/7703").as_deref(),
            Some("https://www.tiktok.com/@ana/video/7703")
        );
        assert_eq!(video_url_in("Video unavailable"), None);
    }

    #[test]
    fn reads_the_photos_of_a_page() {
        let page = r#"<script id="__UNIVERSAL_DATA_FOR_REHYDRATION__" type="application/json">{"__DEFAULT_SCOPE__":{"webapp.video-detail":{"itemInfo":{"itemStruct":{"imagePost":{"images":[
            {"imageURL":{"urlList":["https://a/1.jpeg","https://b/1.jpeg"]},"imageWidth":1940},
            {"imageURL":{"urlList":["http://inseguro/2.jpeg"]}},
            {"imageURL":{"urlList":["https://a/3.jpeg"]}}]}}}}}}</script>"#;
        let url = "https://www.tiktok.com/@a/video/1";
        let photos = from_page(url, page).unwrap().items;
        assert_eq!(photos.len(), 2, "sin https no se baja");
        assert_eq!(photos[0].urls.len(), 2);
        assert_eq!(from_page(url, "<html>otra cosa</html>"), None);
        assert_eq!(from_page(url, &page.replace("imagePost", "video")), None);
    }

    #[test]
    fn reads_an_instagram_post_with_photos_and_videos() {
        let page = r#"{"data":{"otra":{"code":"ZZZ","image_versions2":{"candidates":[{"url":"https://x/no.jpg"}]}},
            "post":{"code":"Abc-1","user":{"username":"ana"},"caption":{"text":"\n Diciembre \nmás"},
            "image_versions2":{"candidates":[{"url":"https://a/portada.jpg"}]},"carousel_media":[
            {"code":"H1","image_versions2":{"candidates":[{"url":"https://a/original.jpg"},{"url":"https://a/1080.jpg"}]}},
            {"code":"H2","image_versions2":{"candidates":[{"url":"https://a/v.jpg"}]},"video_versions":[{"url":"https://a/v.mp4"}]},
            {"code":"H3","image_versions2":{"candidates":[{"url":"https://a/chica.jpg","width":640},{"url":"https://a/grande.jpg","width":1440}]}}]}}}"#;
        let url = "https://www.instagram.com/p/Abc-1/?img_index=2";
        let post = from_page(url, page).unwrap();
        let first: Vec<&str> = post.items.iter().map(|p| p.urls[0].as_str()).collect();
        assert_eq!(
            first,
            [
                "https://a/original.jpg",
                "https://a/v.mp4",
                "https://a/grande.jpg"
            ]
        );
        assert_eq!(post.title.as_deref(), Some("ana - Diciembre"));
        assert_eq!(count_text(&post.items), "2 fotos y 1 video");
        // Un reel es todo video: queda para yt-dlp.
        let reel = r#"{"code":"Abc-1","image_versions2":{"candidates":[]},"video_versions":[{"url":"https://a/v.mp4"}]}"#;
        assert_eq!(from_page(url, reel), None);
        assert_eq!(
            shortcode("https://www.instagram.com/ana/reel/Xy_9/"),
            Some("Xy_9")
        );
        assert_eq!(shortcode("https://www.instagram.com/ana/"), None);
        assert!(may_have_photos(url) && !may_have_photos("https://youtu.be/x"));
    }

    #[test]
    fn reads_a_facebook_story() {
        let url = "https://www.facebook.com/stories/2265/UzpfSVNDOjI2ODk=/?view_single=1";
        assert_eq!(story_card(url).as_deref(), Some("UzpfSVNDOjI2ODk="));
        let old = "https://www.facebook.com/stories/?campaign_id=3&card_id=UzpfSVNDOjQy%3D";
        assert_eq!(story_card(old).as_deref(), Some("UzpfSVNDOjQy="));
        assert!(story_card("https://www.facebook.com/reel/123").is_none());
        let manifest = r#"<MPD><Representation id="v1" mimeType="video/mp4" width="360" height="640"><BaseURL>https://f/360.mp4?a=1&amp;b=2</BaseURL></Representation><Representation id="v2" mimeType="video/mp4" width="1080" height="1920"><BaseURL>https://f/1080.mp4</BaseURL></Representation><Representation id="a" mimeType="audio/mp4"><BaseURL>https://f/a.mp4</BaseURL></Representation></MPD>"#;
        let media = serde_json::json!({"__typename": "Video", "videoDeliveryResponseFragment": {"videoDeliveryResponseResult": {
            "dash_manifests": [{"manifest_xml": manifest}],
            "progressive_urls": [{"progressive_url": "https://f/sd.mp4", "metadata": {"quality": "SD"}},
                                 {"progressive_url": "https://f/hd.mp4", "metadata": {"quality": "HD"}}]}}});
        let page = format!(
            "<script type=\"application/json\" data-sjs>{}</script>",
            serde_json::json!({
                "bucket": {"story_bucket_owner": {"name": "Ana"}, "unified_stories_with_notes": {"edges": [
                    {"node": {"id": "anterior", "creation_time": 1797299000, "attachments": [{"media": {"__typename": "Photo", "image": {"uri": "https://f/1.jpg"}}}]}},
                    {"node": {"id": "UzpfSVNDOjI2ODk=", "creation_time": 1797299542, "attachments": [{"media": media}]}}]}},
                // El mismo grupo otra vez, sin los videos.
                "extendedViewerBucket": {"unified_stories_with_notes": {"edges": [
                    {"node": {"id": "UzpfSVNDOjI2ODk="}}]}},
                // Otro contacto: no se mezcla.
                "buckets": [{"story_bucket_owner": {"name": "Luis"}, "unified_stories_with_notes": {"edges": [
                    {"node": {"id": "de-luis", "attachments": [{"media": {"__typename": "Photo", "image": {"uri": "https://f/luis.jpg"}}}]}}]}}]
            })
        );
        let post = from_page(url, &page).unwrap();
        assert_eq!(post.items.len(), 2, "todas las de Ana, en orden");
        assert_eq!(post.items[0].urls, ["https://f/1.jpg"]);
        let item = &post.items[1];
        assert!(item.video);
        assert_eq!(item.urls, ["https://f/hd.mp4", "https://f/sd.mp4"]);
        let dash = item.dash.as_ref().unwrap();
        assert_eq!(
            (dash.height, dash.video.as_str()),
            (1080, "https://f/1080.mp4")
        );
        assert_eq!(dash.audio.as_deref(), Some("https://f/a.mp4"));
        let title = post.title.unwrap();
        assert!(
            title.starts_with("Ana - 2026-") && title.ends_with("(historias)"),
            "{title}"
        );
        assert_eq!(count_text(&post.items), "1 foto y 1 video");
        assert_eq!(
            best_dash(&manifest.replace("1920", "100")).unwrap().height,
            360
        );
    }

    #[test]
    fn reads_instagram_stories() {
        assert_eq!(
            instagram_reel("https://www.instagram.com/stories/Ana.Pz/3712/?igsh=1"),
            Some(Reel::User("ana.pz".into()))
        );
        assert_eq!(
            instagram_reel("https://instagram.com/stories/highlights/1790/"),
            Some(Reel::Highlight("1790".into()))
        );
        assert_eq!(instagram_reel("https://www.instagram.com/p/Xy/"), None);
        assert!(may_have_photos("https://www.instagram.com/stories/ana/1/"));
        let page = serde_json::json!({"reels": {"55": {"id": "55", "user": {"username": "ana.pz"}, "items": [
            {"taken_at": 1797299000, "image_versions2": {"candidates": [
                {"url": "https://i/s.jpg", "width": 320}, {"url": "https://i/b.jpg", "width": 1080}]}},
            {"taken_at": 1797299500, "video_versions": [{"url": "https://i/v.mp4", "width": 720}],
             "image_versions2": {"candidates": [{"url": "https://i/portada.jpg", "width": 720}]}}]}}})
        .to_string();
        let url = "https://www.instagram.com/stories/ana.pz/3712/";
        let post = from_page(url, &page).unwrap();
        assert_eq!(count_text(&post.items), "1 foto y 1 video");
        assert_eq!(post.items[0].urls, ["https://i/b.jpg", "https://i/s.jpg"]);
        assert_eq!(post.items[1].urls, ["https://i/v.mp4"]);
        let title = post.title.unwrap();
        assert!(
            title.starts_with("ana.pz - 2026-") && title.ends_with("(historias)"),
            "{title}"
        );
        // Dentro de la página, como la manda Instagram ahora.
        let html = format!(
            "<html><script type=\"application/json\" data-sjs>{}</script></html>",
            serde_json::json!({"require": [["x", {"__bbox": {"result": {"data": {"xdt_api__v1__feed__reels_media": {"reels_media": [
                {"id": "55", "user": {"username": "ana.pz"}, "items": [
                    {"taken_at": 1797299000, "video_versions": [{"url": "https://i/1.mp4", "width": 720}]}]}]}}}}}]]})
        );
        assert_eq!(count_text(&from_page(url, &html).unwrap().items), "1 video");
        // La respuesta de otra persona no sirve.
        assert!(from_page("https://www.instagram.com/stories/luis/1/", &page).is_none());
        let highlight = serde_json::json!({"reels": {"highlight:1790": {"id": "highlight:1790", "title": "Viaje",
            "user": {"username": "ana.pz"}, "items": [{"image_versions2": {"candidates": [{"url": "https://i/h.jpg"}]}}]}}})
        .to_string();
        let post = from_page(
            "https://www.instagram.com/stories/highlights/1790/",
            &highlight,
        )
        .unwrap();
        assert_eq!(post.title.as_deref(), Some("ana.pz - Viaje (historia)"));
    }

    #[test]
    fn extension_comes_from_the_content() {
        assert_eq!(extension(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(extension(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(extension(b"\0\0\0\x18ftypheic"), Some("heic"));
        assert_eq!(extension(b"\0\0\0\x18ftypmp42"), Some("mp4"));
        assert_eq!(extension(b"\0\0\0\x18ftypisom"), Some("mp4"));
        assert_eq!(extension(b"<!DOCTYPE html>"), None);
    }

    #[test]
    fn posts_with_the_same_title_do_not_mix() {
        let dir = std::env::temp_dir().join(format!("vget-fotos-{}", std::process::id()));
        let wanted = dir.join("Fotos");
        assert_eq!(fresh_folder(&wanted), wanted);
        fs::create_dir_all(&wanted).unwrap();
        assert_eq!(fresh_folder(&wanted), wanted, "vacía se aprovecha");
        fs::write(wanted.join("01.jpg"), "x").unwrap();
        assert_eq!(fresh_folder(&wanted), dir.join("Fotos (2)"));
        let _ = fs::remove_dir_all(&dir);
    }
}
