//! Descarga, verifica e instala un componente.
//!
//! Todo se baja a una carpeta temporal dentro de la de herramientas. Solo si
//! el SHA-256 coincide y se extrajo todo, los ejecutables reemplazan a los
//! anteriores. Si algo falla, no queda nada a medias.

use crate::i18n::tf;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::sources::{Archive, Artifact, Release};
use super::{executable_name, Component};

const INSTALLED_FILE: &str = "installed.json";
const PROGRESS_EVERY: Duration = Duration::from_millis(120);

pub enum Progress {
    Downloading { done: u64, total: u64 },
    Installing,
}

pub fn agent() -> ureq::Agent {
    agent_through("")
}

/// Con el proxy de Ajustes; vacío o inválido, el del sistema si hay.
pub fn agent_through(proxy: &str) -> ureq::Agent {
    let proxy = ureq::Proxy::new(proxy.trim())
        .ok()
        .or_else(ureq::Proxy::try_from_env);
    ureq::Agent::config_builder()
        .proxy(proxy)
        .user_agent(concat!("vget/", env!("CARGO_PKG_VERSION")))
        // Certificados del sistema: funciona también detrás de proxies de empresa.
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(30 * 60)))
        .build()
        .new_agent()
}

/// Versión registrada de cada componente.
pub fn recorded_versions(dir: &Path) -> BTreeMap<String, String> {
    fs::read(dir.join(INSTALLED_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn install(
    agent: &ureq::Agent,
    dir: &Path,
    component: Component,
    release: &Release,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|e| tf!("No se pudo crear {0}: {e}", 0 = dir.display(), e = e))?;
    super::clean_leftovers(dir);
    let staging = Staging::new(dir)?;

    // El progreso cuenta todos los archivos del componente (en macOS son dos).
    let total: u64 = release
        .artifacts
        .iter()
        .map(|artifact| content_length(agent, &artifact.url).unwrap_or(0))
        .sum();
    let mut before = 0;
    for (index, artifact) in release.artifacts.iter().enumerate() {
        let file = staging.path.join(format!("download-{index}"));
        let size = download(agent, artifact, &file, &mut |done| {
            progress(Progress::Downloading {
                done: before + done,
                total: total.max(before + done),
            })
        })?;
        before += size;
        progress(Progress::Installing);
        extract(artifact, &file, &staging.path)?;
        let _ = fs::remove_file(&file);
    }

    for exe in component.executables() {
        let name = executable_name(exe);
        let staged = staging.path.join(&name);
        make_executable(&staged)?;
        replace(&staged, &dir.join(&name))?;
    }
    record(dir, component, &release.version)
}

fn content_length(agent: &ureq::Agent, url: &str) -> Option<u64> {
    let response = agent.head(url).call().ok()?;
    response
        .headers()
        .get("content-length")?
        .to_str()
        .ok()?
        .parse()
        .ok()
}

/// Descarga calculando el SHA-256 mientras llegan los datos.
fn download(
    agent: &ureq::Agent,
    artifact: &Artifact,
    destination: &Path,
    progress: &mut dyn FnMut(u64),
) -> Result<u64, String> {
    let mut response = agent
        .get(&artifact.url)
        .call()
        .map_err(|e| format!("{}: {e}", artifact.url))?;
    let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
    let mut file = File::create(destination).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut done = 0_u64;
    let mut last = Instant::now() - PROGRESS_EVERY;
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(tf!("Se cortó la descarga: {e}", e = e)),
        };
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read]).map_err(|e| e.to_string())?;
        done += read as u64;
        if last.elapsed() >= PROGRESS_EVERY {
            last = Instant::now();
            progress(done);
        }
    }
    file.sync_all().map_err(|e| e.to_string())?;
    progress(done);

    let actual: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual != artifact.sha256 {
        return Err(tf!(
            "El SHA-256 no coincide en {0}. No se instaló nada.",
            0 = artifact.url.rsplit('/').next().unwrap_or(&artifact.url)
        ));
    }
    Ok(done)
}

