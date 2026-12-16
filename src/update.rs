//! Actualiza vget solo: al abrir revisa GitHub y, si hay una versión nueva,
//! pregunta. Con "Sí" baja el archivo de esta plataforma, revisa su SHA-256,
//! reemplaza el ejecutable y lo vuelve a abrir.
//!
//! - Linux y macOS: el nuevo se escribe junto al actual y lo reemplaza con un
//!   `rename` atómico (el programa abierto sigue con el viejo hasta salir);
//!   luego `exec` abre el nuevo en la misma terminal. Si la carpeta es del
//!   sistema (`/usr/local/bin`), se instala con `sudo` fuera de la interfaz.
//! - Windows: un .exe abierto no se puede borrar pero sí renombrar. El viejo se
//!   aparta (`.vget.exe.old-…`, se borra en el próximo arranque), el nuevo toma
//!   su lugar y se abre en la misma consola; este espera a que termine.

use crate::i18n::{tf, tr};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

const LATEST: &str = "https://api.github.com/repos/CodigoCristo/VGET/releases/latest";

/// Lo más que puede pesar el ejecutable bajado: evita llenar el disco.
const MAX_BYTES: u64 = 200 * 1024 * 1024;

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

/// La versión de este ejecutable. En pruebas (compilación de desarrollo) se
/// puede fingir otra con `VGET_PRETEND_VERSION`.
pub fn current() -> String {
    if cfg!(debug_assertions) {
        if let Ok(version) = std::env::var("VGET_PRETEND_VERSION") {
            return version;
        }
    }
    env!("CARGO_PKG_VERSION").to_string()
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

/// El ejecutable nuevo, listo para ponerlo en lugar del actual.
#[derive(Clone, Debug, PartialEq)]
pub struct Ready {
    pub version: String,
    pub staged: PathBuf,
    pub target: PathBuf,
    /// La carpeta del ejecutable no es del usuario: hace falta `sudo`.
    pub elevated: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    /// Revisando, al día o sin internet.
    #[default]
    Quiet,
    /// Hay una nueva: se pregunta.
    Available(Release),
    /// Dijo que no (hasta la próxima vez que abra vget).
    Declined,
    Downloading {
        version: String,
        percent: Option<u8>,
    },
    /// Bajado y revisado: vget se cierra para instalarlo.
    Ready(Ready),
    Failed {
        version: String,
        error: String,
    },
}

#[derive(Clone, Default)]
pub struct Shared {
    state: Arc<Mutex<State>>,
    cancel: Arc<AtomicBool>,
}

/// Revisa en segundo plano; sin internet o sin respuesta, no dice nada.
pub fn start() -> Shared {
    remove_leftovers();
    let shared = Shared::default();
    let slot = shared.clone();
    thread::spawn(move || {
        if let Some(release) = latest() {
            if newer(&release.version, &current()) {
                slot.set(State::Available(release));
            }
        }
    });
    shared
}

impl Shared {
    pub fn get(&self) -> State {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn set(&self, state: State) {
        if let Ok(mut slot) = self.state.lock() {
            *slot = state;
        }
    }

    /// "Sí": baja e instala en segundo plano. Sin archivo para esta
    /// plataforma, abre la página de la versión.
    pub fn accept(&self) {
        let State::Available(release) = self.get() else {
            return;
        };
        let Some(asset) = release.asset.clone() else {
            let _ = crate::process::open_url(&release.page);
            self.set(State::Declined);
            return;
        };
        self.cancel.store(false, Ordering::Relaxed);
        self.set(State::Downloading {
            version: release.version.clone(),
            percent: None,
        });
        let slot = self.clone();
        thread::spawn(move || {
            let state = match prepare(&slot, &release.version, &asset) {
                Ok(ready) => State::Ready(ready),
                Err(_) if slot.cancel.load(Ordering::Relaxed) => State::Declined,
                Err(error) => State::Failed {
                    version: release.version,
                    error,
                },
            };
            slot.set(state);
        });
    }

    /// "No", o Esc mientras baja.
    pub fn decline(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        if !matches!(self.get(), State::Downloading { .. }) {
            self.set(State::Declined);
        }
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

/// Este ejecutable, sin enlaces simbólicos (se reemplaza el archivo real).
fn this_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(fs::canonicalize(&exe).unwrap_or(exe))
}

/// Carpeta de trabajo: junto al ejecutable si se puede escribir ahí (así el
/// reemplazo es un `rename` en el mismo disco); si no, la temporal.
fn staging(target: &Path) -> (PathBuf, bool) {
    let stamp = std::process::id();
    if let Some(dir) = target.parent() {
        let here = dir.join(format!(".vget-update-{stamp}"));
        if fs::create_dir_all(&here).is_ok() {
            return (here, false);
        }
    }
    let temp = std::env::temp_dir().join(format!("vget-update-{stamp}"));
    let _ = fs::create_dir_all(&temp);
    (temp, true)
}

/// Baja, revisa y deja el ejecutable nuevo listo para ponerlo.
fn prepare(shared: &Shared, version: &str, asset: &Asset) -> Result<Ready, String> {
    let target = this_exe()?;
    let (dir, elevated) = staging(&target);
    if elevated && cfg!(windows) {
        let _ = fs::remove_dir_all(&dir);
        return Err(tf!(
            "No se puede escribir en {0}. Mueve vget a una carpeta tuya y vuelve a intentarlo.",
            0 = target.parent().unwrap_or(&target).display()
        ));
    }
    let result = (|| {
        let download = dir.join(&asset.name);
        fetch(shared, version, asset, &download)?;
        let staged = dir.join(crate::tools::executable_name("vget-new"));
        if asset.name.ends_with(".tar.gz") {
            extract(&download, &staged)?;
            let _ = fs::remove_file(&download);
        } else {
            fs::rename(&download, &staged).map_err(|e| e.to_string())?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))
                .map_err(|e| e.to_string())?;
        }
        Ok(Ready {
            version: version.to_string(),
            staged,
            target: target.clone(),
            elevated,
        })
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    result
}

fn fetch(shared: &Shared, version: &str, asset: &Asset, path: &Path) -> Result<(), String> {
    let mut response = agent()
        .get(&asset.url)
        .call()
        .map_err(|e| tf!("No se pudo descargar: {e}", e = e))?;
    let total: Option<u64> = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    let mut reader = response.body_mut().with_config().limit(MAX_BYTES).reader();
    let mut file = fs::File::create(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut done = 0_u64;
    loop {
        if shared.cancel.load(Ordering::Relaxed) {
            return Err(tr("Cancelado").into());
        }
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(tf!("Se cortó la descarga: {e}", e = e)),
        };
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read]).map_err(|e| e.to_string())?;
        done += read as u64;
        if let Some(total) = total.filter(|t| *t > 0) {
            shared.set(State::Downloading {
                version: version.into(),
                percent: Some((done * 100 / total).min(100) as u8),
            });
        }
    }
    file.sync_all().map_err(|e| e.to_string())?;
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    match &asset.sha256 {
        Some(expected) if *expected != actual => {
            Err(tr("El archivo llegó dañado (el SHA-256 no coincide). No se instaló nada.").into())
        }
        _ => Ok(()),
    }
}

/// Saca el ejecutable `vget` del .tar.gz; las rutas del archivo nunca deciden
/// dónde se escribe.
fn extract(archive: &Path, destination: &Path) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let name = entry
            .path()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        if name.as_deref() == Some("vget") && entry.header().entry_type().is_file() {
            let mut out = fs::File::create(destination).map_err(|e| e.to_string())?;
            std::io::copy(&mut (&mut entry).take(MAX_BYTES), &mut out)
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
    }
    Err(tr("El archivo de la versión nueva no trae vget").into())
}

