//! Procesos hijos (yt-dlp y el ffmpeg que este lanza) y abrir archivos.

use crate::i18n::{tf, tr};
use std::path::Path;
use std::process::{Command, Stdio};

/// Prepara un comando para correr en segundo plano: sin ventana en Windows y,
/// en Unix, en su propio grupo, para poder cerrar yt-dlp junto con su ffmpeg.
pub fn background(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
}

/// Cierra el proceso y todo lo que haya lanzado.
pub fn kill_tree(pid: u32) {
    #[cfg(unix)]
    {
        // El grupo tiene el mismo número que el proceso (ver `background`).
        unsafe {
            libc::kill(-(pid as i32), libc::SIGTERM);
        }
    }
    #[cfg(windows)]
    {
        let mut command = Command::new("taskkill");
        command
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        background(&mut command);
        let _ = command.status();
    }
}

/// Abre una página en el navegador.
pub fn open_url(url: &str) -> Result<(), String> {
    let mut command = if cfg!(windows) {
        // "start" es de cmd; el primer argumento entre comillas es el título.
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    background(&mut command);
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| tf!("No se pudo abrir: {e}", e = e))
}

/// Abre un archivo o carpeta con la aplicación del sistema.
pub fn open(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(tr("Ya no existe").into());
    }
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| tf!("No se pudo abrir: {e}", e = e))
}
