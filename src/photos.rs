//! Publicaciones de fotos de TikTok (`/photo/…`) e Instagram (`/p/…`).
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
    is_tiktok(url) || is_site(url, "instagram.com")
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
    } else {
        from_instagram(shortcode(url)?, page)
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
