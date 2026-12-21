//! Contract with the Python image engine (`python/folio_images`).
//!
//! The engine is invoked as:
//!
//! ```text
//! folio-images <file.pdf> --out <assets_dir> [--min-size 48] [--dpi 200]
//! ```
//!
//! and prints exactly one JSON document to stdout:
//!
//! ```json
//! {
//!   "schema": 1,
//!   "figures": [
//!     {"id": "fig-1", "page": 2, "bbox": {"x0":72,"y0":100,"x1":300,"y1":260},
//!      "kind": "vector", "file": "fig-1.png",
//!      "caption": "Figure 1: Accuracy per epoch.",
//!      "caption_bbox": {"x0":72,"y0":264,"x1":300,"y1":276}}
//!   ],
//!   "warnings": []
//! }
//! ```
//!
//! Exit code 0 on success (even with zero figures); non-zero with a message on
//! stderr on failure. Coordinates follow `model::Rect` (points, top-left).

use crate::model::Figure;
use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FigureReport {
    pub schema: u32,
    pub figures: Vec<Figure>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum FigureReportError {
    #[error("image engine returned invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("image engine schema {found} is not supported (expected {expected})")]
    Schema { found: u32, expected: u32 },
}

/// Parse and validate the engine's stdout.
pub fn parse_report(stdout: &str) -> Result<FigureReport, FigureReportError> {
    let report: FigureReport = serde_json::from_str(stdout)?;
    if report.schema != SCHEMA_VERSION {
        return Err(FigureReportError::Schema { found: report.schema, expected: SCHEMA_VERSION });
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_example_report() {
        let json = r#"{"schema":1,"figures":[{"id":"fig-1","page":2,
            "bbox":{"x0":72,"y0":100,"x1":300,"y1":260},"kind":"vector",
            "file":"fig-1.png","caption":"Figure 1: x","caption_bbox":null}]}"#;
        let r = parse_report(json).unwrap();
        assert_eq!(r.figures.len(), 1);
        assert!(r.warnings.is_empty());
    }

    #[test]
    fn rejects_unknown_schema() {
        let err = parse_report(r#"{"schema":2,"figures":[]}"#).unwrap_err();
        assert!(matches!(err, FigureReportError::Schema { found: 2, .. }));
    }
}
