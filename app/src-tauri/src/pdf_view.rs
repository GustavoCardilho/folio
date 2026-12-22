//! Backend store for open PDF viewer handles (`PdfView`), keyed by opaque
//! random IDs.
//!
//! Passwords are never stored or logged; closing a handle drops `PdfView` (and
//! MuPDF's in-memory document state) immediately.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use folio_cli::live::generate_id;
use folio_pdf::{OutlineItem, PageSearchHits, PageSize, PdfView, Rect, SearchHit, TextLine};
use serde::Serialize;

use crate::pdf_tools::{build_stamp, PdfToolError, StampInput};

/// Safety cap on simultaneously open viewer handles so leaked callers cannot
/// exhaust memory.
const MAX_OPEN_DOCUMENTS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSizeDto {
    pub width: f32,
    pub height: f32,
}

impl Serialize for PageSizeDto {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("PageSizeDto", 2)?;
        s.serialize_field("width", &self.width)?;
        s.serialize_field("height", &self.height)?;
        s.end()
    }
}

impl From<PageSize> for PageSizeDto {
    fn from(size: PageSize) -> Self {
        Self { width: size.width, height: size.height }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RectDto {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl From<Rect> for RectDto {
    fn from(r: Rect) -> Self {
        Self { x0: r.x0, y0: r.y0, x1: r.x1, y1: r.y1 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLineDto {
    pub text: String,
    pub bbox: RectDto,
}

impl From<TextLine> for TextLineDto {
    fn from(line: TextLine) -> Self {
        Self { text: line.text, bbox: RectDto::from(line.bbox) }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHitDto {
    pub boxes: Vec<RectDto>,
}

impl From<SearchHit> for SearchHitDto {
    fn from(hit: SearchHit) -> Self {
        Self { boxes: hit.boxes.into_iter().map(RectDto::from).collect() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSearchHitsDto {
    pub page: u32,
    pub hits: Vec<SearchHitDto>,
}

impl From<PageSearchHits> for PageSearchHitsDto {
    fn from(page_hits: PageSearchHits) -> Self {
        Self {
            page: page_hits.page,
            hits: page_hits.hits.into_iter().map(SearchHitDto::from).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineItemDto {
    pub title: String,
    pub page: Option<u32>,
    pub children: Vec<OutlineItemDto>,
}

impl From<OutlineItem> for OutlineItemDto {
    fn from(item: OutlineItem) -> Self {
        Self {
            title: item.title,
            page: item.page,
            children: item.children.into_iter().map(OutlineItemDto::from).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfViewInfo {
    pub id: String,
    pub path: String,
    pub pages: Vec<PageSizeDto>,
    pub outline: Vec<OutlineItemDto>,
    pub bytes: u64,
    pub modified_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    bytes: u64,
    modified_ms: u64,
}

impl FileStamp {
    fn read(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64);
        Some(Self { bytes: meta.len(), modified_ms })
    }
}

struct OpenPdf {
    path: PathBuf,
    stamp: Option<FileStamp>,
    view: Mutex<PdfView>,
}

#[derive(Default)]
struct StoreInner {
    docs: HashMap<String, Arc<OpenPdf>>,
    order: VecDeque<String>,
}

/// Thread-safe registry of open [`PdfView`] instances indexed by opaque IDs.
#[derive(Clone, Default)]
pub struct PdfViewStore {
    inner: Arc<Mutex<StoreInner>>,
}

impl PdfViewStore {
    /// Opens `path` (optionally with `password`), registers an opaque handle,
    /// and returns document metadata. Passwords are never stored or logged.
    pub fn open(&self, path: String, password: Option<String>) -> Result<PdfViewInfo, PdfToolError> {
        let file_path = PathBuf::from(&path);
        let stamp = FileStamp::read(&file_path);
        let view = PdfView::open(&file_path, password.as_deref())?;
        // Ensure password buffer does not outlive opening.
        drop(password);

        let pages: Vec<PageSizeDto> = view.pages().iter().copied().map(PageSizeDto::from).collect();
        let outline: Vec<OutlineItemDto> = view
            .outline()
            .unwrap_or_default()
            .into_iter()
            .map(OutlineItemDto::from)
            .collect();

        let id = self.insert(Arc::new(OpenPdf {
            path: file_path,
            stamp,
            view: Mutex::new(view),
        }));

        Ok(PdfViewInfo {
            id,
            path,
            pages,
            outline,
            bytes: stamp.map_or(0, |s| s.bytes),
            modified_ms: stamp.map_or(0, |s| s.modified_ms),
        })
    }

    /// Removes the document handle and forgets its MuPDF state.
    pub fn close(&self, id: &str) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let removed = guard.docs.remove(id).is_some();
        if removed {
            guard.order.retain(|existing| existing != id);
        }
        removed
    }

    /// Drops every open handle (called on app exit).
    pub fn close_all(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.docs.clear();
        guard.order.clear();
    }

    /// Renders 1-based `page` at `scale` to raw PNG bytes (binary IPC payload).
    pub fn render(&self, id: &str, page: u32, scale: f32) -> Result<Vec<u8>, PdfToolError> {
        let open = self.get(id)?;
        let view = open.view.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(view.render(page, scale)?)
    }

    /// Renders 1-based `page` at `scale` with a live watermark or page-number
    /// stamp applied, returning raw PNG bytes (binary IPC payload).
    pub fn preview(
        &self,
        id: &str,
        page: u32,
        scale: f32,
        stamp: &StampInput,
    ) -> Result<Vec<u8>, PdfToolError> {
        let open = self.get(id)?;
        let view = open.view.lock().unwrap_or_else(PoisonError::into_inner);
        let built = build_stamp(stamp, view.page_count())?;
        Ok(folio_pdf::preview(&view, page, scale, &built)?)
    }

    /// Extracts reading-order text lines and CropBox-relative bounding boxes.
    pub fn text(&self, id: &str, page: u32) -> Result<Vec<TextLineDto>, PdfToolError> {
        let open = self.get(id)?;
        let view = open.view.lock().unwrap_or_else(PoisonError::into_inner);
        let lines = view.text(page)?;
        Ok(lines.into_iter().map(TextLineDto::from).collect())
    }

    /// Searches `query` across every page of the open document.
    pub fn search(&self, id: &str, query: &str) -> Result<Vec<PageSearchHitsDto>, PdfToolError> {
        let open = self.get(id)?;
        let view = open.view.lock().unwrap_or_else(PoisonError::into_inner);
        let hits = view.search(query)?;
        Ok(hits.into_iter().map(PageSearchHitsDto::from).collect())
    }

    /// Returns `true` when the file on disk was modified, replaced, or removed
    /// since the handle was opened.
    pub fn check_changed(&self, id: &str) -> Result<bool, PdfToolError> {
        let open = self.get(id)?;
        let current = FileStamp::read(&open.path);
        Ok(current != open.stamp)
    }

    fn insert(&self, open: Arc<OpenPdf>) -> String {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        while guard.docs.len() >= MAX_OPEN_DOCUMENTS {
            let Some(oldest) = guard.order.pop_front() else {
                break;
            };
            guard.docs.remove(&oldest);
        }
        let mut id = generate_id();
        while guard.docs.contains_key(&id) {
            id = generate_id();
        }
        guard.docs.insert(id.clone(), open);
        guard.order.push_back(id.clone());
        id
    }

    fn get(&self, id: &str) -> Result<Arc<OpenPdf>, PdfToolError> {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.docs.get(id).cloned().ok_or_else(PdfToolError::not_found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/pt-one-column.pdf")
            .canonicalize()
            .unwrap()
    }

    #[test]
    fn opens_renders_png_extracts_text_searches_and_closes_cleanly() {
        let store = PdfViewStore::default();
        let path = fixture().to_string_lossy().into_owned();

        let info = store.open(path.clone(), None).unwrap();
        assert!(!info.id.is_empty());
        assert!(!info.id.contains(&path));
        assert!(!info.pages.is_empty());
        assert!(info.bytes > 0);
        assert!(!store.check_changed(&info.id).unwrap());

        let png = store.render(&info.id, 1, 1.0).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));

        let lines = store.text(&info.id, 1).unwrap();
        assert!(!lines.is_empty());
        let first_word = lines
            .iter()
            .flat_map(|line| line.text.split_whitespace())
            .find(|w| w.chars().count() >= 3)
            .unwrap();
        let hits = store.search(&info.id, first_word).unwrap();
        assert!(!hits.is_empty());

        assert!(store.close(&info.id));
        assert!(!store.close(&info.id));
        assert_eq!(store.render(&info.id, 1, 1.0).unwrap_err().code, "not_found");
    }

    #[test]
    fn handles_locked_pdf_and_notices_disk_changes() {
        let dir = tempfile::tempdir().unwrap();
        let copy_path = dir.path().join("doc.pdf");
        fs::copy(fixture(), &copy_path).unwrap();

        let locked_path = dir.path().join("locked.pdf");
        folio_pdf::protect(
            &copy_path,
            None,
            "senha-1234",
            &locked_path,
            false,
            &AtomicBool::new(false),
        )
        .unwrap();

        let store = PdfViewStore::default();
        let locked_str = locked_path.to_string_lossy().into_owned();

        assert_eq!(store.open(locked_str.clone(), None).unwrap_err().code, "encrypted");
        assert_eq!(
            store.open(locked_str.clone(), Some("errada".into())).unwrap_err().code,
            "wrong_password"
        );
        let opened = store.open(locked_str.clone(), Some("senha-1234".into())).unwrap();
        assert!(!store.check_changed(&opened.id).unwrap());

        // Overwrite file on disk with different size so change detection triggers reliably.
        let mut bytes = fs::read(&locked_path).unwrap();
        bytes.extend_from_slice(b"\n% modified\n");
        fs::write(&locked_path, bytes).unwrap();
        assert!(store.check_changed(&opened.id).unwrap());

        assert!(store.close(&opened.id));
        assert_eq!(store.check_changed(&opened.id).unwrap_err().code, "not_found");
    }

    #[test]
    fn search_highlights_sit_inside_text_line_boxes_including_rotated_pages() {
        use crate::pdf_tools::{
            LayerInput, NumberPositionInput, NumberingInput, WatermarkContentInput,
            WatermarkInput, WatermarkPositionInput,
        };
        use folio_pdf::Turn;

        let dir = tempfile::tempdir().unwrap();
        let base = fixture();
        let rot90 = dir.path().join("rot90.pdf");
        let rot180 = dir.path().join("rot180.pdf");
        let rot270 = dir.path().join("rot270.pdf");
        let cancel = AtomicBool::new(false);

        for (turn, out) in [
            (Turn::Right, &rot90),
            (Turn::Half, &rot180),
            (Turn::Left, &rot270),
        ] {
            folio_pdf::rotate(&base, None, None, turn, out, false, |_| {}, &cancel).unwrap();
        }

        let store = PdfViewStore::default();
        for (label, path) in [
            ("0deg", &base),
            ("90deg", &rot90),
            ("180deg", &rot180),
            ("270deg", &rot270),
        ] {
            let info = store.open(path.to_string_lossy().into_owned(), None).unwrap();
            let page_size = info.pages[0];
            let lines = store.text(&info.id, 1).unwrap();
            assert!(!lines.is_empty(), "{label}: expected extracted text lines");

            let candidate_words: Vec<String> = lines
                .iter()
                .flat_map(|line| line.text.split_whitespace())
                .filter(|w| w.chars().count() >= 5 && w.chars().all(|c| c.is_alphabetic()))
                .take(4)
                .map(ToOwned::to_owned)
                .collect();
            assert!(!candidate_words.is_empty(), "{label}: expected searchable words");

            for word in candidate_words {
                let page_hits = store.search(&info.id, &word).unwrap();
                let first_page_hits = page_hits
                    .iter()
                    .find(|p| p.page == 1)
                    .unwrap_or_else(|| panic!("{label}: word '{word}' not found on page 1"));
                assert!(!first_page_hits.hits.is_empty());

                let tol = 3.0_f32;
                for hit in &first_page_hits.hits {
                    for b in &hit.boxes {
                        assert!(
                            b.x0 >= -tol
                                && b.y0 >= -tol
                                && b.x1 <= page_size.width + tol
                                && b.y1 <= page_size.height + tol,
                            "{label}: hit box {b:?} outside page bounds {page_size:?} for '{word}'"
                        );
                        // Every search highlight box must sit squarely on a matching text line box.
                        let matches_line = lines.iter().any(|line| {
                            line.text.to_lowercase().contains(&word.to_lowercase())
                                && b.x0 >= line.bbox.x0 - tol
                                && b.y0 >= line.bbox.y0 - tol
                                && b.x1 <= line.bbox.x1 + tol
                                && b.y1 <= line.bbox.y1 + tol
                        });
                        assert!(
                            matches_line,
                            "{label}: search box {b:?} for '{word}' did not align with any matching TextLine bbox"
                        );
                    }
                }
            }

            // Also verify live stamp preview renders PNG and surfaces UnsupportedText cleanly.
            let wm_png = store
                .preview(
                    &info.id,
                    1,
                    1.0,
                    &StampInput::Watermark(WatermarkInput {
                        content: WatermarkContentInput::Text { text: "CONFIDENCIAL".into() },
                        opacity: 0.25,
                        angle: 45.0,
                        size: 42.0,
                        color: "#d74a21".into(),
                        position: WatermarkPositionInput::Center,
                        layer: LayerInput::Over,
                        pages: None,
                    }),
                )
                .unwrap();
            assert!(wm_png.starts_with(b"\x89PNG\r\n\x1a\n"));

            let num_png = store
                .preview(
                    &info.id,
                    1,
                    1.0,
                    &StampInput::Numbering(NumberingInput {
                        position: NumberPositionInput::BottomRight,
                        template: "{n} de {total}".into(),
                        start_number: 1,
                        pages: None,
                        size: 10.0,
                        margin: 24.0,
                        color: "#2f2b25".into(),
                    }),
                )
                .unwrap();
            assert!(num_png.starts_with(b"\x89PNG\r\n\x1a\n"));

            let unsupported = store
                .preview(
                    &info.id,
                    1,
                    1.0,
                    &StampInput::Watermark(WatermarkInput {
                        content: WatermarkContentInput::Text { text: "Teste 漢字".into() },
                        opacity: 0.25,
                        angle: 0.0,
                        size: 36.0,
                        color: "#666666".into(),
                        position: WatermarkPositionInput::Center,
                        layer: LayerInput::Over,
                        pages: None,
                    }),
                )
                .unwrap_err();
            assert_eq!(unsupported.code, "unsupported_text");
            assert!(unsupported.detail.as_deref().unwrap_or("").contains('漢'));

            store.close(&info.id);
        }
    }
}
