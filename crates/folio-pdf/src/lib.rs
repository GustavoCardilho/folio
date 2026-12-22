//! PDF in, PDF out: inspecting, merging, splitting, securing and viewing
//! PDFs on top of MuPDF.
//!
//! [`merge`] and [`split`] copy every object a page refers to by themselves
//! instead of using MuPDF's grafting, which drops links, annotations, forms and
//! bookmarks and is recursive with one exception frame per level (see `copy.rs`).

mod copy;
mod edit;
mod error;
mod forms;
mod io;
mod layers;
mod merge;
mod outline;
mod page_tree;
mod ranges;
mod security;
mod source;
mod split;
mod stamp;
mod view;

pub use edit::{organize, rotate, EditPhase, EditProgress, EditReport, PageEdit, Turn};
pub use error::ToolError;
pub use merge::{merge, MergeError, MergePhase, MergeProgress, MergeReport};
pub use ranges::{parse_ranges, PageRange, RangeError};
pub use security::{protect, unlock, SecurityReport, MAX_PASSWORD_BYTES, MIN_PASSWORD_CHARS};
pub use source::{
    info, inspect, inspect_all, inspect_with, EncryptionState, PdfInfo, PdfProblem, PdfSummary,
};
pub use split::{
    plan_split, split, PlannedPart, SplitPartReport, SplitPhase, SplitPlan, SplitProgress,
    SplitReport, MAX_SPLIT_PARTS,
};
pub use stamp::{
    number_pages, preview, watermark, Color, Layer, NumberPosition, Numbering, Stamp, Watermark,
    WatermarkContent, WatermarkPosition, MAX_WATERMARK_IMAGE_BYTES, MAX_WATERMARK_IMAGE_PIXELS,
};
pub use view::{
    OutlineItem, PageSearchHits, PageSize, PdfView, Rect, SearchHit, TextLine, MAX_RENDER_PIXELS,
};
