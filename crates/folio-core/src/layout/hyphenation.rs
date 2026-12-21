//! Line-end de-hyphenation for English and Portuguese.
//!
//! # Heuristics
//!
//! When merging two consecutive lines of a paragraph where the first line ends
//! with a hyphen (`-`, Unicode hyphen `\u{2010}`, or soft hyphen `\u{00AD}`),
//! we decide whether to **join** the split word (dropping the hyphen) or
//! **keep** the hyphen as part of a real compound or clitic:
//!
//! 1. **Soft hyphen (`\u{00AD}`)**: always dropped and joined (it exists purely
//!    to mark discretionary line breaks).
//! 2. **Space before hyphen** (e.g. `"foo -"` or `"foo –"`): never a broken word;
//!    keep separated with a space.
//! 3. **Non-alphabetic left or right neighbor**: e.g. `"UTF-"` + `"8"`,
//!    `"COVID-"` + `"19"`, `"3-"` + `"dimensional"` -> keep the hyphen.
//! 4. **Uppercase continuation**: e.g. `"Indo-"` + `"European"`,
//!    `"Luso-"` + `"Brasileiro"` -> keep the hyphen (true compounds or proper
//!    names; broken lowercase words continue in lowercase, unless the entire
//!    left fragment is ALL-CAPS like `"INFORMA-"` + `"TION"`, in which case we
//!    join).
//! 5. **Known compound words & prefixes (EN and PT)**:
//!    - Exact curated compound pairs (`well-known`, `real-time`, `open-source`,
//!      `guarda-chuva`, `segunda-feira`, `palavras-chave`, `bem-estar`, etc.).
//!    - Unambiguous compound prefixes (`self-`, `non-`, `cross-`, `well-`,
//!      `ex-`, `vice-`, `recém-`, `pós-`, `pré-`, `pró-`, `além-`, `aquém-`,
//!      `guarda-`, `porta-`, `bem-`, `meio-`, `curto-`, `longo-`, `alta-`,
//!      `baixo-`, `micro-`, `macro-`, `multi-`, `anti-`, `auto-`, `sub-`,
//!      `super-`, `hyper-`, `hiper-`, `inter-`, `semi-`, `pseudo-` when paired
//!      with a real standalone-looking word, or specific PT orthographic cases).
//!    - Known compound suffixes (`-feira`, `-chave`, `-based`, `-driven`,
//!      `-free`, `-like`, `-level`, `-scale`, `-time`, `-term`, `-aware`,
//!      `-specific`, `-oriented`, `-related`, `-world`, `-known`, `-made`,
//!      `-end`, `-out`, `-in`, `-up` when left side is a complete word of >= 3 chars).
//! 6. **Portuguese enclitic/mesoclitic pronouns** (active when `lang == Lang::Pt`,
//!    or unconditionally for accented infinitive stems like `fazê-lo`, `aplicá-la`):
//!    - Pronouns: `me`, `te`, `se`, `lhe`, `lhes`, `nos`, `vos`, `o`, `a`, `os`,
//!      `as`, `lo`, `la`, `los`, `las`, `no`, `na`, `nas`, `mo`, `ma`, `to`,
//!      `ta`, `lho`, `lha`.
//!    - To avoid falsely keeping hyphens inside split words like `dis-se`,
//!      `pas-se`, `nos-so`, or `ca-sa`, we verify that the left side ends with a
//!      plausible Portuguese verb stem ending:
//!      - `-lo`/`-la`/`-los`/`-las`: left side ends in an accented vowel
//!        (`á`, `â`, `é`, `ê`, `í`, `ó`, `ô`, `ú`) or `i` (e.g. `fazê-lo`,
//!        `aplicá-la`, `pô-lo`, `parti-lo`).
//!      - `-no`/`-na`/`-nos`/`-nas`: left side ends in `m` or nasal diphthong
//!        (`ão`, `õe`) or vowel (`dá-nos`, `dizem-no`).
//!      - Other clitics (`-me`, `-te`, `-se`, `-lhe`, `-lhes`, `-vos`, `-o`,
//!        `-a`, `-os`, `-as`): left side has length >= 3 and ends in a verb
//!        ending (`a`, `e`, `i`, `o`, `u`, `r`, `m`, `s` preceded by `e`/`a`/`i`/`o`
//!        only when >= 4 chars and ending in `mos`/`ram`/`vam`/`iam`/`sem`/`ria`/etc.,
//!        NOT short fragments like `dis-` or `es-` or `pas-`).
//! 7. **Default for lowercase alphabetic continuation**: join and drop the hyphen
//!    (e.g. `informa-` + `tion` -> `information`, `compu-` + `tação` -> `computação`).

