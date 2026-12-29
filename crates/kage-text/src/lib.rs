//! Os textos do Kage em português, inglês e espanhol.
//!
//! O texto fica em português no código: `t("Abrir o Kage")` devolve a tradução do idioma escolhido, ou
//! o próprio texto se ela faltar. Com partes que mudam, `tf("Monitor {}", &[&2])`. As telas em Slint
//! usam `@tr("...")` com os mesmos textos: o `build.rs` da janela gera os arquivos que o Slint pede a
//! partir destas tabelas ([`po`]). Traduzir na hora de mostrar, e não guardar o texto traduzido, para
//! a troca de idioma valer sem reiniciar.

mod engine;
mod notes;
mod taskbar;
mod window;

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

/// Português, inglês, espanhol.
pub type Row = (&'static str, &'static str, &'static str);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Pt,
    En,
    Es,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::Pt, Self::En, Self::Es];

    pub fn code(self) -> &'static str {
        ["pt", "en", "es"][self as usize]
    }

    /// Como cada idioma se chama nele mesmo.
    pub fn name(self) -> &'static str {
        ["Português", "English", "Español"][self as usize]
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    /// O idioma do Windows, pelo número dele (LANGID): a parte baixa diz a língua. O que não é
    /// português nem espanhol começa em inglês.
    pub fn from_windows(langid: u16) -> Self {
        match langid & 0x3FF {
            0x16 => Self::Pt,
            0x0A => Self::Es,
            _ => Self::En,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set_language(language: Language) {
    CURRENT.store(language as u8, Ordering::Relaxed);
}

pub fn language() -> Language {
    Language::from_index(CURRENT.load(Ordering::Relaxed).into())
}

fn tables() -> impl Iterator<Item = &'static Row> {
    [window::TEXTS, engine::TEXTS, taskbar::TEXTS, notes::TEXTS].into_iter().flatten()
}

fn find(text: &str, language: Language) -> Option<&'static str> {
    static INDEX: OnceLock<HashMap<&'static str, &'static Row>> = OnceLock::new();
    let row = INDEX.get_or_init(|| tables().map(|row| (row.0, row)).collect()).get(text)?;
    Some(match language {
        Language::Pt => row.0,
        Language::En => row.1,
        Language::Es => row.2,
    })
}

/// O texto está nas tabelas (para os testes de quem monta textos sem usar [`t`] direto).
pub fn has_translation(text: &str) -> bool {
    find(text, Language::En).is_some()
}

/// O texto no idioma escolhido.
pub fn t(text: &'static str) -> &'static str {
    find(text, language()).unwrap_or(text)
}

/// O texto com as partes que mudam no lugar de cada `{}`, na ordem.
pub fn tf(text: &'static str, parts: &[&dyn Display]) -> String {
    fill(t(text), parts)
}

fn fill(text: &str, parts: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(text.len() + parts.len() * 8);
    let mut pieces = text.split("{}");
    out.push_str(pieces.next().unwrap_or_default());
    for (i, piece) in pieces.enumerate() {
        if let Some(part) = parts.get(i) {
            out.push_str(&part.to_string());
        }
        out.push_str(piece);
    }
    out
}

/// Todos os textos de um idioma no formato gettext, para o Slint embutir na janela.
pub fn po(language: Language) -> String {
    let quote = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    let mut out = format!(
        "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Language: {}\\n\"\n\n",
        language.code()
    );
    let mut seen = std::collections::HashSet::new();
    for row in tables().filter(|row| seen.insert(row.0)) {
        let translated = find(row.0, language).unwrap_or(row.0);
        out.push_str(&format!("msgid \"{}\"\nmsgstr \"{}\"\n\n", quote(row.0), quote(translated)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn translates_and_fills_the_gaps() {
        assert_eq!(fill("{} de {}", &[&1, &"3"]), "1 de 3");
        assert_eq!(fill("sem partes", &[]), "sem partes");
        assert_eq!(find("Skins", Language::En), Some("Skins"));
        assert_eq!(find("isto não existe", Language::En), None);
        assert_eq!([0x0416, 0x0816, 0x0C0A, 0x080A, 0x0409, 0x0411].map(Language::from_windows).map(Language::code), ["pt", "pt", "es", "es", "en", "en"]);
    }

    #[test]
    fn every_row_is_complete_and_keeps_its_gaps() {
        let mut seen = HashMap::new();
        for (pt, en, es) in tables() {
            for (code, text) in [("en", en), ("es", es)] {
                assert!(!text.trim().is_empty(), "falta {code}: {pt}");
                assert_eq!(pt.matches("{}").count(), text.matches("{}").count(), "partes diferentes em {code}: {pt}");
                assert_eq!(pt.ends_with('.'), text.ends_with('.'), "ponto final diferente em {code}: {pt}");
            }
            // O mesmo texto em duas tabelas precisa dizer a mesma coisa.
            if let Some(other) = seen.insert(*pt, (*en, *es)) {
                assert_eq!(other, (*en, *es), "texto repetido com traduções diferentes: {pt}");
            }
        }
    }

    /// O que está entre aspas depois de `mark` num arquivo: `t("...")`, `@tr("...")`.
    fn used(source: &str, mark: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut rest = source;
        while let Some(at) = rest.find(mark) {
            let boundary = rest[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '.');
            rest = &rest[at + mark.len()..];
            if !boundary {
                continue;
            }
            let body = rest.trim_start();
            let Some(body) = body.strip_prefix('"') else { continue };
            let (mut text, mut chars) = (String::new(), body.chars());
            while let Some(c) = chars.next() {
                match c {
                    '\\' => match chars.next() {
                        Some('n') => text.push('\n'),
                        Some(other) => text.push(other),
                        None => break,
                    },
                    '"' => break,
                    c => text.push(c),
                }
            }
            found.push(text);
        }
        found
    }

    fn files(dir: &Path, extension: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for path in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
            if path.is_dir() {
                out.extend(files(&path, extension));
            } else if path.extension().is_some_and(|e| e == extension) {
                out.push((path.display().to_string(), std::fs::read_to_string(&path).unwrap()));
            }
        }
        out
    }

    /// Texto novo no código sem tradução derruba o teste, dizendo qual e onde.
    #[test]
    fn everything_the_code_shows_has_a_translation() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut missing = Vec::new();
        let mut check = |file: &str, texts: Vec<String>| {
            for text in texts {
                if find(&text, Language::En).is_none() {
                    missing.push(format!("{}: {text}", file.rsplit(['\\', '/']).next().unwrap_or(file)));
                }
            }
        };
        for (file, source) in files(&crates.join("kage-ui/ui"), "slint") {
            check(&file, used(&source, "@tr("));
        }
        for folder in ["kage-ui/src", "kage-engine/src", "kage-core/src", "kage-taskbar/src"] {
            for (file, source) in files(&crates.join(folder), "rs") {
                check(&file, used(&source, "t("));
                check(&file, used(&source, "tf("));
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "{} sem tradução:\n{}", missing.len(), missing.join("\n"));
    }
}
