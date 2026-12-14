//! Herramientas que vget necesita (yt-dlp, FFmpeg/FFprobe y Deno).
//!
//! Viven en una carpeta propia de vget, nunca se toman del PATH:
//! - Linux:   ~/.local/share/vget/tools   (respeta $XDG_DATA_HOME)
//! - macOS:   ~/Library/Application Support/vget/tools
//! - Windows: %LOCALAPPDATA%\vget\tools
//!
//! `VGET_TOOLS_DIR` permite usar otra carpeta.
//!
//! Al arrancar se lee lo instalado, se consulta la última versión publicada
//! y, si falta algo o hay una versión nueva, se descarga, se verifica su
//! SHA-256 y se reemplaza. Así nunca se queda una versión antigua.

mod install;
mod sources;

use crate::i18n::{tf, tr};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

pub use install::agent_through;
pub use sources::Platform;

/// Un componente se descarga junto: FFmpeg trae ffmpeg y ffprobe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Component {
    YtDlp,
    Ffmpeg,
    Deno,
}

impl Component {
    pub const ALL: [Component; 3] = [Component::YtDlp, Component::Ffmpeg, Component::Deno];

    /// Clave en installed.json.
    pub fn id(self) -> &'static str {
        match self {
            Component::YtDlp => "yt-dlp",
            Component::Ffmpeg => "ffmpeg",
            Component::Deno => "deno",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Component::YtDlp => "yt-dlp",
            Component::Ffmpeg => "ffmpeg",
            Component::Deno => "deno",
        }
    }

    /// Ejecutables que deja instalados (sin `.exe`).
    pub fn executables(self) -> &'static [&'static str] {
        match self {
            Component::YtDlp => &["yt-dlp"],
            Component::Ffmpeg => &["ffmpeg", "ffprobe"],
            Component::Deno => &["deno"],
        }
    }

    fn version_args(self) -> &'static [&'static str] {
        match self {
            Component::Ffmpeg => &["-version"],
            _ => &["--version"],
        }
    }
}

/// En qué va cada herramienta.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Leyendo lo instalado o consultando la última versión.
    Checking,
    /// Instalada y es la última versión.
    UpToDate,
    Downloading {
        done: u64,
        total: u64,
    },
    Installing,
    /// Instalada, pero no se pudo confirmar que sea la última (sin internet).
    Unverified(String),
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Row {
    pub component: Component,
    /// Versión instalada en la carpeta de vget.
    pub local: Option<String>,
    /// Última versión publicada, cuando ya se conoce.
    pub latest: Option<String>,
    pub state: State,
}

impl Row {
    /// Se puede ejecutar ya: está instalada y no se está reemplazando.
    /// Mientras se consulta si hay versión nueva, se usa la que hay.
    pub fn usable(&self) -> bool {
        self.local.is_some() && !matches!(self.state, State::Downloading { .. } | State::Installing)
    }
}

/// Estado compartido entre el hilo de herramientas y la interfaz.
#[derive(Clone, Debug)]
pub struct Tools {
    pub dir: PathBuf,
    pub rows: Vec<Row>,
    /// Termina cuando ya no queda nada por revisar o descargar.
    pub finished: bool,
}

impl Tools {
    pub fn row(&self, component: Component) -> &Row {
        self.rows
            .iter()
            .find(|row| row.component == component)
            .expect("hay una fila por componente")
    }
}

pub type Shared = Arc<Mutex<Tools>>;

/// Carpeta de herramientas de esta plataforma.
pub fn tools_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("VGET_TOOLS_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    let base = if cfg!(windows) {
        dirs::data_local_dir()
    } else {
        dirs::data_dir()
    };
    base.unwrap_or_else(std::env::temp_dir)
        .join("vget")
        .join("tools")
}

/// Nombre del archivo en esta plataforma, por ejemplo `ffmpeg.exe` en Windows.
pub fn executable_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

/// Ruta de un ejecutable instalado, si existe.
pub fn executable(base: &str) -> Option<PathBuf> {
    if let Some(custom) = crate::settings::get().custom_tool(base) {
        return Some(custom);
    }
    Some(tools_dir().join(executable_name(base))).filter(|path| path.is_file())
}

