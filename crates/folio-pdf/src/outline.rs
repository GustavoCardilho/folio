//! Bookmarks: one per file, with the file's own bookmarks nested below.
//!
//! Written by hand because the crate's `set_outlines` stores web addresses as
//! destinations and would lose colors, styles and other actions.

use std::collections::HashSet;

use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::Error;

use crate::copy::{get, get_dict, inherited, is_name, items, number, Copier, Step};

/// Maximum outline nesting depth followed when filtering bookmarks.
const MAX_OUTLINE_DEPTH: usize = 256;

/// Whether the bookmarks of `doc` can be read by code that calls itself for
/// each level: not too deep, and with no item in two places, which could hide
/// a deeper path. Such a file would otherwise overflow the stack.
pub(crate) fn is_safe_to_nest(doc: &PdfDocument) -> Result<bool, Error> {
    let Some(root) = get_dict(&doc.catalog()?, "Outlines")? else { return Ok(true) };
    let mut seen = HashSet::new();
    let mut waiting: Vec<(PdfObject, usize)> =
        get_dict(&root, "First")?.map(|first| (first, 1)).into_iter().collect();
    while let Some((item, depth)) = waiting.pop() {
        if depth > MAX_OUTLINE_DEPTH || number(&item)?.is_some_and(|num| !seen.insert(num)) {
            return Ok(false);
        }
        waiting.extend(get_dict(&item, "Next")?.map(|next| (next, depth)));
        waiting.extend(get_dict(&item, "First")?.map(|first| (first, depth + 1)));
    }
    Ok(true)
}

struct Node {
    num: i32,
    dict: PdfObject,
    parent: usize,
    children: Vec<usize>,
    open: bool,
}

/// All bookmarks of the result. The first node is the outline root, and
/// parents always come before their children.
pub(crate) struct Outline {
    nodes: Vec<Node>,
}

impl Outline {
    pub fn new(doc: &mut PdfDocument) -> Result<Self, Error> {
        let mut dict = doc.new_dict()?;
        dict.dict_put("Type", PdfObject::new_name("Outlines")?)?;
        let num = doc.create_object()?.as_indirect()?;
        Ok(Self { nodes: vec![Node { num, dict, parent: 0, children: Vec::new(), open: true }] })
    }

    fn add(&mut self, doc: &mut PdfDocument, parent: usize, dict: PdfObject, open: bool) -> Result<usize, Error> {
        let num = doc.create_object()?.as_indirect()?;
        let index = self.nodes.len();
        self.nodes.push(Node { num, dict, parent, children: Vec::new(), open });
        self.nodes[parent].children.push(index);
        Ok(index)
    }

    /// Adds the bookmark of one file, closed, and copies the ones it has.
    pub fn add_file(&mut self, copier: &mut Copier, title: &str) -> Step<()> {
        let mut dict = copier.dst.new_dict()?;
        dict.dict_put("Title", PdfObject::new_string(title)?)?;
        dict.dict_put("Dest", top_of_first_page(copier)?)?;
        let file = self.add(copier.dst, 0, dict, false)?;

        let Some(root) = get_dict(&copier.src.catalog()?, "Outlines")? else { return Ok(()) };
        let mut seen = HashSet::new();
        let mut lists = Vec::new();
        lists.extend(get_dict(&root, "First")?.map(|first| (first, file)));
        while let Some((first, parent)) = lists.pop() {
            let mut next = Some(first);
            while let Some(item) = next {
                if number(&item)?.is_some_and(|num| !seen.insert(num)) {
                    break;
                }
                let dict = copy_item(copier, &item)?;
                let open = get(&item, "Count")?.map_or(Ok(0), |count| count.as_int())? > 0;
                let index = self.add(copier.dst, parent, dict, open)?;
                lists.extend(get_dict(&item, "First")?.map(|first| (first, index)));
                next = get_dict(&item, "Next")?;
            }
        }
        Ok(())
    }

