//! Carpetas que escribe el usuario, según el sistema.
//!
//! Se puede escribir solo el nombre ("Videos", "Imágenes/Viaje"): cuelga de la
//! carpeta personal, no de donde se abrió vget. Los nombres conocidos se le
//! preguntan al sistema, porque el que se ve no siempre es el del disco: en
//! Windows en español "Imágenes" es `C:\Users\…\Pictures` (o está en OneDrive).

use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Known {
    Downloads,
    Videos,
    Pictures,
    Music,
    Documents,
    Desktop,
}

/// Nombres en minúsculas y sin tildes, en los idiomas de vget: son los que
/// muestra el explorador de archivos, aunque en el disco se llamen de otra forma.
const NAMES: [(&str, Known); 29] = [
    ("descargas", Known::Downloads),
    ("downloads", Known::Downloads),
    ("videos", Known::Videos),
    ("movies", Known::Videos),
    ("peliculas", Known::Videos),
    ("imagenes", Known::Pictures),
    ("pictures", Known::Pictures),
    ("fotos", Known::Pictures),
    ("musica", Known::Music),
    ("music", Known::Music),
    ("documentos", Known::Documents),
    ("documents", Known::Documents),
    ("escritorio", Known::Desktop),
    ("desktop", Known::Desktop),
    // Portugués
    ("transferencias", Known::Downloads),
    ("imagens", Known::Pictures),
    ("musicas", Known::Music),
    ("area de trabalho", Known::Desktop),
    ("ambiente de trabalho", Known::Desktop),
    // Francés
    ("telechargements", Known::Downloads),
    ("images", Known::Pictures),
    ("photos", Known::Pictures),
    ("musique", Known::Music),
    ("bureau", Known::Desktop),
    // Alemán
    ("bilder", Known::Pictures),
    ("filme", Known::Videos),
    ("musik", Known::Music),
    ("dokumente", Known::Documents),
    ("schreibtisch", Known::Desktop),
];

/// "Imágenes" → "imagenes"
fn fold(name: &str) -> String {
    name.to_lowercase()
        .chars()
        // Tildes sueltas: macOS separa la letra de su tilde.
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'î' | 'ï' => 'i',
            'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Dónde está de verdad esa carpeta, si existe.
fn system_dir(known: Known) -> Option<PathBuf> {
    match known {
        Known::Downloads => dirs::download_dir(),
        Known::Videos => dirs::video_dir(),
        Known::Pictures => dirs::picture_dir(),
        Known::Music => dirs::audio_dir(),
        Known::Documents => dirs::document_dir(),
        Known::Desktop => dirs::desktop_dir(),
    }
    .filter(|dir| dir.is_dir())
}

/// La carpeta completa a partir de lo que se escribió.
pub fn resolve(value: &str) -> PathBuf {
    resolve_with(value, dirs::home_dir().as_deref(), system_dir)
}

fn resolve_with(
    value: &str,
    home: Option<&Path>,
    system: impl Fn(Known) -> Option<PathBuf>,
) -> PathBuf {
    // "Copiar como ruta de acceso" de Windows la pone entre comillas.
    let value = value.trim().trim_matches('"');
    let Some(home) = home.filter(|_| !value.is_empty()) else {
        return PathBuf::from(value);
    };
    let path = match value.strip_prefix('~') {
        Some(rest) => PathBuf::from(rest.trim_start_matches(['/', '\\'])),
        None => PathBuf::from(value),
    };
    // Lo que cuelga de la carpeta personal; cualquier otra ruta queda como está.
    let inside = match path.strip_prefix(home) {
        Ok(rest) => rest.to_path_buf(),
        Err(_) => path,
    };
    let mut parts = inside.components();
    let first = match parts.next() {
        None => return home.to_path_buf(),
        Some(Component::Normal(first)) => first,
        Some(_) => return inside,
    };
    let literal = home.join(first);
    // Si existe tal cual, es esa; si no, puede ser el nombre traducido.
    let known = if literal.is_dir() {
        None
    } else {
        let name = fold(&first.to_string_lossy());
        NAMES
            .iter()
            .find(|(n, _)| *n == name)
            .and_then(|(_, known)| system(*known))
    };
    known.unwrap_or(literal).components().chain(parts).collect()
}

/// Completa un nombre conocido a medio escribir: "Imá" → la de imágenes.
pub fn complete_known(prefix: &str) -> Option<PathBuf> {
    let prefix = fold(prefix.trim());
    if prefix.is_empty() {
        return None;
    }
    NAMES
        .iter()
        .filter(|(name, _)| name.starts_with(&prefix))
        .find_map(|(_, known)| system_dir(*known))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_hang_from_home_and_follow_the_system() {
        let home = std::env::temp_dir().join(format!("vget-home-{}", std::process::id()));
        std::fs::create_dir_all(home.join("Pictures")).unwrap();
        std::fs::create_dir_all(home.join("Videos")).unwrap();
        let system = |known| (known == Known::Pictures).then(|| home.join("Pictures"));
        let go = |value: &str| resolve_with(value, Some(&home), system);

        assert_eq!(go("Videos"), home.join("Videos"));
        // En Windows en español la carpeta real se llama Pictures.
        assert_eq!(go("Imágenes"), home.join("Pictures"));
        assert_eq!(go("imagenes/Viaje"), home.join("Pictures").join("Viaje"));
        assert_eq!(go("~/Imágenes"), home.join("Pictures"));
        let full = home.join("Imágenes").display().to_string();
        assert_eq!(go(&full), home.join("Pictures"));
        assert_eq!(go(&format!("\"{full}\"")), home.join("Pictures"));
        // Una carpeta nueva se crea en la personal.
        assert_eq!(go("Mis clips/"), home.join("Mis clips"));
        assert_eq!(go("~"), home);
        // Las demás rutas no se tocan.
        assert_eq!(go("./aqui"), PathBuf::from("./aqui"));
        let outside = std::env::temp_dir().join("otra");
        assert_eq!(go(&outside.display().to_string()), outside);
        let _ = std::fs::remove_dir_all(&home);
    }
}
