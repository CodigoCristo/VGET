//! Avisa si hay una versión nueva de vget en GitHub y baja la de esta
//! plataforma (con su SHA-256 revisado) a la carpeta de Descargas.

use crate::i18n::{tf, tr};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

const LATEST: &str = "https://api.github.com/repos/CodigoCristo/VGET/releases/latest";

/// El archivo de cada plataforma en las versiones de GitHub (ver build.yml).
fn asset_name() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "vget-linux-x64.tar.gz",
        ("linux", "aarch64") => "vget-linux-arm64.tar.gz",
        ("windows", "x86_64") => "vget-windows-x64.exe",
        ("windows", "aarch64") => "vget-windows-arm64.exe",
        ("macos", _) => "vget-macos-universal.tar.gz",
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// Sin la "v": `0.5.0`.
    pub version: String,
    /// La página de la versión, por si no hay archivo para esta plataforma.
    pub page: String,
    pub asset: Option<Asset>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    /// Revisando, o ya al día.
    #[default]
    Quiet,
    Available(Release),
    Downloading {
        version: String,
        percent: Option<u8>,
    },
    /// Se guardó aquí.
    Saved {
        version: String,
        path: PathBuf,
    },
    Failed(String),
}

pub type Shared = Arc<Mutex<State>>;

/// Revisa en segundo plano; sin internet o sin respuesta, no avisa nada.
pub fn start() -> Shared {
    let shared = Shared::default();
    let slot = Arc::clone(&shared);
    thread::spawn(move || {
        if let Some(release) = latest() {
            if newer(&release.version, env!("CARGO_PKG_VERSION")) {
                set(&slot, State::Available(release));
            }
        }
    });
    shared
}

pub fn get(shared: &Shared) -> State {
    shared.lock().map(|s| s.clone()).unwrap_or_default()
}

fn set(shared: &Shared, state: State) {
    if let Ok(mut slot) = shared.lock() {
        *slot = state;
    }
}

fn agent() -> ureq::Agent {
    crate::tools::agent_through(&crate::settings::get().proxy)
}

fn latest() -> Option<Release> {
    let mut response = agent()
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .call()
        .ok()?;
    let text = response.body_mut().read_to_string().ok()?;
    parse(&text, asset_name())
}

fn parse(text: &str, wanted: Option<&str>) -> Option<Release> {
    let json: serde_json::Value = serde_json::from_str(text).ok()?;
    let version = json["tag_name"]
        .as_str()?
        .trim_start_matches('v')
        .to_string();
    let page = json["html_url"].as_str().unwrap_or_default().to_string();
    let asset = wanted.and_then(|wanted| {
        json["assets"]
            .as_array()?
            .iter()
            .find(|a| a["name"].as_str() == Some(wanted))
            .and_then(|a| {
                Some(Asset {
                    name: wanted.to_string(),
                    url: a["browser_download_url"].as_str()?.to_string(),
                    sha256: a["digest"]
                        .as_str()
                        .and_then(|d| d.strip_prefix("sha256:"))
                        .map(str::to_ascii_lowercase),
                })
            })
    });
    Some(Release {
        version,
        page,
        asset,
    })
}

/// `0.10.0` es más nueva que `0.9.3`.
fn newer(candidate: &str, current: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.split(['.', '-', '+'])
            .take(3)
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    };
    parts(candidate) > parts(current)
}

/// Baja la versión nueva en segundo plano. Sin archivo para esta plataforma,
/// abre la página de la versión.
pub fn download(shared: &Shared) {
    let State::Available(release) = get(shared) else {
        return;
    };
    let Some(asset) = release.asset.clone() else {
        let _ = crate::process::open_url(&release.page);
        return;
    };
    set(
        shared,
        State::Downloading {
            version: release.version.clone(),
            percent: None,
        },
    );
    let slot = Arc::clone(shared);
    thread::spawn(move || {
        let state = match fetch(&slot, &release.version, &asset) {
            Ok(path) => State::Saved {
                version: release.version,
                path,
            },
            Err(error) => State::Failed(error),
        };
        set(&slot, state);
    });
}