    /// Copies only bookmarks that target pages included in `copier` (or
    /// external actions), promoting surviving children of dropped bookmarks.
    pub fn add_selected(&mut self, copier: &mut Copier) -> Step<()> {
        let Some(root) = get_dict(&copier.src.catalog()?, "Outlines")? else { return Ok(()) };
        let Some(first) = get_dict(&root, "First")? else { return Ok(()) };
        let mut seen = HashSet::new();
        let kept = filter_siblings(copier, first, &mut seen, 0)?;
        self.insert_filtered(copier, 0, kept)
    }

    fn insert_filtered(
        &mut self,
        copier: &mut Copier,
        parent: usize,
        items: Vec<FilteredBookmark>,
    ) -> Step<()> {
        for bookmark in items {
            let dict = copy_item(copier, &bookmark.item)?;
            let index = self.add(copier.dst, parent, dict, bookmark.open)?;
            self.insert_filtered(copier, index, bookmark.children)?;
        }
        Ok(())
    }

    /// Writes the outline only when at least one bookmark survived; otherwise
    /// removes the empty root object so `/Outlines` is omitted.
    pub fn write_if_non_empty(self, doc: &mut PdfDocument) -> Result<(), Error> {
        if self.nodes.len() > 1 {
            self.write(doc)
        } else {
            doc.delete_object(self.nodes[0].num)
        }
    }

    /// Links the items to each other and to the catalog.
    pub fn write(mut self, doc: &PdfDocument) -> Result<(), Error> {
        let reference = |num: i32| doc.new_indirect(num, 0);
        let mut visible = vec![0; self.nodes.len()];
        for index in (0..self.nodes.len()).rev() {
            let children = std::mem::take(&mut self.nodes[index].children);
            for (position, &child) in children.iter().enumerate() {
                visible[index] += 1 + if self.nodes[child].open { visible[child] } else { 0 };
                let nums = |at: usize| children.get(at).map(|&sibling| self.nodes[sibling].num);
                let previous = position.checked_sub(1).and_then(nums);
                let next = nums(position + 1);
                let child = &mut self.nodes[child].dict;
                if let Some(num) = previous {
                    child.dict_put("Prev", reference(num)?)?;
                }
                if let Some(num) = next {
                    child.dict_put("Next", reference(num)?)?;
                }
            }
            if let (Some(&first), Some(&last)) = (children.first(), children.last()) {
                let (first, last) = (self.nodes[first].num, self.nodes[last].num);
                let node = &mut self.nodes[index];
                node.dict.dict_put("First", reference(first)?)?;
                node.dict.dict_put("Last", reference(last)?)?;
                let count = if node.open { visible[index] } else { -visible[index] };
                node.dict.dict_put("Count", PdfObject::new_int(count)?)?;
            }
        }
        for index in 0..self.nodes.len() {
            if index > 0 {
                let parent = self.nodes[self.nodes[index].parent].num;
                self.nodes[index].dict.dict_put("Parent", reference(parent)?)?;
            }
            reference(self.nodes[index].num)?.write_object(&self.nodes[index].dict)?;
        }
        doc.catalog()?.dict_put("Outlines", reference(self.nodes[0].num)?)
    }
}

enum BookmarkTarget {
    InPart,
    OutsidePart,
    External,
    Container,
}

struct FilteredBookmark {
    item: PdfObject,
    open: bool,
    /// Whether this bookmark or any descendant targets a page inside the part.
    targets_part: bool,
    children: Vec<FilteredBookmark>,
}

fn classify_bookmark(copier: &mut Copier, item: &PdfObject) -> Result<BookmarkTarget, Error> {
    if let Some(dest) = get(item, "Dest")? {
        return Ok(if copier.dest_in_part(&dest)? {
            BookmarkTarget::InPart
        } else {
            BookmarkTarget::OutsidePart
        });
    }
    if let Some(action) = get_dict(item, "A")? {
        let is_goto = get(&action, "S")?.map_or(Ok(false), |s| is_name(&s, "GoTo"))?;
        if is_goto {
            let in_part = match get(&action, "D")? {
                Some(dest) => copier.dest_in_part(&dest)?,
                None => false,
            };
            return Ok(if in_part { BookmarkTarget::InPart } else { BookmarkTarget::OutsidePart });
        }
        return Ok(BookmarkTarget::External);
    }
    Ok(BookmarkTarget::Container)
}