/// Ya fuera de la interfaz: pone el nuevo en lugar del viejo y lo abre. Solo
/// vuelve si algo falló (y entonces sigue el viejo, intacto).
pub fn install_and_restart(ready: &Ready) -> Result<(), String> {
    let dir = ready.staged.parent().map(Path::to_path_buf);
    let result = install(ready);
    if let Some(dir) = &dir {
        let _ = fs::remove_dir_all(dir);
    }
    result?;
    println!(
        "{}",
        tf!("vget se actualizó a v{0}. Abriendo…", 0 = ready.version)
    );
    restart(&ready.target)
}

#[cfg(unix)]
fn install(ready: &Ready) -> Result<(), String> {
    if !ready.elevated {
        return fs::rename(&ready.staged, &ready.target).map_err(|e| e.to_string());
    }
    println!(
        "{}",
        tf!(
            "Para instalar vget v{0} en {1} hace falta permiso de administrador.",
            0 = ready.version,
            1 = ready.target.parent().unwrap_or(&ready.target).display()
        )
    );
    let status = std::process::Command::new("sudo")
        .args(["install", "-m", "755"])
        .arg(&ready.staged)
        .arg(&ready.target)
        .status()
        .map_err(|e| tf!("No se pudo usar sudo: {e}", e = e))?;
    if status.success() {
        Ok(())
    } else {
        Err(tr("No se instaló: sudo no dio permiso.").into())
    }
}

#[cfg(windows)]
fn install(ready: &Ready) -> Result<(), String> {
    let name = ready
        .target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "vget.exe".into());
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let old = ready.target.with_file_name(format!(".{name}.old-{stamp}"));
    fs::rename(&ready.target, &old).map_err(|e| e.to_string())?;
    if let Err(error) = fs::rename(&ready.staged, &ready.target) {
        // Vuelve el anterior.
        let _ = fs::rename(&old, &ready.target);
        return Err(error.to_string());
    }
    Ok(())
}

#[cfg(unix)]
fn restart(exe: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    // `exec` solo vuelve si falló.
    let error = std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .exec();
    Err(error.to_string())
}

#[cfg(windows)]
fn restart(exe: &Path) -> Result<(), String> {
    let status = std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .status()
        .map_err(|e| e.to_string())?;
    std::process::exit(status.code().unwrap_or(0));
}

/// Restos de una actualización anterior: el .exe viejo que Windows no dejó
/// borrar y carpetas de trabajo de una descarga cortada.
fn remove_leftovers() {
    let Some(dir) = this_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    else {
        return;
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(".vget-update-") {
            let _ = fs::remove_dir_all(entry.path());
        } else if name.starts_with(".vget") && name.contains(".old-") {
            let _ = fs::remove_file(entry.path());
        }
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

    #[test]
    fn takes_only_vget_from_the_archive() {
        let dir = std::env::temp_dir().join(format!("vget-prueba-tar-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("a.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(
                fs::File::create(&archive).unwrap(),
                flate2::Compression::fast(),
            );
            let mut tar = tar::Builder::new(gz);
            for (name, data) in [("otra/carpeta/otro", &b"no"[..]), ("vget", &b"nuevo"[..])] {
                let mut header = tar::Header::new_gnu();
                header.set_size(data.len() as u64);
                header.set_mode(0o755);
                header.set_cksum();
                tar.append_data(&mut header, name, data).unwrap();
            }
            tar.into_inner().unwrap().finish().unwrap();
        }
        let out = dir.join("vget-new");
        extract(&archive, &out).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"nuevo");
        let _ = fs::remove_dir_all(&dir);
    }
}
