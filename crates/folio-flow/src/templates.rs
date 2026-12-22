//! Built-in starter flow templates shipped as JSON inside the crate.

use serde::{Deserialize, Serialize};

use crate::model::Flow;

/// Raw JSON entry for one built-in template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowTemplateEntry {
    pub slug: &'static str,
    pub json: &'static str,
}

/// Metadata + parsed [`Flow`] returned by [`builtin_templates`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlowTemplate {
    pub slug: String,
    pub flow: Flow,
}

/// Raw JSON sources for the six built-in templates.
pub const BUILTIN_TEMPLATE_ENTRIES: &[FlowTemplateEntry] = &[
    FlowTemplateEntry {
        slug: "downloads-triage",
        json: include_str!("../templates/downloads-triage.json"),
    },
    FlowTemplateEntry {
        slug: "summarize-new-notes",
        json: include_str!("../templates/summarize-new-notes.json"),
    },
    FlowTemplateEntry {
        slug: "number-merged-pdfs",
        json: include_str!("../templates/number-merged-pdfs.json"),
    },
    FlowTemplateEntry {
        slug: "explain-failure",
        json: include_str!("../templates/explain-failure.json"),
    },
    FlowTemplateEntry {
        slug: "prepare-for-sharing",
        json: include_str!("../templates/prepare-for-sharing.json"),
    },
    FlowTemplateEntry {
        slug: "split-large-pdfs",
        json: include_str!("../templates/split-large-pdfs.json"),
    },
];

/// Parses and returns all six built-in starter templates.
pub fn builtin_templates() -> Vec<FlowTemplate> {
    BUILTIN_TEMPLATE_ENTRIES
        .iter()
        .map(|entry| {
            let flow: Flow = serde_json::from_str(entry.json)
                .unwrap_or_else(|e| panic!("invalid built-in template '{}': {e}", entry.slug));
            FlowTemplate {
                slug: entry.slug.to_string(),
                flow,
            }
        })
        .collect()
}

/// Looks up one built-in template by its slug (e.g. `"downloads-triage"`).
pub fn builtin_template(slug: &str) -> Option<Flow> {
    BUILTIN_TEMPLATE_ENTRIES
        .iter()
        .find(|e| e.slug == slug)
        .map(|entry| {
            serde_json::from_str(entry.json)
                .unwrap_or_else(|e| panic!("invalid built-in template '{}': {e}", entry.slug))
        })
}
