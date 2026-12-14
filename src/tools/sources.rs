//! Dónde está la última versión de cada herramienta para cada plataforma.
//!
//! No se usa la API de GitHub (tiene límite de consultas). La versión se
//! saca de la redirección de `releases/latest/download/...`, y el SHA-256
//! de los archivos de sumas que publica cada proyecto.
//!
//! - yt-dlp: github.com/yt-dlp/yt-dlp, sumas en `SHA2-256SUMS`.
//! - Deno: github.com/denoland/deno, un `.sha256sum` por archivo.
//! - FFmpeg en Linux y Windows: compilaciones de FFmpeg-Builds (antes BtbN),
//!   rama estable más nueva (`ffmpeg-nX.Y-latest-...-gpl`), sumas en `checksums.sha256`.
//! - FFmpeg en macOS: ffmpeg.martin-riedl.de (firmado y notarizado), un `.sha256` por archivo.

use super::Component;
use crate::i18n::tf;

const YTDLP: &str = "https://github.com/yt-dlp/yt-dlp/releases";
const DENO: &str = "https://github.com/denoland/deno/releases";
const FFMPEG_BUILDS: &str =
    "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest";
const FFMPEG_MACOS: &str = "https://ffmpeg.martin-riedl.de";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    Windows,
    MacOs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    X64,
    Arm64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Platform {
    pub os: Os,
    pub arch: Arch,
}

