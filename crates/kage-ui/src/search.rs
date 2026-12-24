//! Busca da barra de título: biblioteca, skins e configurações. Não liga para maiúscula nem acento.

pub struct Query(Vec<String>);

impl Query {
    pub fn new(typed: &str) -> Self {
        Self(fold(typed).split_whitespace().map(str::to_string).collect())
    }

    /// Todas as palavras digitadas aparecem no texto, em qualquer ordem. Busca vazia acha tudo.
    pub fn matches(&self, text: &str) -> bool {
        if self.0.is_empty() {
            return true;
        }
        let text = fold(text);
        self.0.iter().all(|word| text.contains(word.as_str()))
    }
}

fn fold(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).map(plain).collect()
}

fn plain(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        _ => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_without_accent_or_case() {
        let found = |typed: &str, text: &str| Query::new(typed).matches(text);
        assert!(found("solucao", "Solução e Banguela"));
        assert!(found("ÍCONE", "icone da bandeja"));
        assert!(found("  banguela solu ", "Solução e Banguela"), "palavras soltas, em qualquer ordem");
        assert!(!found("solucao dragao", "Solução e Banguela"));
        assert!(found("", "qualquer coisa") && found("   ", ""));
    }
}