/// Saca solo los ejecutables indicados; las rutas del archivo nunca deciden
/// dónde se escribe.
fn extract(artifact: &Artifact, archive: &Path, staging: &Path) -> Result<(), String> {
    match artifact.archive {
        Archive::Binary => {
            let (tool, _) = &artifact.entries[0];
            fs::rename(archive, staging.join(executable_name(tool))).map_err(|e| e.to_string())
        }
        Archive::Zip => {
            let file = File::open(archive).map_err(|e| e.to_string())?;
            let mut zip = zip::ZipArchive::new(file).map_err(|e| tf!("Zip dañado: {e}", e = e))?;
            for (tool, inside) in &artifact.entries {
                let mut source = zip
                    .by_name(inside)
                    .map_err(|_| tf!("Falta {inside} dentro del zip", inside = inside))?;
                let mut output =
                    File::create(staging.join(executable_name(tool))).map_err(|e| e.to_string())?;
                io::copy(&mut source, &mut output).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        Archive::TarXz => {
            let file = File::open(archive).map_err(|e| e.to_string())?;
            let mut tar = tar::Archive::new(liblzma::read::XzDecoder::new(file));
            let mut pending: Vec<_> = artifact.entries.iter().collect();
            for entry in tar
                .entries()
                .map_err(|e| tf!("tar.xz dañado: {e}", e = e))?
            {
                let mut entry = entry.map_err(|e| tf!("tar.xz dañado: {e}", e = e))?;
                let path = entry
                    .path()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .into_owned();
                if let Some(index) = pending.iter().position(|(_, inside)| *inside == path) {
                    let (tool, _) = pending.remove(index);
                    let mut output = File::create(staging.join(executable_name(tool)))
                        .map_err(|e| e.to_string())?;
                    io::copy(&mut entry, &mut output).map_err(|e| e.to_string())?;
                    if pending.is_empty() {
                        break;
                    }
                }
            }
            match pending.first() {
                Some((_, inside)) => Err(tf!("Falta {inside} dentro del tar.xz", inside = inside)),
                None => Ok(()),
            }
        }
    }
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

fn replace(staged: &Path, target: &Path) -> Result<(), String> {
    // En Windows rename no pisa un archivo existente, y un .exe que se está
    // usando (una descarga en curso) no se puede borrar, pero sí renombrar:
    // el viejo se aparta y se borra cuando quede libre (ver `clean_leftovers`).
    let mut set_aside = None;
    if cfg!(windows) && target.exists() {
        let name = target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default();
        let old = target.with_file_name(format!(".{name}.old-{stamp}"));
        fs::rename(target, &old).map_err(|e| {
            tf!(
                "No se pudo reemplazar {0}: {e}",
                0 = target.display(),
                e = e
            )
        })?;
        set_aside = Some(old);
    }
    if let Err(error) = fs::rename(staged, target) {
        // Si no se pudo poner el nuevo, vuelve el anterior.
        if let Some(old) = &set_aside {
            let _ = fs::rename(old, target);
        }
        return Err(tf!(
            "No se pudo instalar {0}: {error}",
            0 = target.display(),
            error = error
        ));
    }
    if let Some(old) = set_aside {
        let _ = fs::remove_file(old);
    }
    Ok(())
}

fn record(dir: &Path, component: Component, version: &str) -> Result<(), String> {
    let mut versions = recorded_versions(dir);
    versions.insert(component.id().to_string(), version.to_string());
    let json = serde_json::to_vec_pretty(&versions).map_err(|e| e.to_string())?;
    let temp = dir.join(format!("{INSTALLED_FILE}.tmp"));
    fs::write(&temp, json).map_err(|e| e.to_string())?;
    replace(&temp, &dir.join(INSTALLED_FILE))
}

/// Carpeta temporal que se borra sola al terminar, salga bien o mal.
struct Staging {
    path: PathBuf,
}

impl Staging {
    fn new(dir: &Path) -> Result<Self, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = dir.join(format!(".staging-{}-{stamp}", std::process::id()));
        fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        Ok(Self { path })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