impl Platform {
    /// La plataforma de esta computadora, si hay descargas para ella.
    pub fn current() -> Option<Self> {
        let os = match std::env::consts::OS {
            "linux" => Os::Linux,
            "windows" => Os::Windows,
            "macos" => Os::MacOs,
            _ => return None,
        };
        let arch = match std::env::consts::ARCH {
            "x86_64" => Arch::X64,
            "aarch64" => Arch::Arm64,
            _ => return None,
        };
        Some(Self { os, arch })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Archive {
    /// El archivo descargado ya es el ejecutable.
    Binary,
    Zip,
    TarXz,
}

/// Un archivo a descargar.
#[derive(Clone, Debug)]
pub struct Artifact {
    pub url: String,
    pub sha256: String,
    pub archive: Archive,
    /// Ejecutable instalado (sin `.exe`) y su ruta dentro del archivo.
    pub entries: Vec<(&'static str, String)>,
}

/// La última versión publicada de un componente.
#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub artifacts: Vec<Artifact>,
}

pub fn latest(
    agent: &ureq::Agent,
    component: Component,
    platform: Platform,
) -> Result<Release, String> {
    match component {
        Component::YtDlp => yt_dlp(agent, platform),
        Component::Deno => deno(agent, platform),
        Component::Ffmpeg if platform.os == Os::MacOs => ffmpeg_macos(agent, platform),
        Component::Ffmpeg => ffmpeg_builds(agent, platform),
    }
}

fn yt_dlp(agent: &ureq::Agent, platform: Platform) -> Result<Release, String> {
    let asset = match (platform.os, platform.arch) {
        (Os::Linux, Arch::X64) => "yt-dlp_linux",
        (Os::Linux, Arch::Arm64) => "yt-dlp_linux_aarch64",
        (Os::Windows, Arch::X64) => "yt-dlp.exe",
        (Os::Windows, Arch::Arm64) => "yt-dlp_arm64.exe",
        // Un solo ejecutable universal para Intel y Apple Silicon.
        (Os::MacOs, _) => "yt-dlp_macos",
    };
    let sums_url = redirect_target(agent, &format!("{YTDLP}/latest/download/SHA2-256SUMS"))?;
    let tag = tag_from_url(&sums_url)?;
    let sums = get_text(agent, &sums_url)?;
    let sha256 = sum_for(&sums, asset)?;
    Ok(Release {
        version: tag.clone(),
        artifacts: vec![Artifact {
            url: format!("{YTDLP}/download/{tag}/{asset}"),
            sha256,
            archive: Archive::Binary,
            entries: vec![("yt-dlp", String::new())],
        }],
    })
}

fn deno(agent: &ureq::Agent, platform: Platform) -> Result<Release, String> {
    let triple = match (platform.os, platform.arch) {
        (Os::Linux, Arch::X64) => "x86_64-unknown-linux-gnu",
        (Os::Linux, Arch::Arm64) => "aarch64-unknown-linux-gnu",
        (Os::Windows, Arch::X64) => "x86_64-pc-windows-msvc",
        (Os::Windows, Arch::Arm64) => "aarch64-pc-windows-msvc",
        (Os::MacOs, Arch::X64) => "x86_64-apple-darwin",
        (Os::MacOs, Arch::Arm64) => "aarch64-apple-darwin",
    };
    let asset = format!("deno-{triple}.zip");
    let sum_url = redirect_target(agent, &format!("{DENO}/latest/download/{asset}.sha256sum"))?;
    let tag = tag_from_url(&sum_url)?;
    // En Windows este archivo es la salida de Get-FileHash, no el formato de sha256sum.
    let sha256 = first_hash(&get_text(agent, &sum_url)?)
        .ok_or_else(|| tf!("No hay SHA-256 en {sum_url}", sum_url = sum_url))?;
    let inside = if platform.os == Os::Windows {
        "deno.exe"
    } else {
        "deno"
    };
    Ok(Release {
        version: tag.trim_start_matches('v').to_string(),
        artifacts: vec![Artifact {
            url: format!("{DENO}/download/{tag}/{asset}"),
            sha256,
            archive: Archive::Zip,
            entries: vec![("deno", inside.to_string())],
        }],
    })
}

/// La rama estable más nueva (nX.Y) de FFmpeg-Builds, versión GPL estática.
fn ffmpeg_builds(agent: &ureq::Agent, platform: Platform) -> Result<Release, String> {
    let (target, ext, archive, exe) = match (platform.os, platform.arch) {
        (Os::Linux, Arch::X64) => ("linux64", ".tar.xz", Archive::TarXz, ""),
        (Os::Linux, Arch::Arm64) => ("linuxarm64", ".tar.xz", Archive::TarXz, ""),
        (Os::Windows, Arch::X64) => ("win64", ".zip", Archive::Zip, ".exe"),
        (Os::Windows, Arch::Arm64) => ("winarm64", ".zip", Archive::Zip, ".exe"),
        (Os::MacOs, _) => unreachable!("macOS usa ffmpeg_macos"),
    };
    let sums_url = format!("{FFMPEG_BUILDS}/checksums.sha256");
    let sums = get_text(agent, &sums_url)?;
    let marker = format!("-latest-{target}-gpl-");
    let (version, name, sha256) = sums
        .lines()
        .filter_map(|line| {
            let (hash, name) = line.split_once(char::is_whitespace)?;
            let name = name.trim().trim_start_matches('*');
            let version = name.strip_prefix("ffmpeg-n")?.split_once("-latest-")?.0;
            let wanted = name.contains(&marker) && !name.contains("shared") && name.ends_with(ext);
            wanted.then(|| (version.to_string(), name.to_string(), hash.to_lowercase()))
        })
        .max_by_key(|(version, _, _)| version_key(version))
        .ok_or_else(|| {
            tf!(
                "No hay FFmpeg estable para {target} en {sums_url}",
                target = target,
                sums_url = sums_url
            )
        })?;
    let folder = name.trim_end_matches(ext);
    Ok(Release {
        version,
        artifacts: vec![Artifact {
            url: format!("{FFMPEG_BUILDS}/{name}"),
            sha256,
            archive,
            entries: vec![
                ("ffmpeg", format!("{folder}/bin/ffmpeg{exe}")),
                ("ffprobe", format!("{folder}/bin/ffprobe{exe}")),
            ],
        }],
    })
}

/// En macOS ffmpeg y ffprobe vienen en dos zip separados.
fn ffmpeg_macos(agent: &ureq::Agent, platform: Platform) -> Result<Release, String> {
    let arch = match platform.arch {
        Arch::X64 => "amd64",
        Arch::Arm64 => "arm64",
    };
    // Redirige a /download/macos/<arch>/<marca de tiempo>_<versión>/ffmpeg.zip
    let ffmpeg_url = redirect_target(
        agent,
        &format!("{FFMPEG_MACOS}/redirect/latest/macos/{arch}/release/ffmpeg.zip"),
    )?;
    let folder = ffmpeg_url
        .rsplit_once('/')
        .map(|(folder, _)| folder.to_string())
        .ok_or_else(|| tf!("Enlace inesperado: {ffmpeg_url}", ffmpeg_url = ffmpeg_url))?;
    let version = folder
        .rsplit('/')
        .next()
        .and_then(|last| last.split_once('_'))
        .map(|(_, version)| version.to_string())
        .ok_or_else(|| {
            tf!(
                "No se encontró la versión en {ffmpeg_url}",
                ffmpeg_url = ffmpeg_url
            )
        })?;
    let mut artifacts = Vec::new();
    for tool in ["ffmpeg", "ffprobe"] {
        let url = format!("{folder}/{tool}.zip");
        let sha256 = first_hash(&get_text(agent, &format!("{url}.sha256"))?)
            .ok_or_else(|| tf!("No hay SHA-256 para {url}", url = url))?;
        artifacts.push(Artifact {
            url,
            sha256,
            archive: Archive::Zip,
            entries: vec![(tool, tool.to_string())],
        });
    }
    Ok(Release { version, artifacts })
}

/// Pide una URL sin seguir la redirección y devuelve a dónde apunta.
fn redirect_target(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let response = agent
        .get(url)
        .config()
        .max_redirects(0)
        .build()
        .call()
        .map_err(|error| short_error(url, error))?;
    if !response.status().is_redirection() {
        return Err(tf!("{url} respondió {0}", url = url, 0 = response.status()));
    }
    let location = response
        .headers()
        .get("location")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| tf!("{url} no indicó a dónde redirige", url = url))?;
    Ok(absolute(url, location))
}

fn absolute(base: &str, location: &str) -> String {
    if location.starts_with("http://") || location.starts_with("https://") {
        location.to_string()
    } else if let Some(path) = location.strip_prefix('/') {
        let origin = base.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
        format!("{origin}/{path}")
    } else {
        let folder = base.rsplit_once('/').map_or(base, |(folder, _)| folder);
        format!("{folder}/{location}")
    }
}

fn get_text(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| short_error(url, error))?;
    if !response.status().is_success() {
        return Err(tf!("{url} respondió {0}", url = url, 0 = response.status()));
    }
    response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()
        .map_err(|error| short_error(url, error))
}