fn filter_siblings(
    copier: &mut Copier,
    first: PdfObject,
    seen: &mut HashSet<i32>,
    depth: usize,
) -> Step<Vec<FilteredBookmark>> {
    if depth >= MAX_OUTLINE_DEPTH {
        return Ok(Vec::new());
    }
    let mut kept = Vec::new();
    let mut next = Some(first);
    while let Some(item) = next {
        if number(&item)?.is_some_and(|num| !seen.insert(num)) {
            break;
        }
        let target = classify_bookmark(copier, &item)?;
        let open = get(&item, "Count")?.map_or(Ok(0), |count| count.as_int())? > 0;
        let children = match get_dict(&item, "First")? {
            Some(child) => filter_siblings(copier, child, seen, depth + 1)?,
            None => Vec::new(),
        };
        let child_targets_part = children.iter().any(|c| c.targets_part);
        match target {
            BookmarkTarget::InPart => {
                kept.push(FilteredBookmark {
                    item: item.clone(),
                    open,
                    targets_part: true,
                    children,
                });
            }
            BookmarkTarget::External => {
                kept.push(FilteredBookmark {
                    item: item.clone(),
                    open,
                    targets_part: child_targets_part,
                    children,
                });
            }
            BookmarkTarget::OutsidePart => {
                // Only promote descendants that actually target pages in this part;
                // external links nested under an excluded section stay excluded.
                kept.extend(children.into_iter().filter(|c| c.targets_part));
            }
            BookmarkTarget::Container => {
                if !children.is_empty() {
                    kept.push(FilteredBookmark {
                        item: item.clone(),
                        open,
                        targets_part: child_targets_part,
                        children,
                    });
                }
            }
        }
        next = get_dict(&item, "Next")?;
    }
    Ok(kept)
}

fn copy_item(copier: &mut Copier, item: &PdfObject) -> Step<PdfObject> {
    let mut dict = copier.dst.new_dict()?;
    let title = match get(item, "Title")? {
        Some(title) if title.is_string()? => copier.copy_value(title, 0)?,
        _ => PdfObject::new_string("")?,
    };
    dict.dict_put("Title", title)?;
    if let Some(dest) = get(item, "Dest")? {
        let dest = copier.copy_dest(dest, 0)?;
        dict.dict_put("Dest", dest)?;
    }
    for key in ["A", "C", "F"] {
        if let Some(value) = get(item, key)? {
            let value = copier.copy_value(value, 0)?;
            dict.dict_put(key, value)?;
        }
    }
    Ok(dict)
}

/// `[page /XYZ left top null]`, for the corner the reader sees on top.
fn top_of_first_page(copier: &mut Copier) -> Step<PdfObject> {
    let page = copier.src.find_page(0)?;
    let attribute = |key: &str| -> Result<Option<PdfObject>, Error> {
        Ok(match get(&page, key)? {
            Some(value) => Some(value),
            None => inherited(&page, key)?.map(|(_, value)| value),
        })
    };
    let mut sides = [0.0, 0.0, 612.0, 792.0];
    if let Some(area) = attribute("CropBox")?.map_or_else(|| attribute("MediaBox"), |area| Ok(Some(area)))? {
        let values = items(&area)?.iter().map(PdfObject::as_float).collect::<Result<Vec<_>, _>>()?;
        if let [x0, y0, x1, y1] = values[..] {
            sides = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
        }
    }
    let [left, bottom, right, top] = sides;
    let rotate = attribute("Rotate")?.map_or(Ok(0), |rotate| rotate.as_int())?;
    let (x, y) = match rotate.rem_euclid(360) {
        90 => (left, bottom),
        180 => (right, bottom),
        270 => (right, top),
        _ => (left, top),
    };
    let mut dest = copier.dst.new_array()?;
    dest.array_push(copier.dst.new_indirect(copier.pages[0], 0)?)?;
    dest.array_push(PdfObject::new_name("XYZ")?)?;
    dest.array_push(PdfObject::new_real(x)?)?;
    dest.array_push(PdfObject::new_real(y)?)?;
    dest.array_push(PdfObject::new_null())?;
    Ok(dest)
}
