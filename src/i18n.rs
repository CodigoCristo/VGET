//! Idiomas de la interfaz.
//!
//! Los textos se escriben en español en el código y sirven de clave: `tr("Guardar
//! en")` busca su traducción en `assets/i18n/<idioma>.json`. Si falta, se ve en
//! español. Los que llevan datos usan `tf!("Hasta {n}", n = 3)`.
//!
//! El idioma es el del sistema, salvo que se elija otro en Ajustes o en la
//! variable `VGET_LANG`.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
    Pt,
    Fr,
    De,
}

impl Lang {
    pub const ALL: [Lang; 5] = [Lang::Es, Lang::En, Lang::Pt, Lang::Fr, Lang::De];

    pub fn code(self) -> &'static str {
        match self {
            Lang::Es => "es",
            Lang::En => "en",
            Lang::Pt => "pt",
            Lang::Fr => "fr",
            Lang::De => "de",
        }
    }

    /// Cada idioma en su propio idioma, para encontrarlo en cualquier caso.
    pub fn name(self) -> &'static str {
        match self {
            Lang::Es => "Español",
            Lang::En => "English",
            Lang::Pt => "Português",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
        }
    }

    /// "pt-BR", "pt_BR.UTF-8" o "pt" → portugués.
    pub fn from_locale(locale: &str) -> Option<Lang> {
        let base = locale.split(['-', '_', '.', '@']).next()?;
        Lang::ALL
            .into_iter()
            .find(|lang| lang.code().eq_ignore_ascii_case(base))
    }

    fn catalog(self) -> Option<&'static HashMap<String, String>> {
        static CATALOGS: OnceLock<[HashMap<String, String>; 4]> = OnceLock::new();
        let read = |text: &str| serde_json::from_str(text).unwrap_or_default();
        let all = CATALOGS.get_or_init(|| {
            [
                read(include_str!("../assets/i18n/en.json")),
                read(include_str!("../assets/i18n/pt.json")),
                read(include_str!("../assets/i18n/fr.json")),
                read(include_str!("../assets/i18n/de.json")),
            ]
        });
        (self as usize).checked_sub(1).map(|i| &all[i])
    }
}

/// El idioma del sistema: el primero de sus preferidos que vget tenga; si no
/// tiene ninguno, inglés.
pub fn system() -> Lang {
    static SYSTEM: OnceLock<Lang> = OnceLock::new();
    *SYSTEM.get_or_init(|| first_known(sys_locale::get_locales()))
}