fn short_error(url: &str, error: ureq::Error) -> String {
    let host = url.split('/').nth(2).unwrap_or(url);
    format!("{host}: {error}")
}

/// `.../download/<tag>/<archivo>` → `<tag>`
fn tag_from_url(url: &str) -> Result<String, String> {
    url.split("/download/")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .ok_or_else(|| tf!("No se encontró la versión en {url}", url = url))
}

/// Busca el hash de `name` en un archivo con líneas `<hash>  <nombre>`.
fn sum_for(sums: &str, name: &str) -> Result<String, String> {
    sums.lines()
        .filter_map(|line| line.split_once(char::is_whitespace))
        .find(|(_, file)| file.trim().trim_start_matches('*') == name)
        .map(|(hash, _)| hash.to_lowercase())
        .ok_or_else(|| tf!("{name} no aparece en la lista de sumas", name = name))
}

/// El primer SHA-256 (64 caracteres hexadecimales) que aparezca en el texto.
fn first_hash(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_ascii_hexdigit())
        .find(|word| word.len() == 64)
        .map(str::to_lowercase)
}

/// "9.1" → [9, 1], para comparar ramas como números.
fn version_key(version: &str) -> Vec<u32> {
    version
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tag_from_release_url() {
        let url = "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/SHA2-256SUMS";
        assert_eq!(tag_from_url(url).unwrap(), "2026.12.12");
    }

    #[test]
    fn finds_hash_in_any_format() {
        let windows = "Algorithm : SHA256\nHash      : EFDEB5D780FABA02B4AF2DDDAAAE6B360C188F97F0E43774DF56E0240B7AEADE\nPath : C:\\a\\deno.zip";
        assert_eq!(
            first_hash(windows).unwrap(),
            "efdeb5d780faba02b4af2dddaaae6b360c188f97f0e43774df56e0240b7aeade"
        );
    }

    #[test]
    fn picks_newest_stable_ffmpeg_branch() {
        let a = "a".repeat(64);
        let sums = format!(
            "{a}  ffmpeg-master-latest-linux64-gpl.tar.xz\n\
             {a}  ffmpeg-n8.1-latest-linux64-gpl-8.1.tar.xz\n\
             {a}  ffmpeg-n9.1-latest-linux64-gpl-shared-9.1.tar.xz\n\
             {a}  ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz\n\
             {a}  ffmpeg-n10.0-latest-linux64-lgpl-10.0.tar.xz\n"
        );
        let best = sums
            .lines()
            .filter_map(|l| {
                let (_, name) = l.split_once(char::is_whitespace)?;
                let name = name.trim();
                let v = name.strip_prefix("ffmpeg-n")?.split_once("-latest-")?.0;
                (name.contains("-latest-linux64-gpl-") && !name.contains("shared"))
                    .then(|| v.to_string())
            })
            .max_by_key(|v| version_key(v))
            .unwrap();
        assert_eq!(best, "9.1");
    }

    #[test]
    fn resolves_relative_redirects() {
        assert_eq!(
            absolute(
                "https://a.com/redirect/latest/x.zip",
                "/download/1_8.1/x.zip"
            ),
            "https://a.com/download/1_8.1/x.zip"
        );
    }
}