use crate::model::Lang;

/// How to merge two consecutive lines in a paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineJoin {
    /// Insert a single space between lines (normal line wrap).
    Space,
    /// Remove the trailing hyphen from the previous line and concatenate directly.
    JoinDropHyphen,
    /// Keep the trailing hyphen and concatenate directly (no space).
    JoinKeepHyphen,
}

const EXACT_COMPOUNDS: &[(&str, &str)] = &[
    // English common academic / general compounds
    ("well", "known"),
    ("well", "defined"),
    ("well", "established"),
    ("well", "suited"),
    ("well", "studied"),
    ("well", "understood"),
    ("real", "time"),
    ("real", "world"),
    ("open", "source"),
    ("state", "of"),
    ("end", "to"),
    ("step", "by"),
    ("face", "to"),
    ("up", "to"),
    ("high", "level"),
    ("low", "level"),
    ("high", "quality"),
    ("low", "cost"),
    ("high", "resolution"),
    ("high", "dimensional"),
    ("low", "dimensional"),
    ("large", "scale"),
    ("small", "scale"),
    ("fine", "grained"),
    ("coarse", "grained"),
    ("fine", "tuned"),
    ("fine", "tuning"),
    ("long", "term"),
    ("short", "term"),
    ("long", "range"),
    ("short", "range"),
    ("full", "width"),
    ("full", "text"),
    ("half", "life"),
    ("cross", "validation"),
    ("cross", "lingual"),
    ("cross", "sectional"),
    ("cross", "domain"),
    ("hand", "crafted"),
    ("rule", "based"),
    ("data", "driven"),
    ("self", "attention"),
    ("self", "supervised"),
    ("self", "contained"),
    ("two", "column"),
    ("one", "column"),
    ("three", "column"),
    ("multi", "column"),
    ("multi", "modal"),
    ("multi", "task"),
    ("multi", "agent"),
    ("trade", "off"),
    ("trade", "offs"),
    ("follow", "up"),
    ("cut", "off"),
    ("warm", "up"),
    ("set", "up"),
    ("built", "in"),
    ("born", "digital"),
    ("co", "author"),
    ("co", "authors"),
    ("co", "occurrence"),
    ("pre", "trained"),
    ("pre", "training"),
    ("pre", "processing"),
    ("post", "processing"),
    ("non", "linear"),
    ("non", "trivial"),
    ("non", "parametric"),
    ("non", "empty"),
    ("non", "zero"),
    ("zero", "shot"),
    ("few", "shot"),
    ("one", "shot"),
    ("in", "depth"),
    ("on", "line"),
    ("off", "line"),
    // Portuguese common compounds
    ("guarda", "chuva"),
    ("guarda", "chuvas"),
    ("guarda", "roupa"),
    ("guarda", "sol"),
    ("segunda", "feira"),
    ("terça", "feira"),
    ("quarta", "feira"),
    ("quinta", "feira"),
    ("sexta", "feira"),
    ("palavra", "chave"),
    ("palavras", "chave"),
    ("bem", "estar"),
    ("bem", "vindo"),
    ("bem", "vinda"),
    ("bem", "sucedido"),
    ("bem", "sucedida"),
    ("mal", "entendido"),
    ("mal", "estar"),
    ("recém", "nascido"),
    ("recém", "criado"),
    ("pós", "graduação"),
    ("pós", "doutorado"),
    ("pós", "processamento"),
    ("pré", "processamento"),
    ("pré", "treinado"),
    ("pré", "treinados"),
    ("pré", "escolar"),
    ("pré", "requisito"),
    ("pré", "requisitos"),
    ("micro", "ondas"),
    ("anti", "inflamatório"),
    ("auto", "organização"),
    ("auto", "avaliação"),
    ("auto", "aprendizado"),
    ("sub", "região"),
    ("sub", "conjunto"),
    ("sub", "bloco"),
    ("porta", "voz"),
    ("beija", "flor"),
    ("couve", "flor"),
    ("arco", "íris"),
    ("meio", "dia"),
    ("meia", "noite"),
    ("matéria", "prima"),
    ("curto", "circuito"),
    ("curto", "prazo"),
    ("longo", "prazo"),
    ("médio", "prazo"),
    ("mão", "de"),
    ("dia", "a"),
    ("passo", "a"),
    ("tempo", "real"),
    ("código", "aberto"),
    ("baixo", "custo"),
    ("alto", "nível"),
    ("baixo", "nível"),
    ("largo", "escala"),
    ("larga", "escala"),
    ("luso", "brasileiro"),
    ("sócio", "econômico"),
    ("socio", "econômico"),
    ("infra", "estrutura"),
    ("contra", "exemplo"),
    ("contra", "senso"),
    ("sem", "teto"),
    ("sem", "terra"),
    ("ex", "aluno"),
    ("ex", "alunos"),
    ("vice", "presidente"),
    ("vice", "diretor"),
];