/// Arranca la revisión en segundo plano y devuelve el estado compartido.
pub fn start() -> Shared {
    let dir = tools_dir();
    let rows = Component::ALL
        .iter()
        .map(|&component| Row {
            component,
            local: None,
            latest: None,
            state: State::Checking,
        })
        .collect();
    let shared = Arc::new(Mutex::new(Tools {
        dir: dir.clone(),
        rows,
        finished: false,
    }));
    let worker = Arc::clone(&shared);
    thread::spawn(move || {
        run(&dir, &mut |component, change| {
            if let Ok(mut tools) = worker.lock() {
                if let Some(row) = tools.rows.iter_mut().find(|r| r.component == component) {
                    change(row);
                }
            }
        });
        if let Ok(mut tools) = worker.lock() {
            tools.finished = true;
        }
    });
    shared
}

/// Cambio que el trabajador aplica a la fila de un componente.
pub type Update<'a> = &'a mut dyn FnMut(Component, &dyn Fn(&mut Row));

/// Revisa, y si hace falta instala, cada componente uno tras otro.
pub fn run(dir: &Path, update: Update) {
    clean_leftovers(dir);
    let platform = Platform::current();
    // Primero lo local, para mostrar versiones al instante.
    for component in Component::ALL {
        let local = local_version(dir, component);
        update(component, &|row| row.local = local.clone());
    }
    let Some(platform) = platform else {
        for component in Component::ALL {
            update(component, &|row| {
                row.state = State::Failed(tf!(
                    "No hay descargas para {0} {1}",
                    0 = std::env::consts::OS,
                    1 = std::env::consts::ARCH
                ))
            });
        }
        return;
    };
    let agent = install::agent();

    for component in Component::ALL {
        let local = local_version(dir, component);
        let release = match sources::latest(&agent, component, platform) {
            Ok(release) => release,
            Err(error) => {
                update(component, &|row| {
                    row.state = if row.local.is_some() {
                        State::Unverified(tf!("Sin conexión: {error}", error = error))
                    } else {
                        State::Failed(error.clone())
                    }
                });
                continue;
            }
        };
        let version = release.version.clone();
        update(component, &|row| row.latest = Some(version.clone()));

        if local.as_deref() == Some(release.version.as_str()) {
            update(component, &|row| row.state = State::UpToDate);
            continue;
        }

        let result = install::install(&agent, dir, component, &release, &mut |progress| {
            update(component, &|row| {
                row.state = match progress {
                    install::Progress::Downloading { done, total } => {
                        State::Downloading { done, total }
                    }
                    install::Progress::Installing => State::Installing,
                }
            });
        });
        match result {
            Ok(()) => {
                let local = local_version(dir, component);
                update(component, &|row| {
                    row.local = local.clone();
                    row.state = if row.local.is_some() {
                        State::UpToDate
                    } else {
                        State::Failed(tr("Se instaló pero no responde").into())
                    };
                });
            }
            Err(error) => update(component, &|row| {
                row.state = if row.local.is_some() {
                    State::Unverified(tf!("No se pudo actualizar: {error}", error = error))
                } else {
                    State::Failed(error.clone())
                }
            }),
        }
    }
}

/// Versión instalada según installed.json, solo si todos sus ejecutables
/// existen y el principal responde a `--version`.
pub fn local_version(dir: &Path, component: Component) -> Option<String> {
    let version = install::recorded_versions(dir).remove(component.id())?;
    let all_present = component
        .executables()
        .iter()
        .all(|exe| dir.join(executable_name(exe)).is_file());
    if !all_present {
        return None;
    }
    let main = dir.join(executable_name(component.executables()[0]));
    let ok = Command::new(main)
        .args(component.version_args())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    ok.then_some(version)
}

/// Borra lo que quedó de una instalación interrumpida.
pub fn clean_leftovers(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(".staging-") {
                let _ = fs::remove_dir_all(entry.path());
            } else if name.starts_with('.') && name.contains(".old-") {
                // Ejecutables viejos que Windows no dejó borrar mientras se usaban.
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}
