//! Folio core: shared model, layout analysis and Markdown rendering.
//!
//! Pipeline: `folio-text` -> [`model::RawDocument`] + Python figures
//! ([`figures::FigureReport`]) -> [`layout::analyze`] -> [`model::Document`]
//! -> [`markdown::render`] -> note text.

pub mod figures;
pub mod layout;
pub mod markdown;
pub mod model;