/// Prefixes that almost always retain a hyphen in academic EN/PT prose when
/// followed by a word of >= 3 chars (carefully excluding prefixes like `re-`,
/// `de-`, `in-`, `pro-`, `con-`, `com-`, `dis-`, `pre-`, `co-` that frequently
/// occur as syllable breaks inside single words like `pre-dict` or `re-sult`).
const HYPHEN_PREFIXES: &[&str] = &[
    "self", "non", "well", "vice", "ex", "recém", "pós", "pré", "pró", "além", "aquém", "guarda",
    "porta", "bem",
];

/// Suffixes that strongly indicate a real English or Portuguese hyphenated
/// compound when the left word has >= 3 chars.
const HYPHEN_SUFFIXES: &[&str] = &[
    // EN
    "based", "driven", "aware", "specific", "oriented", "related", "known", "grained", "level",
    "scale", "world", "free", "like", "proof", "wide", "wise", "sized", "length", "width",
    "column", "shot", "tuned", "tuning", "crafted",
    // PT
    "feira", "chave", "chuva", "estar", "prazo",
];

/// Return true if `c` is a hyphen character eligible for line-end breaks.
pub fn is_break_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{00AD}')
}

/// Decide how to join `prev_line` and `next_line` within the same paragraph.
pub fn decide_join(prev_line: &str, next_line: &str, lang: Lang) -> LineJoin {
    let prev = prev_line.trim_end();
    let next = next_line.trim_start();
    if prev.is_empty() || next.is_empty() {
        return LineJoin::Space;
    }

    let Some(last_char) = prev.chars().last() else {
        return LineJoin::Space;
    };

    if !is_break_hyphen(last_char) {
        return LineJoin::Space;
    }

    // Soft hyphen always joins and drops.
    if last_char == '\u{00AD}' {
        return LineJoin::JoinDropHyphen;
    }

    // Extract the word fragment before the trailing hyphen.
    let before_hyphen = &prev[..prev.len() - last_char.len_utf8()];
    // If there is whitespace or another hyphen right before it (e.g. "foo -" or "--"),
    // it's a dash, not a word hyphen.
    if before_hyphen.is_empty()
        || before_hyphen
            .chars()
            .last()
            .is_some_and(|c| c.is_whitespace() || c == '-' || c == '–' || c == '—')
    {
        return LineJoin::Space;
    }

    let left_word = extract_trailing_word(before_hyphen);
    let right_word = extract_leading_word(next);

    if left_word.is_empty() || right_word.is_empty() {
        return LineJoin::Space;
    }

    let left_last = left_word.chars().last().unwrap();
    let right_first = right_word.chars().next().unwrap();

    // Digits or symbols adjacent to the hyphen (e.g. "UTF-8", "COVID-19", "2-column"): keep hyphen.
    if !left_last.is_alphabetic() || !right_first.is_alphabetic() {
        return LineJoin::JoinKeepHyphen;
    }

    // Uppercase continuation (e.g. "Indo-European") -> keep hyphen,
    // UNLESS the entire left word is all-uppercase (>= 2 chars) AND right word is all-uppercase
    // (e.g. "INFORMA-" + "TION" in an ALL-CAPS heading).
    if right_first.is_uppercase() {
        let left_all_upper =
            left_word.chars().count() >= 2 && left_word.chars().all(|c| !c.is_lowercase());
        let right_all_upper =
            right_word.chars().count() >= 2 && right_word.chars().all(|c| !c.is_lowercase());
        if !(left_all_upper && right_all_upper) {
            return LineJoin::JoinKeepHyphen;
        }
    }

    let left_lower = left_word.to_lowercase();
    let right_lower = right_word.to_lowercase();

    // 1. Exact known compounds.
    if EXACT_COMPOUNDS
        .iter()
        .any(|&(l, r)| l == left_lower && r == right_lower)
    {
        return LineJoin::JoinKeepHyphen;
    }

    // 2. Unambiguous compound prefixes (when followed by a >= 3 char word).
    if right_lower.chars().count() >= 3 && HYPHEN_PREFIXES.contains(&left_lower.as_str()) {
        return LineJoin::JoinKeepHyphen;
    }

    // 3. Strong compound suffixes (when preceded by a >= 3 char word).
    if left_lower.chars().count() >= 3 && HYPHEN_SUFFIXES.contains(&right_lower.as_str()) {
        return LineJoin::JoinKeepHyphen;
    }

    // 4. Portuguese enclitic pronouns (e.g. `fazê-lo`, `disse-me`, `torna-se`).
    if is_pt_clitic(&left_lower, &right_lower, lang) {
        return LineJoin::JoinKeepHyphen;
    }

    // 5. Default: broken word at line end -> join and drop hyphen.
    LineJoin::JoinDropHyphen
}