fn fetch(shared: &Shared, version: &str, asset: &Asset) -> Result<PathBuf, String> {
    let folder = dirs::download_dir()
        .or_else(dirs::home_dir)
        .ok_or(tr("No se encontró la carpeta de Descargas"))?;
    // vget-windows-x64.exe → vget-0.5.0-windows-x64.exe
    let name = asset.name.replacen("vget-", &format!("vget-{version}-"), 1);
    let path = folder.join(name);
    let part = path.with_extension("part");

    let mut response = agent()
        .get(&asset.url)
        .call()
        .map_err(|e| tf!("No se pudo descargar: {e}", e = e))?;
    let total: Option<u64> = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut done = 0_u64;
    let result = loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => break Ok(()),
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => break Err(tf!("Se cortó la descarga: {e}", e = e)),
        };
        hasher.update(&buffer[..read]);
        if let Err(e) = file.write_all(&buffer[..read]) {
            break Err(e.to_string());
        }
        done += read as u64;
        if let Some(total) = total.filter(|t| *t > 0) {
            set(
                shared,
                State::Downloading {
                    version: version.into(),
                    percent: Some((done * 100 / total).min(100) as u8),
                },
            );
        }
    };
    drop(file);
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let result = result.and_then(|()| match &asset.sha256 {
        Some(expected) if *expected != actual => {
            Err(tr("El archivo llegó dañado (el SHA-256 no coincide). No se guardó.").into())
        }
        _ => Ok(()),
    });
    if let Err(error) = result {
        let _ = std::fs::remove_file(&part);
        return Err(error);
    }
    std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Lo que se ve en la esquina, junto al número de versión.
pub fn notice(state: &State) -> Option<String> {
    Some(match state {
        State::Quiet => return None,
        State::Available(release) => tf!(
            "Nueva versión v{version}: pulsa U para descargarla",
            version = release.version
        ),
        State::Downloading {
            version,
            percent: Some(p),
        } => tf!("Descargando v{version}… {p} %", version = version, p = p),
        State::Downloading { version, .. } => {
            tf!("Descargando v{version}…", version = version)
        }
        State::Saved { version, path } => tf!(
            "v{version} guardada en {path}. Pulsa U para abrir la carpeta",
            version = version,
            path = crate::form::home_short(path)
        ),
        State::Failed(error) => tf!("No se pudo bajar la versión nueva: {error}", error = error),
    })
}

/// U en la pantalla de inicio.
pub fn act(shared: &Shared) {
    match get(shared) {
        State::Available(_) => download(shared),
        State::Saved { path, .. } => {
            if let Some(folder) = path.parent() {
                let _ = crate::process::open(folder);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.5.0", "0.4.2"));
        assert!(newer("0.10.0", "0.9.3"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("0.4.2", "0.4.2"));
        assert!(!newer("0.4.1", "0.4.2"));
    }

    #[test]
    fn release_from_github() {
        let text = r#"{"tag_name":"v0.5.0","html_url":"https://github.com/CodigoCristo/VGET/releases/tag/v0.5.0",
            "assets":[{"name":"vget-linux-x64.tar.gz","digest":"sha256:ABC","browser_download_url":"https://x/vget-linux-x64.tar.gz"},
                      {"name":"vget-windows-x64.exe","browser_download_url":"https://x/vget-windows-x64.exe"}]}"#;
        let release = parse(text, Some("vget-linux-x64.tar.gz")).unwrap();
        assert_eq!(release.version, "0.5.0");
        let asset = release.asset.unwrap();
        assert_eq!(asset.url, "https://x/vget-linux-x64.tar.gz");
        assert_eq!(asset.sha256.as_deref(), Some("abc"));
        let windows = parse(text, Some("vget-windows-x64.exe")).unwrap();
        assert_eq!(windows.asset.unwrap().sha256, None);
        // macOS en pausa: sin archivo, se abre la página.
        assert_eq!(
            parse(text, Some("vget-macos-universal.tar.gz"))
                .unwrap()
                .asset,
            None
        );
    }

    #[test]
    fn every_platform_has_a_file() {
        assert!(asset_name().is_some());
    }
}
