//! Language detection (English vs. Portuguese) via stopword frequency.

use crate::model::Lang;

/// High-frequency English function words that rarely overlap with Portuguese.
const EN_STOPWORDS: &[&str] = &[
    "the", "and", "of", "to", "in", "is", "that", "for", "with", "on", "are", "as", "by", "this",
    "from", "be", "we", "an", "or", "which", "have", "has", "was", "were", "can", "it", "not",
    "at", "their", "these", "our", "using", "between", "such", "also", "more", "than", "into",
    "where", "each", "been", "all", "results", "method", "paper", "data", "model",
];

/// High-frequency Portuguese function words (both accented and unaccented).
const PT_STOPWORDS: &[&str] = &[
    "de", "do", "da", "dos", "das", "que", "em", "para", "com", "uma", "um", "por", "não", "nao",
    "os", "as", "se", "na", "no", "nas", "nos", "como", "mais", "foi", "são", "sao", "ser",
    "pelo", "pela", "pelos", "pelas", "entre", "também", "tambem", "sobre", "este", "esta",
    "estes", "estas", "esse", "essa", "isso", "isto", "seu", "sua", "seus", "suas", "ou", "ao",
    "aos", "à", "às", "já", "ja", "mas", "pode", "podem", "através", "atraves", "dados",
    "resultados", "método", "metodo", "artigo", "modelo", "estudo",
];

/// Detect whether `text` is predominantly English or Portuguese.
///
/// Counts occurrences of language-specific stopwords (case-insensitive) and
/// uses Portuguese-specific diacritics (`ã`, `õ`, `ç`) as a gentle tie-breaker
/// when text is very short. Defaults to [`Lang::En`] on empty or tied input.
pub fn detect(text: &str) -> Lang {
    let mut en_score: usize = 0;
    let mut pt_score: usize = 0;
    let mut pt_diacritics: usize = 0;

    for raw_word in text.split(|c: char| !c.is_alphabetic()) {
        if raw_word.is_empty() {
            continue;
        }
        let word = raw_word.to_lowercase();
        if EN_STOPWORDS.contains(&word.as_str()) {
            en_score += 1;
        }
        if PT_STOPWORDS.contains(&word.as_str()) {
            pt_score += 1;
        }
        if word.chars().any(|c| matches!(c, 'ã' | 'õ' | 'ç')) {
            pt_diacritics += 1;
        }
    }

    if pt_score > en_score {
        Lang::Pt
    } else if en_score > pt_score {
        Lang::En
    } else if pt_diacritics > 0 {
        Lang::Pt
    } else {
        Lang::En
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_english_abstract() {
        let text = "In this paper, we present a novel method for layout analysis of digital \
                    academic articles. Our approach achieves high accuracy across all datasets.";
        assert_eq!(detect(text), Lang::En);
    }

    #[test]
    fn detects_portuguese_abstract() {
        let text = "Neste artigo, apresentamos um método para análise de layout de artigos \
                    acadêmicos digitais. Os resultados demonstram que a abordagem proposta \
                    apresenta alta precisão nos dados avaliados.";
        assert_eq!(detect(text), Lang::Pt);
    }

    #[test]
    fn defaults_to_english_on_empty_text() {
        assert_eq!(detect(""), Lang::En);
        assert_eq!(detect("12345 !!!"), Lang::En);
    }

    #[test]
    fn uses_portuguese_diacritics_as_tiebreaker() {
        assert_eq!(detect("Atenção computação"), Lang::Pt);
    }
}