/// Join two strings according to [`decide_join`].
pub fn join_pair(prev_line: &str, next_line: &str, lang: Lang) -> String {
    let prev = prev_line.trim_end();
    let next = next_line.trim_start();
    match decide_join(prev, next, lang) {
        LineJoin::Space => format!("{prev} {next}"),
        LineJoin::JoinKeepHyphen => format!("{prev}{next}"),
        LineJoin::JoinDropHyphen => {
            if let Some(last) = prev.chars().last() {
                let stripped = &prev[..prev.len() - last.len_utf8()];
                format!("{stripped}{next}")
            } else {
                next.to_string()
            }
        }
    }
}

fn extract_trailing_word(s: &str) -> &str {
    let start = s
        .rfind(|c: char| !c.is_alphanumeric())
        .map(|i| i + s[i..].chars().next().map_or(1, char::len_utf8))
        .unwrap_or(0);
    &s[start..]
}

fn extract_leading_word(s: &str) -> &str {
    let end = s
        .find(|c: char| !c.is_alphanumeric())
        .unwrap_or(s.len());
    &s[..end]
}

fn is_pt_clitic(left: &str, right: &str, lang: Lang) -> bool {
    // Unambiguous accented infinitive / verb stem + lo/la/los/las (e.g. `fazê-lo`, `aplicá-la`, `pô-lo`).
    // Safe even if language detection misclassified a mixed-language doc.
    if matches!(right, "lo" | "la" | "los" | "las") {
        if let Some(last) = left.chars().last() {
            if matches!(last, 'á' | 'â' | 'é' | 'ê' | 'í' | 'ó' | 'ô' | 'ú')
                && left.chars().count() >= 2
            {
                return true;
            }
        }
    }

    if lang != Lang::Pt {
        return false;
    }

    let left_len = left.chars().count();
    if left_len < 2 {
        return false;
    }

    // `-no`, `-na`, `-nos`, `-nas` after nasal verb endings (`-am`, `-em`, `-ão`, `-õe`) or accented vowels (`dá-nos`).
    if matches!(right, "no" | "na" | "nos" | "nas") {
        if left.ends_with("am")
            || left.ends_with("em")
            || left.ends_with("ão")
            || left.ends_with("õe")
            || (right == "nos" && looks_like_pt_verb_stem(left))
        {
            return true;
        }
        return false;
    }

    // `-lo`, `-la`, `-los`, `-las` also after `-i` infinitive (`parti-lo`, `abri-la`).
    if matches!(right, "lo" | "la" | "los" | "las") {
        return left_len >= 4 && left.ends_with('i');
    }

    // Standard enclitics: `me`, `te`, `se`, `lhe`, `lhes`, `vos`, `o`, `a`, `os`, `as`.
    if matches!(
        right,
        "me" | "te" | "se" | "lhe" | "lhes" | "vos" | "o" | "a" | "os" | "as"
    ) {
        return looks_like_pt_verb_stem(left);
    }

    false
}