fn first_known(locales: impl Iterator<Item = String>) -> Lang {
    locales
        .filter_map(|locale| Lang::from_locale(&locale))
        .next()
        .unwrap_or(Lang::En)
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Aplica el idioma de Ajustes; vacío es el del sistema.
pub fn set(choice: &str) {
    let forced = std::env::var("VGET_LANG").unwrap_or_default();
    let lang = Lang::from_locale(&forced)
        .or_else(|| Lang::from_locale(choice))
        .unwrap_or_else(system);
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

pub fn current() -> Lang {
    // Cada test elige su idioma sin afectar a los que corren a la vez.
    #[cfg(test)]
    if let Some(lang) = TEST_LANG.get() {
        return lang;
    }
    Lang::ALL[usize::from(CURRENT.load(Ordering::Relaxed)) % Lang::ALL.len()]
}

#[cfg(test)]
thread_local! {
    pub static TEST_LANG: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

/// La traducción de un texto, o el mismo texto si no tiene.
pub fn tr(text: &str) -> &str {
    current()
        .catalog()
        .and_then(|catalog| catalog.get(text))
        .map_or(text, String::as_str)
}

/// Traduce un texto con datos: `tf!("{a} de {b}", a = 1, b = 2)`.
macro_rules! tf {
    ($text:literal $(, $name:tt = $value:expr)* $(,)?) => {
        $crate::i18n::fill(
            $crate::i18n::tr($text),
            &[$((stringify!($name), &$value as &dyn std::fmt::Display)),*],
        )
    };
}
pub(crate) use tf;

/// Pone cada dato en su `{nombre}`. Lo que traigan los datos no se toca.
pub fn fill(template: &str, values: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let found = after.find('}').and_then(|close| {
            let (_, value) = values.iter().find(|(name, _)| *name == &after[..close])?;
            Some((close, value))
        });
        match found {
            Some((close, value)) => {
                out.push_str(&value.to_string());
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn names(text: &str) -> BTreeSet<&str> {
        text.split('{')
            .skip(1)
            .filter_map(|part| part.split_once('}').map(|(name, _)| name))
            .collect()
    }

    #[test]
    fn picks_the_first_known_system_language() {
        let pick = |list: &[&str]| first_known(list.iter().map(|s| s.to_string()));
        assert_eq!(pick(&["es-PE"]), Lang::Es);
        assert_eq!(pick(&["pt-BR", "en-US"]), Lang::Pt);
        assert_eq!(pick(&["fr_CA.UTF-8"]), Lang::Fr);
        assert_eq!(pick(&["de"]), Lang::De);
        assert_eq!(
            pick(&["ja-JP", "es-ES"]),
            Lang::Es,
            "el siguiente preferido"
        );
        assert_eq!(pick(&["ja-JP"]), Lang::En, "sin ninguno conocido");
        assert_eq!(pick(&["C"]), Lang::En);
    }

    #[test]
    fn fills_by_name_and_leaves_the_data_alone() {
        TEST_LANG.set(Some(Lang::En));
        assert_eq!(tr("Guardar en"), "Save to");
        assert_eq!(
            tf!("{0} de {total} videos", 0 = 3, total = 9),
            "3 of 9 videos"
        );
        // Un título con llaves no se vuelve a interpretar.
        assert_eq!(
            tf!("En la cola: {title}", title = "{title}"),
            "Queued: {title}"
        );
        assert_eq!(tr("esto no está"), "esto no está");
    }

    #[test]
    fn every_language_has_the_same_texts_and_data() {
        let english = Lang::En.catalog().unwrap();
        for lang in [Lang::En, Lang::Pt, Lang::Fr, Lang::De] {
            let catalog = lang.catalog().unwrap();
            assert_eq!(catalog.len(), english.len(), "{lang:?}");
            for (key, text) in catalog {
                assert!(english.contains_key(key), "{lang:?}: {key}");
                assert!(!text.trim().is_empty(), "{lang:?}: {key}");
                assert_eq!(names(key), names(text), "{lang:?}: {key}");
            }
        }
    }

    /// Todo `tr("…")` y `tf!("…")` del código tiene traducción.
    #[test]
    fn every_text_in_the_code_is_translated() {
        fn visit(dir: &std::path::Path, missing: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    visit(&path, missing);
                } else if !path.ends_with("i18n.rs") {
                    let source = std::fs::read_to_string(&path)
                        .unwrap()
                        .replace("\r\n", "\n");
                    let code = source.split("#[cfg(test)]\nmod tests").next().unwrap();
                    for start in ["tr(", "tf!("] {
                        for part in code.split(start).skip(1) {
                            let Some(text) = part.trim_start().strip_prefix('"') else {
                                continue;
                            };
                            let mut key = String::new();
                            let mut chars = text.chars();
                            while let Some(c) = chars.next() {
                                match c {
                                    '"' => break,
                                    '\\' => key.extend(chars.next()),
                                    c => key.push(c),
                                }
                            }
                            if !Lang::En.catalog().unwrap().contains_key(&key) {
                                missing.push(format!("{}: {key}", path.display()));
                            }
                        }
                    }
                }
            }
        }
        let mut missing = Vec::new();
        visit(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut missing,
        );
        assert!(missing.is_empty(), "{missing:#?}");
    }
}
