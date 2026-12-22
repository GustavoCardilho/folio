//! PDF in, PDF out: looking into PDFs and merging them, on top of MuPDF.
//!
//! [`merge`] copies every object a page refers to by itself instead of using
//! MuPDF's grafting, which drops links, annotations, forms and bookmarks and
//! is recursive with one exception frame per level (see `copy.rs`).

mod copy;
mod forms;
mod layers;
mod merge;
mod outline;
mod page_tree;
mod source;

pub use merge::{merge, MergeError, MergePhase, MergeProgress, MergeReport};
pub use source::{inspect, inspect_all, PdfProblem, PdfSummary};