fn looks_like_pt_verb_stem(left: &str) -> bool {
    let chars: Vec<char> = left.chars().collect();
    let n = chars.len();
    if n < 3 {
        // Only allow 2-char complete verb forms like `dá`, `vi`, `ir`, `há`.
        return matches!(left, "dá" | "vi" | "ir" | "há" | "vê" | "fez" | "pô");
    }

    let last = chars[n - 1];
    // Infinitives / future subjunctive ending in -ar, -er, -ir, -or
    if last == 'r' && matches!(chars[n - 2], 'a' | 'e' | 'i' | 'o' | 'ô') {
        return true;
    }
    // Plural verb endings -am, -em, -ão, -mos
    if left.ends_with("am") || left.ends_with("em") || left.ends_with("mos") {
        return true;
    }
    // Common finite verb endings (3rd person singular / past / present):
    // require >= 4 chars ending in vowel (`disse`, `torna`, `encontra`, `utilizou`, `mostra`, `aplica`, `pode`)
    // or specific 3-char verb forms (`fez`, `diz`, `faz`, `foi`, `deu`, `viu`).
    if matches!(left, "fez" | "diz" | "faz" | "foi" | "deu" | "viu" | "pôs" | "tem" | "vem") {
        return true;
    }
    if n >= 4 && matches!(last, 'a' | 'e' | 'i' | 'o' | 'u' | 'á' | 'é' | 'í' | 'ó' | 'ú') {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_broken_english_words() {
        assert_eq!(join_pair("informa-", "tion", Lang::En), "information");
        assert_eq!(join_pair("docu-", "ment", Lang::En), "document");
        assert_eq!(join_pair("be-", "cause", Lang::En), "because");
        assert_eq!(join_pair("cau-", "se", Lang::En), "cause");
        assert_eq!(join_pair("ho-", "me", Lang::En), "home");
    }

    #[test]
    fn joins_broken_portuguese_words() {
        assert_eq!(join_pair("compu-", "tação", Lang::Pt), "computação");
        assert_eq!(join_pair("dis-", "se", Lang::Pt), "disse");
        assert_eq!(join_pair("pas-", "se", Lang::Pt), "passe");
        assert_eq!(join_pair("desen-", "volvimento", Lang::Pt), "desenvolvimento");
    }

    #[test]
    fn keeps_english_compounds() {
        assert_eq!(join_pair("well-", "known", Lang::En), "well-known");
        assert_eq!(join_pair("real-", "time", Lang::En), "real-time");
        assert_eq!(join_pair("self-", "attention", Lang::En), "self-attention");
        assert_eq!(join_pair("rule-", "based", Lang::En), "rule-based");
        assert_eq!(join_pair("Indo-", "European", Lang::En), "Indo-European");
        assert_eq!(join_pair("UTF-", "8", Lang::En), "UTF-8");
    }

    #[test]
    fn keeps_portuguese_compounds_and_clitics() {
        assert_eq!(join_pair("guarda-", "chuva", Lang::Pt), "guarda-chuva");
        assert_eq!(join_pair("segunda-", "feira", Lang::Pt), "segunda-feira");
        assert_eq!(join_pair("fazê-", "lo", Lang::Pt), "fazê-lo");
        assert_eq!(join_pair("aplicá-", "la", Lang::Pt), "aplicá-la");
        assert_eq!(join_pair("disse-", "me", Lang::Pt), "disse-me");
        assert_eq!(join_pair("torna-", "se", Lang::Pt), "torna-se");
        assert_eq!(join_pair("encontra-", "se", Lang::Pt), "encontra-se");
        assert_eq!(join_pair("dá-", "nos", Lang::Pt), "dá-nos");
        assert_eq!(join_pair("falar-", "lhe", Lang::Pt), "falar-lhe");
    }

    #[test]
    fn handles_soft_hyphen_and_dashes() {
        assert_eq!(join_pair("informa\u{00AD}", "tion", Lang::En), "information");
        assert_eq!(join_pair("hello -", "world", Lang::En), "hello - world");
        assert_eq!(join_pair("normal line", "continues", Lang::En), "normal line continues");
    }
}
