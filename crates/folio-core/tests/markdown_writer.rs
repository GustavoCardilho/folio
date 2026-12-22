use folio_core::markdown::{note_file_name, render, slug, RenderOptions};
use folio_core::model::{Align, Block, Document, Figure, FigureKind, Lang, Meta, Rect, Span};
use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq)]
struct ParsedFrontmatter {
    title: Option<String>,
    authors: Option<Vec<String>>,
    year: Option<u16>,
    doi: Option<String>,
    keywords: Option<Vec<String>>,
    lang: String,
    pages: u32,
    fonts: Option<Vec<String>>,
    source: Option<String>,
    source_id: Option<String>,
    converted_at: Option<String>,
    tags: Vec<String>,
}

fn extract_frontmatter(rendered: &str) -> &str {
    let rest = rendered
        .strip_prefix("---\n")
        .expect("output must start with YAML frontmatter delimiter");
    let end = rest
        .find("\n---")
        .expect("output must contain closing YAML frontmatter delimiter");
    &rest[..end]
}

fn assert_output_invariants(output: &str) {
    assert!(output.ends_with('\n'), "must end with a trailing newline");
    assert!(
        !output.ends_with("\n\n"),
        "must end with a single trailing newline, not blank lines:\n{output:?}"
    );
    assert!(
        !output.contains('\r'),
        "must use LF line endings only:\n{output:?}"
    );
    assert!(
        !output.contains("\n\n\n"),
        "must not contain more than one consecutive blank line:\n{output:?}"
    );
    for (i, line) in output.lines().enumerate() {
        assert!(
            !line.ends_with(' ') && !line.ends_with('\t'),
            "line {} has trailing whitespace: {line:?}",
            i + 1
        );
    }
}

fn sample_figure(id: &str, file: &str, caption: Option<&str>) -> Figure {
    Figure {
        id: id.to_string(),
        page: 2,
        bbox: Rect::new(72.0, 100.0, 400.0, 280.0),
        kind: FigureKind::Vector,
        file: file.to_string(),
        caption: caption.map(str::to_string),
        caption_bbox: None,
    }
}

#[test]
fn snapshot_full_english_article() {
    let doc = Document {
        meta: Meta {
            title: Some("Attention: A Clean Study".to_string()),
            authors: vec!["Alice Smith".to_string(), "Bob Jones".to_string()],
            year: Some(2024),
            doi: Some("10.1000/folio.2024".to_string()),
            keywords: vec!["NLP".to_string(), "transformers".to_string()],
            pages: 8,
            fonts: vec!["Times-Roman".to_string(), "Courier".to_string()],
            lang: Lang::En,
            source: "attention.pdf".to_string(),
        },
        blocks: vec![
            Block::Heading {
                level: 1,
                spans: vec![Span::plain("Attention: A Clean Study")],
            },
            Block::Abstract {
                spans: vec![
                    Span::plain("We present a "),
                    Span {
                        text: "concise ".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                    Span::plain("overview.\n\nSecond abstract paragraph."),
                ],
            },
            Block::Heading {
                level: 2,
                spans: vec![Span::plain("1. Introduction")],
            },
            Block::Paragraph {
                spans: vec![
                    Span::plain("As shown previously[^1], the value "),
                    Span {
                        text: "x".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                    Span {
                        text: "i".to_string(),
                        subscript: true,
                        ..Default::default()
                    },
                    Span::plain(" squared is "),
                    Span::plain("x"),
                    Span {
                        text: "2".to_string(),
                        superscript: true,
                        ..Default::default()
                    },
                    Span::plain(" using "),
                    Span {
                        text: "eval(x)".to_string(),
                        monospace: true,
                        ..Default::default()
                    },
                    Span::plain("."),
                ],
                align: Align::Justify,
            },
            Block::Footnote {
                label: "1".to_string(),
                spans: vec![
                    Span::plain("See "),
                    Span {
                        text: "Appendix A".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                    Span::plain(" for details."),
                ],
            },
            Block::List {
                ordered: false,
                items: vec![
                    vec![Span::plain("First bullet")],
                    vec![
                        Span {
                            text: "Second ".to_string(),
                            bold: true,
                            ..Default::default()
                        },
                        Span::plain("bullet[^2]"),
                    ],
                ],
            },
            Block::List {
                ordered: true,
                items: vec![
                    vec![Span::plain("Step one")],
                    vec![Span::plain("Step two")],
                ],
            },
            Block::Figure(sample_figure(
                "fig-1",
                "fig-1.png",
                Some("Figure 1: Accuracy (p < 0.05, *significant)."),
            )),
            Block::Figure(sample_figure("fig-2", "fig-2.png", None)),
            Block::Preformatted {
                text: "col_a | col_b\n1.0   | 2.0  \n".to_string(),
            },
            Block::Footnote {
                label: "2".to_string(),
                spans: vec![Span::plain("Measured across 5 runs.")],
            },
            Block::Heading {
                level: 2,
                spans: vec![Span::plain("References")],
            },
            Block::Reference {
                spans: vec![
                    Span::plain("[1] Vaswani et al. (2017). "),
                    Span {
                        text: "Attention Is All You Need".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                    Span::plain("."),
                ],
            },
            Block::Reference {
                spans: vec![Span::plain("[2] Devlin et al. (2019). BERT.")],
            },
        ],
    };

    let opts = RenderOptions {
        assets_dir: "assets/attention-a-clean-study".to_string(),
        keep_alignment: false,
        converted_at: "2026-12-21T10:00:00Z".to_string(),
        source_id: String::new(),
    };

    let actual = render(&doc, &opts);
    assert_output_invariants(&actual);

    let expected = "\
---
title: \"Attention: A Clean Study\"
authors:
  - Alice Smith
  - Bob Jones
year: 2024
doi: 10.1000/folio.2024
keywords:
  - NLP
  - transformers
lang: en
pages: 8
fonts:
  - Times-Roman
  - Courier
source: attention.pdf
converted_at: \"2026-12-21T10:00:00Z\"
tags: [article]
---

# Attention: A Clean Study

> [!abstract] Abstract
> We present a *concise* overview.
>
> Second abstract paragraph.

## 1. Introduction

As shown previously[^1], the value *x*<sub>i</sub> squared is x<sup>2</sup> using `eval(x)`.

- First bullet
- **Second** bullet[^2]

1. Step one
2. Step two

![[assets/attention-a-clean-study/fig-1.png]]
*Figure 1: Accuracy (p < 0.05, \\*significant).*

![[assets/attention-a-clean-study/fig-2.png]]

```text
col_a | col_b
1.0   | 2.0
```

## References

- [1] Vaswani et al. (2017). *Attention Is All You Need*.
- [2] Devlin et al. (2019). BERT.

[^1]: See *Appendix A* for details.
[^2]: Measured across 5 runs.
";

    assert_eq!(actual, expected);

    let parsed: ParsedFrontmatter =
        serde_yaml_ng::from_str(extract_frontmatter(&actual)).expect("valid YAML frontmatter");
    assert_eq!(
        parsed,
        ParsedFrontmatter {
            title: Some("Attention: A Clean Study".to_string()),
            authors: Some(vec!["Alice Smith".to_string(), "Bob Jones".to_string()]),
            year: Some(2024),
            doi: Some("10.1000/folio.2024".to_string()),
            keywords: Some(vec!["NLP".to_string(), "transformers".to_string()]),
            lang: "en".to_string(),
            pages: 8,
            fonts: Some(vec!["Times-Roman".to_string(), "Courier".to_string()]),
            source: Some("attention.pdf".to_string()),
            source_id: None,
            converted_at: Some("2026-12-21T10:00:00Z".to_string()),
            tags: vec!["article".to_string()],
        }
    );
}

#[test]
fn snapshot_portuguese_article_resumo_and_accents() {
    let doc = Document {
        meta: Meta {
            title: Some("Análise de Dados em São Paulo".to_string()),
            authors: vec!["João da Silva".to_string(), "Maria Conceição".to_string()],
            year: Some(2025),
            doi: None,
            keywords: vec!["aprendizado de máquina".to_string(), "estatística".to_string()],
            pages: 12,
            fonts: vec![],
            lang: Lang::Pt,
            source: "analise_sp.pdf".to_string(),
        },
        blocks: vec![
            Block::Heading {
                level: 1,
                spans: vec![Span::plain("Análise de Dados em São Paulo")],
            },
            Block::Abstract {
                spans: vec![Span::plain("Este artigo analisa padrões urbanos.")],
            },
            Block::Heading {
                level: 2,
                spans: vec![Span::plain("Referências")],
            },
            Block::Reference {
                spans: vec![Span::plain("SILVA, J. Métodos Estatísticos. 2023.")],
            },
        ],
    };

    let actual = render(&doc, &RenderOptions::default());
    assert_output_invariants(&actual);

    let expected = "\
---
title: Análise de Dados em São Paulo
authors:
  - João da Silva
  - Maria Conceição
year: 2025
keywords:
  - aprendizado de máquina
  - estatística
lang: pt
pages: 12
source: analise_sp.pdf
tags: [article]
---

# Análise de Dados em São Paulo

> [!abstract] Resumo
> Este artigo analisa padrões urbanos.

## Referências

- SILVA, J. Métodos Estatísticos. 2023.
";

    assert_eq!(actual, expected);

    let parsed: ParsedFrontmatter =
        serde_yaml_ng::from_str(extract_frontmatter(&actual)).expect("valid Portuguese YAML");
    assert_eq!(parsed.title.as_deref(), Some("Análise de Dados em São Paulo"));
    assert_eq!(parsed.lang, "pt");
    assert_eq!(parsed.doi, None);
    assert_eq!(parsed.fonts, None);
    assert_eq!(parsed.converted_at, None);
}

#[test]
fn frontmatter_omits_absent_optional_fields() {
    let doc = Document {
        meta: Meta {
            title: None,
            authors: vec![],
            year: None,
            doi: Some("   ".to_string()),
            keywords: vec!["".to_string()],
            pages: 3,
            fonts: vec![],
            lang: Lang::En,
            source: String::new(),
        },
        blocks: vec![],
    };

    let actual = render(&doc, &RenderOptions::default());
    assert_output_invariants(&actual);
    assert_eq!(actual, "---\nlang: en\npages: 3\ntags: [article]\n---\n");

    let value: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(extract_frontmatter(&actual)).expect("valid YAML");
    let map = value.as_mapping().expect("YAML mapping");
    assert_eq!(map.len(), 3);
    assert!(map.get("title").is_none());
    assert!(map.get("authors").is_none());
    assert!(map.get("year").is_none());
    assert!(map.get("doi").is_none());
    assert!(map.get("keywords").is_none());
    assert!(map.get("fonts").is_none());
    assert!(map.get("source").is_none());
    assert!(map.get("converted_at").is_none());
}

#[test]
fn frontmatter_yaml_quoting_and_escaping_round_trip() {
    let tricky_values = vec![
        "Colons: A Study".to_string(),
        "foo:bar".to_string(),
        "12:30".to_string(),
        "He said \"quoted\" to O'Brien".to_string(),
        "#leading hash".to_string(),
        "mid # hash".to_string(),
        "- leading dash".to_string(),
        "---".to_string(),
        "Análise: \"Ação\" #1 — São Paulo".to_string(),
        "true".to_string(),
        "false".to_string(),
        "null".to_string(),
        "yes".to_string(),
        "no".to_string(),
        "~".to_string(),
        "2024".to_string(),
        "3.14".to_string(),
        "0xFF".to_string(),
        "2026-12-21".to_string(),
        "line1\nline2\\end".to_string(),
        "[brackets] and {braces}".to_string(),
        "Smith, Jane".to_string(),
        "What? Why?".to_string(),
    ];

    let doc = Document {
        meta: Meta {
            title: Some("Title: \"Quotes\" & #Tag — Análise".to_string()),
            authors: vec!["- Dash Author".to_string(), "O'Brien, Patrick".to_string()],
            year: Some(2026),
            doi: Some("10.1000/abc:def".to_string()),
            keywords: tricky_values.clone(),
            pages: 1,
            fonts: vec!["Font\\Name".to_string()],
            lang: Lang::Pt,
            source: "paper: #1.pdf".to_string(),
        },
        blocks: vec![],
    };

    let opts = RenderOptions {
        converted_at: "2026-12-21T12:34:56-03:00".to_string(),
        ..Default::default()
    };

    let rendered = render(&doc, &opts);
    assert_output_invariants(&rendered);

    let parsed: ParsedFrontmatter = serde_yaml_ng::from_str(extract_frontmatter(&rendered))
        .expect("tricky YAML frontmatter must parse cleanly");

    assert_eq!(
        parsed.title.as_deref(),
        Some("Title: \"Quotes\" & #Tag — Análise")
    );
    assert_eq!(
        parsed.authors.as_deref(),
        Some(&["- Dash Author".to_string(), "O'Brien, Patrick".to_string()][..])
    );
    assert_eq!(parsed.doi.as_deref(), Some("10.1000/abc:def"));
    assert_eq!(parsed.keywords.as_deref(), Some(tricky_values.as_slice()));
    assert_eq!(parsed.fonts.as_deref(), Some(&["Font\\Name".to_string()][..]));
    assert_eq!(parsed.source.as_deref(), Some("paper: #1.pdf"));
    assert_eq!(
        parsed.converted_at.as_deref(),
        Some("2026-12-21T12:34:56-03:00")
    );

    // Also verify every keyword parsed as a YAML String (not bool/null/number).
    let raw_val: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(extract_frontmatter(&rendered)).unwrap();
    let kw_seq = raw_val["keywords"].as_sequence().unwrap();
    for (idx, item) in kw_seq.iter().enumerate() {
        assert_eq!(
            item.as_str(),
            Some(tricky_values[idx].as_str()),
            "keyword {idx} did not parse as string: {item:?}"
        );
    }
}

#[test]
fn span_merging_whitespace_and_no_empty_markers() {
    let doc = Document {
        meta: Meta {
            pages: 1,
            ..Default::default()
        },
        blocks: vec![
            Block::Paragraph {
                spans: vec![
                    Span {
                        text: "hello ".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                    Span {
                        text: "".to_string(),
                        ..Default::default()
                    },
                    Span {
                        text: "world ".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                    Span {
                        text: "   ".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                    Span {
                        text: " both ".to_string(),
                        bold: true,
                        italic: true,
                        ..Default::default()
                    },
                    Span::plain("end"),
                ],
                align: Align::Left,
            },
            // Paragraph with only whitespace-styled spans should be omitted completely.
            Block::Paragraph {
                spans: vec![
                    Span {
                        text: "   ".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                    Span {
                        text: "\t".to_string(),
                        monospace: true,
                        ..Default::default()
                    },
                ],
                align: Align::Left,
            },
            // Monospace containing backticks and combined with bold.
            Block::Paragraph {
                spans: vec![
                    Span {
                        text: "a`b".to_string(),
                        monospace: true,
                        ..Default::default()
                    },
                    Span::plain(" and "),
                    Span {
                        text: "`x`".to_string(),
                        monospace: true,
                        bold: true,
                        ..Default::default()
                    },
                ],
                align: Align::Left,
            },
        ],
    };

    let out = render(&doc, &RenderOptions::default());
    assert_output_invariants(&out);

    let body = out.split_once("\n---\n\n").unwrap().1;
    assert_eq!(
        body,
        "**hello world**     ***both*** end\n\n``a`b`` and **`` `x` ``**\n"
    );
    assert!(!body.contains("****"));
    assert!(!body.contains("** **"));
    assert!(!body.contains("* *"));
}

#[test]
fn markdown_escaping_and_readability() {
    let doc = Document {
        meta: Meta {
            pages: 1,
            ..Default::default()
        },
        blocks: vec![
            // Headings must NOT escape leading `1.`.
            Block::Heading {
                level: 2,
                spans: vec![Span::plain("1. Methods & Results")],
            },
            // Level clamping (0 -> 1, 9 -> 6).
            Block::Heading {
                level: 0,
                spans: vec![Span::plain("Clamped Low")],
            },
            Block::Heading {
                level: 9,
                spans: vec![Span::plain("Clamped High")],
            },
            // Inline escaping + footnote preservation + readable punctuation.
            Block::Paragraph {
                spans: vec![Span::plain(
                    "Value a*b, foo_bar, `tick`, [ref], array[0], pipe | col, $100 + $x$, <T> and </p>, p < 0.05, (Smith, 2020), ~50%, see[^1][^note-a], invalid [^] and [^ 1].",
                )],
                align: Align::Left,
            },
            // Line-start triggers in paragraphs.
            Block::Paragraph {
                spans: vec![Span::plain("# Not a heading\n> Not a quote\n1. Not a list\n2024. Year start\n1.5 decimal is fine\n- Not a bullet\n-5 degrees\n---")],
                align: Align::Left,
            },
            // Monospace must not escape Markdown characters inside backticks.
            Block::Paragraph {
                spans: vec![Span {
                    text: "fn foo_bar<T>(x: *const T) -> $1 | [0]".to_string(),
                    monospace: true,
                    ..Default::default()
                }],
                align: Align::Left,
            },
            // Preformatted containing triple backticks expands fence.
            Block::Preformatted {
                text: "before\n```\nafter".to_string(),
            },
        ],
    };

    let out = render(&doc, &RenderOptions::default());
    assert_output_invariants(&out);

    let body = out.split_once("\n---\n\n").unwrap().1;
    let expected = "\
## 1. Methods & Results

# Clamped Low

###### Clamped High

Value a\\*b, foo\\_bar, \\`tick\\`, [ref], array[0], pipe | col, \\$100 + \\$x\\$, \\<T> and \\</p>, p < 0.05, (Smith, 2020), ~50%, see[^1][^note-a], invalid \\[^] and \\[^ 1].

\\# Not a heading
\\> Not a quote
1\\. Not a list
2024\\. Year start
1.5 decimal is fine
\\- Not a bullet
-5 degrees
\\---

`fn foo_bar<T>(x: *const T) -> $1 | [0]`

````text
before
```
after
````
";

    assert_eq!(body, expected);
}

#[test]
fn alignment_off_vs_on() {
    let doc = Document {
        meta: Meta {
            pages: 1,
            ..Default::default()
        },
        blocks: vec![
            Block::Heading {
                level: 1,
                spans: vec![Span::plain("Title")],
            },
            Block::Paragraph {
                spans: vec![Span::plain("Left paragraph.")],
                align: Align::Left,
            },
            Block::Paragraph {
                spans: vec![Span::plain("Justified paragraph.")],
                align: Align::Justify,
            },
            Block::Paragraph {
                spans: vec![
                    Span {
                        text: "Centered ".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                    Span {
                        text: "A & B < C ".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                    Span {
                        text: "both".to_string(),
                        bold: true,
                        italic: true,
                        ..Default::default()
                    },
                    Span::plain(" "),
                    Span {
                        text: "code".to_string(),
                        monospace: true,
                        ..Default::default()
                    },
                    Span {
                        text: "2".to_string(),
                        superscript: true,
                        ..Default::default()
                    },
                    Span {
                        text: "i".to_string(),
                        subscript: true,
                        ..Default::default()
                    },
                ],
                align: Align::Center,
            },
            Block::Paragraph {
                spans: vec![
                    Span {
                        text: "   ".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                    Span::plain("Right-aligned\nsignature"),
                ],
                align: Align::Right,
            },
        ],
    };

    let off = render(
        &doc,
        &RenderOptions {
            keep_alignment: false,
            ..Default::default()
        },
    );
    assert_output_invariants(&off);
    let body_off = off.split_once("\n---\n\n").unwrap().1;
    assert!(!body_off.contains("<p align="));
    assert!(body_off.contains("**Centered** *A & B < C* ***both*** `code`<sup>2</sup><sub>i</sub>"));

    let on = render(
        &doc,
        &RenderOptions {
            keep_alignment: true,
            ..Default::default()
        },
    );
    assert_output_invariants(&on);
    let body_on = on.split_once("\n---\n\n").unwrap().1;
    let expected_on = "\
# Title

Left paragraph.

Justified paragraph.

<p align=\"center\"><strong>Centered</strong> <em>A &amp; B &lt; C</em> <strong><em>both</em></strong> <code>code</code><sup>2</sup><sub>i</sub></p>

<p align=\"right\">Right-aligned<br>signature</p>
";
    assert_eq!(body_on, expected_on);
}

#[test]
fn note_file_name_edge_cases() {
    assert_eq!(
        note_file_name(Some("Attention: Is All You Need?"), "paper.pdf"),
        "Attention Is All You Need.md"
    );
    assert_eq!(
        note_file_name(
            Some(r#"A \ B / C : D * E ? F " G < H > I | J # K ^ L [ M ] N"#),
            "fallback.pdf"
        ),
        "A B C D E F G H I J K L M N.md"
    );
    assert_eq!(
        note_file_name(Some("  Análise\tde\n  Dados...  "), "fallback.pdf"),
        "Análise de Dados.md"
    );

    // Fallbacks to source file stem (POSIX, Windows, multi-dot).
    assert_eq!(
        note_file_name(None, "/home/user/papers/my-article.pdf"),
        "my-article.md"
    );
    assert_eq!(
        note_file_name(Some("   "), r"C:\Users\alice\paper.v2.final.pdf"),
        "paper.v2.final.md"
    );
    assert_eq!(
        note_file_name(Some(r#":*?"<>|#^[]"#), "clean_stem.pdf"),
        "clean_stem.md"
    );
    assert_eq!(note_file_name(None, ""), "Untitled.md");
    assert_eq!(note_file_name(Some("???"), ":::"), "Untitled.md");

    // Max 120 chars including `.md` (ASCII and multi-byte UTF-8).
    let long_ascii = "a".repeat(200);
    let ascii_name = note_file_name(Some(&long_ascii), "x.pdf");
    assert_eq!(ascii_name.chars().count(), 120);
    assert!(ascii_name.ends_with(".md"));

    let long_utf8 = "á".repeat(150);
    let utf8_name = note_file_name(Some(&long_utf8), "x.pdf");
    assert_eq!(utf8_name.chars().count(), 120);
    assert!(utf8_name.ends_with(".md"));

    // Truncation trims trailing space/dot before `.md`.
    let trailing_space = format!("{} rest", "a".repeat(116));
    let trimmed_name = note_file_name(Some(&trailing_space), "x.pdf");
    assert_eq!(trimmed_name, format!("{}.md", "a".repeat(116)));
}

#[test]
fn slug_edge_cases() {
    assert_eq!(slug("Attention Is All You Need"), "attention-is-all-you-need");
    assert_eq!(
        slug("Análise de Métodos: Ação, Coração, São Paulo — 2ª Edição"),
        "analise-de-metodos-acao-coracao-sao-paulo-2a-edicao"
    );
    // NFD decomposed accents (`a` + combining acute accent).
    assert_eq!(slug("Ana\u{0301}lise de E\u{0301}tica"), "analise-de-etica");
    // European umlauts & ligatures.
    assert_eq!(slug("Übung über Straße"), "ubung-uber-strasse");
    assert_eq!(slug("Œuvre & Æther"), "oeuvre-aether");
    // Leading, trailing, and repeated separators.
    assert_eq!(slug("  --Hello,   World!!--  "), "hello-world");
    assert_eq!(slug("COVID-19: 2020–2024"), "covid-19-2020-2024");
    assert_eq!(slug("   ???   "), "");
    assert_eq!(slug(""), "");
}

#[test]
fn edge_cases_headings_multiline_items_figures_and_interleaved_footnotes() {
    let doc = Document {
        meta: Meta {
            pages: 2,
            ..Default::default()
        },
        blocks: vec![
            Block::Heading {
                level: 1,
                spans: vec![Span::plain("H1\nWrapped")],
            },
            Block::Heading {
                level: 2,
                spans: vec![Span::plain("H2")],
            },
            Block::Heading {
                level: 3,
                spans: vec![Span::plain("H3")],
            },
            Block::Heading {
                level: 4,
                spans: vec![Span::plain("H4")],
            },
            Block::Heading {
                level: 5,
                spans: vec![Span::plain("H5")],
            },
            Block::Heading {
                level: 6,
                spans: vec![Span::plain("H6")],
            },
            Block::List {
                ordered: true,
                items: vec![
                    vec![Span::plain("First line\nsecond line")],
                    vec![Span::plain("   ")],
                    vec![Span::plain("Second real item")],
                ],
            },
            Block::Figure(sample_figure(
                "fig-3",
                "/fig-3.png",
                Some("Line one\nLine two"),
            )),
            Block::Heading {
                level: 2,
                spans: vec![Span::plain("References")],
            },
            Block::Reference {
                spans: vec![Span::plain("Ref A.")],
            },
            Block::Footnote {
                label: "a".to_string(),
                spans: vec![Span::plain("Footnote line 1\nFootnote line 2")],
            },
            Block::Reference {
                spans: vec![Span::plain("Ref B.")],
            },
        ],
    };

    let out = render(
        &doc,
        &RenderOptions {
            assets_dir: "assets/my-paper/".to_string(),
            keep_alignment: false,
            converted_at: String::new(),
            source_id: String::new(),
        },
    );
    assert_output_invariants(&out);

    let body = out.split_once("\n---\n\n").unwrap().1;
    let expected = "\
# H1 Wrapped

## H2

### H3

#### H4

##### H5

###### H6

1. First line
   second line
2. Second real item

![[assets/my-paper/fig-3.png]]
*Line one Line two*

## References

- Ref A.
- Ref B.

[^a]: Footnote line 1
    Footnote line 2
";
    assert_eq!(body, expected);

    // Empty assets_dir embeds the bare file name without a leading slash.
    let no_dir_doc = Document {
        meta: Meta {
            pages: 1,
            ..Default::default()
        },
        blocks: vec![Block::Figure(sample_figure("fig-1", "fig-1.png", None))],
    };
    let no_dir_out = render(&no_dir_doc, &RenderOptions::default());
    assert_output_invariants(&no_dir_out);
    assert!(no_dir_out.ends_with("![[fig-1.png]]\n"));
}

#[test]
fn headings_drop_redundant_all_bold_but_keep_other_styles() {
    let doc = Document {
        meta: Meta {
            pages: 1,
            ..Default::default()
        },
        blocks: vec![
            // All non-whitespace spans bold (even with plain space between): drop bold.
            Block::Heading {
                level: 1,
                spans: vec![
                    Span {
                        text: "Article".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                    Span::plain(" "),
                    Span {
                        text: "Title".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                ],
            },
            // All non-whitespace spans bold, one also italic: drop bold, keep italic.
            Block::Heading {
                level: 2,
                spans: vec![
                    Span {
                        text: "Study of ".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                    Span {
                        text: "E. coli".to_string(),
                        bold: true,
                        italic: true,
                        ..Default::default()
                    },
                ],
            },
            // Mixed bold and non-bold spans: preserve explicit bold emphasis.
            Block::Heading {
                level: 3,
                spans: vec![
                    Span::plain("Section "),
                    Span {
                        text: "Important".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                ],
            },
        ],
    };

    let out = render(&doc, &RenderOptions::default());
    assert_output_invariants(&out);
    let body = out.split_once("\n---\n\n").unwrap().1;
    assert_eq!(
        body,
        "# Article Title\n\n## Study of *E. coli*\n\n### Section **Important**\n"
    );
}

#[test]
fn same_style_spans_merge_across_whitespace_spans() {
    let doc = Document {
        meta: Meta {
            pages: 1,
            ..Default::default()
        },
        blocks: vec![
            // Bold spans separated by plain space (and chained across 3 words).
            Block::Paragraph {
                spans: vec![
                    Span::plain("The "),
                    Span {
                        text: "freshness-latency".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                    Span::plain(" "),
                    Span {
                        text: "trade-off".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                    Span::plain(" in "),
                    Span {
                        text: "Proc. IEEE".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                    Span::plain(" "),
                    Span {
                        text: "ICDE".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                    Span::plain("."),
                ],
                align: Align::Left,
            },
            // Multiple whitespace-only spans of differing styles absorbed; distinct styles stay separate.
            Block::Paragraph {
                spans: vec![
                    Span {
                        text: "One".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                    Span::plain(" "),
                    Span {
                        text: " ".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                    Span {
                        text: "Two".to_string(),
                        bold: true,
                        ..Default::default()
                    },
                    Span::plain(" "),
                    Span {
                        text: "Three".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                ],
                align: Align::Center,
            },
        ],
    };

    let md = render(&doc, &RenderOptions::default());
    assert_output_invariants(&md);
    let body_md = md.split_once("\n---\n\n").unwrap().1;
    assert_eq!(
        body_md,
        "The **freshness-latency trade-off** in *Proc. IEEE ICDE*.\n\n**One  Two** *Three*\n"
    );

    // HTML alignment mode also absorbs whitespace between identical styles.
    let aligned = render(
        &doc,
        &RenderOptions {
            keep_alignment: true,
            ..Default::default()
        },
    );
    assert_output_invariants(&aligned);
    assert!(aligned.contains("<p align=\"center\"><strong>One  Two</strong> <em>Three</em></p>"));
}

#[test]
fn selective_bracket_and_pipe_escaping() {
    let doc = Document {
        meta: Meta {
            pages: 1,
            ..Default::default()
        },
        blocks: vec![
            // Plain brackets and single inline pipe stay readable.
            Block::Paragraph {
                spans: vec![Span::plain(
                    "See [1], d[H2CO3]/dt, and Published: March 2025 | DOI: 10.1234/folio.",
                )],
                align: Align::Left,
            },
            // Dangerous bracket patterns: wikilink, embed, image, inline link, ref link, broken footnote.
            Block::Paragraph {
                spans: vec![Span::plain(
                    "[[note]], ![[img.png]], ![alt](pic.png), [click](https://ex.com), [foo][bar], [^] and [^ bad], valid[^1][^2].",
                )],
                align: Align::Left,
            },
            // Pipe rules per line: leading pipe and 2+ pipes escaped; single mid-line pipe and code pipes untouched.
            Block::Paragraph {
                spans: vec![
                    Span::plain("| leading pipe\nsingle | pipe\na | b | c\nmid | and "),
                    Span {
                        text: "x | y | z".to_string(),
                        monospace: true,
                        ..Default::default()
                    },
                ],
                align: Align::Left,
            },
        ],
    };

    let out = render(&doc, &RenderOptions::default());
    assert_output_invariants(&out);
    let body = out.split_once("\n---\n\n").unwrap().1;
    let expected = "\
See [1], d[H2CO3]/dt, and Published: March 2025 | DOI: 10.1234/folio.

\\[\\[note\\]\\], !\\[\\[img.png\\]\\], !\\[alt\\](pic.png), [click\\](https://ex.com), [foo\\]\\[bar], \\[^] and \\[^ bad], valid[^1][^2].

\\| leading pipe
single | pipe
a \\| b \\| c
mid | and `x | y | z`
";
    assert_eq!(body, expected);
}

#[test]
fn spaced_multiplication_asterisks_stay_unescaped_while_emphasis_and_bullets_escape() {
    let doc = Document {
        meta: Meta {
            pages: 1,
            ..Default::default()
        },
        blocks: vec![
            Block::Paragraph {
                spans: vec![
                    Span::plain("x = h * k"),
                    Span {
                        text: "1".to_string(),
                        subscript: true,
                        ..Default::default()
                    },
                    Span::plain(" and "),
                    Span {
                        text: "A".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                    Span::plain(" * "),
                    Span {
                        text: "T".to_string(),
                        italic: true,
                        ..Default::default()
                    },
                    Span::plain(", but a*b and a ** b escape."),
                ],
                align: Align::Left,
            },
            Block::Paragraph {
                spans: vec![Span::plain("* bullet\n  * indented bullet\n* * *\n  * * *")],
                align: Align::Left,
            },
        ],
    };

    let out = render(&doc, &RenderOptions::default());
    assert_output_invariants(&out);
    let body = out.split_once("\n---\n\n").unwrap().1;
    let expected = "\
x = h * k<sub>1</sub> and *A* * *T*, but a\\*b and a \\*\\* b escape.

\\* bullet
  \\* indented bullet
\\* * \\*
  \\* * \\*
";
    assert_eq!(body, expected);
}

#[test]
fn frontmatter_writes_source_id_after_source_when_non_empty() {
    let doc = Document {
        meta: Meta {
            title: Some("Sample".to_string()),
            pages: 2,
            lang: Lang::En,
            source: "sample.pdf".to_string(),
            ..Default::default()
        },
        blocks: vec![],
    };

    let hash = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let with_id = render(
        &doc,
        &RenderOptions {
            source_id: hash.to_string(),
            converted_at: "2026-12-21T10:00:00Z".to_string(),
            ..Default::default()
        },
    );
    assert_output_invariants(&with_id);

    let fm = extract_frontmatter(&with_id);
    let source_pos = fm.find("source: sample.pdf\n").expect("source line present");
    let source_id_pos = fm
        .find(&format!("source_id: {hash}\n"))
        .expect("source_id line present");
    let converted_pos = fm
        .find("converted_at: ")
        .expect("converted_at line present");
    assert!(source_pos < source_id_pos);
    assert!(source_id_pos < converted_pos);

    let parsed: ParsedFrontmatter = serde_yaml_ng::from_str(fm).expect("valid YAML");
    assert_eq!(parsed.source_id.as_deref(), Some(hash));

    // Empty or whitespace-only source_id is omitted.
    let without_id = render(
        &doc,
        &RenderOptions {
            source_id: "   ".to_string(),
            ..Default::default()
        },
    );
    assert!(!without_id.contains("source_id:"));

    // Numeric-looking hash still round-trips as a YAML string.
    let numeric_id = "1234567890123456789012345678901234567890123456789012345678901234";
    let numeric_out = render(
        &doc,
        &RenderOptions {
            source_id: numeric_id.to_string(),
            ..Default::default()
        },
    );
    let parsed_numeric: ParsedFrontmatter =
        serde_yaml_ng::from_str(extract_frontmatter(&numeric_out)).expect("valid YAML");
    assert_eq!(parsed_numeric.source_id.as_deref(), Some(numeric_id));
}

fn table_doc(header: Vec<Vec<Span>>, rows: Vec<Vec<Vec<Span>>>, aligns: Vec<Align>) -> Document {
    Document { meta: Meta::default(), blocks: vec![Block::Table { header, rows, aligns }] }
}

fn table_lines(doc: &Document) -> Vec<String> {
    let output = render(doc, &RenderOptions::default());
    assert_output_invariants(&output);
    output.lines().filter(|l| l.starts_with('|')).map(str::to_string).collect()
}

#[test]
fn renders_table_with_alignment_styles_and_empty_cells() {
    let bold = Span { bold: true, ..Span::plain("41.8") };
    let sup = Span { superscript: true, ..Span::plain("20") };
    let doc = table_doc(
        vec![vec![Span::plain("Model")], vec![Span::plain("BLEU")], vec![Span::plain("Cost")]],
        vec![
            vec![vec![Span::plain("ByteNet")], vec![], vec![Span::plain("10"), sup]],
            vec![vec![Span::plain("Big")], vec![bold], vec![]],
        ],
        vec![Align::Left, Align::Center, Align::Right],
    );
    assert_eq!(
        table_lines(&doc),
        [
            "| Model | BLEU | Cost |",
            "| --- | :---: | ---: |",
            "| ByteNet | | 10<sup>20</sup> |",
            "| Big | **41.8** | |",
        ]
    );
}

#[test]
fn escapes_every_pipe_in_table_cells() {
    let code = Span { monospace: true, ..Span::plain("a|b") };
    let doc = table_doc(
        vec![vec![Span::plain("|x|")], vec![Span::plain("one|pipe")]],
        vec![vec![vec![code], vec![Span::plain("two\nlines")]]],
        vec![Align::Left, Align::Left],
    );
    assert_eq!(
        table_lines(&doc),
        ["| \\|x\\| | one\\|pipe |", "| --- | --- |", "| `a\\|b` | two lines |"]
    );
}

#[test]
fn uneven_table_rows_keep_every_cell() {
    let cell = |t: &str| vec![Span::plain(t)];
    let doc = table_doc(vec![cell("a")], vec![vec![cell("1"), cell("2"), cell("3")], vec![]], vec![]);
    assert_eq!(
        table_lines(&doc),
        ["| a | | |", "| --- | --- | --- |", "| 1 | 2 | 3 |", "| | | |"]
    );
    let empty = table_doc(vec![vec![], vec![]], vec![], vec![Align::Left; 2]);
    assert!(table_lines(&empty).is_empty());
}
