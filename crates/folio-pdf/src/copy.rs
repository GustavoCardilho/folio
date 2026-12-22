//! Copies what the pages of one source PDF reach into the merged document.
//!
//! MuPDF's `pdf_graft_mapped_object` recurses through references and nests one
//! `fz_try` per level; its exception stack is small, so pages that link to each
//! other in a chain can overflow it. Here a reference only reserves an object
//! number in the result and joins a queue, so the depth never grows with the
//! document.

use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::{Buffer, Error};

/// Arrays and dictionaries nested directly inside each other, beyond any real PDF.
const MAX_NESTING: usize = 200;
/// References that only lead to another reference, one after the other.
const MAX_ALIASES: usize = 10;
/// Ancestors searched for an inherited page attribute.
const MAX_TREE_DEPTH: usize = 256;
/// `FZ_ERROR_SYSTEM`: the disk or the memory failed, not the document.
const SYSTEM_ERROR: i32 = 2;

pub(crate) enum Stop {
    Cancelled,
    Backend(Error),
}

impl From<Error> for Stop {
    fn from(err: Error) -> Self {
        Self::Backend(err)
    }
}

pub(crate) type Step<T> = Result<T, Stop>;

/// The read that runs into damage fails, but MuPDF keeps or repairs what it can,
/// and the next one may succeed.
fn retry<T>(read: impl Fn() -> Result<T, Error>) -> Result<T, Error> {
    read().or_else(|_| read())
}

/// Reads something that may be broken: `None` instead of an error, unless the
/// failure is not the document's fault.
fn lenient<T>(read: impl Fn() -> Result<Option<T>, Error>) -> Result<Option<T>, Error> {
    match retry(read) {
        Err(Error::MuPdf(err)) if err.code == SYSTEM_ERROR => Err(Error::MuPdf(err)),
        Err(_) => Ok(None),
        ok => ok,
    }
}

pub(crate) fn get(dict: &PdfObject, key: &str) -> Result<Option<PdfObject>, Error> {
    lenient(|| dict.get_dict(key))
}

pub(crate) fn get_dict(dict: &PdfObject, key: &str) -> Result<Option<PdfObject>, Error> {
    Ok(match get(dict, key)? {
        Some(value) if value.is_dict()? => Some(value),
        _ => None,
    })
}

/// The items of the array under `key`; empty when there is none.
pub(crate) fn get_items(dict: &PdfObject, key: &str) -> Result<Vec<PdfObject>, Error> {
    match get(dict, key)? {
        Some(array) => items(&array),
        None => Ok(Vec::new()),
    }
}

pub(crate) fn items(array: &PdfObject) -> Result<Vec<PdfObject>, Error> {
    if !array.is_array()? {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for index in 0..i32::try_from(array.len()?)? {
        found.push(lenient(|| array.get_array(index))?.unwrap_or_else(PdfObject::new_null));
    }
    Ok(found)
}

pub(crate) struct Entry {
    pub name: Vec<u8>,
    pub key: PdfObject,
    pub value: PdfObject,
}

pub(crate) fn entries(dict: &PdfObject) -> Result<Vec<Entry>, Error> {
    let len = i32::try_from(dict.dict_len()?)?;
    let mut found = Vec::with_capacity(len as usize);
    for index in 0..len {
        if let (Some(key), Some(value)) = (dict.get_dict_key(index)?, dict.get_dict_val(index)?) {
            found.push(Entry { name: key.as_name()?, key, value });
        }
    }
    Ok(found)
}

pub(crate) fn is_name(value: &PdfObject, name: &str) -> Result<bool, Error> {
    Ok(value.is_name()? && value.as_name()? == name.as_bytes())
}

pub(crate) fn has_type(dict: &PdfObject, name: &str) -> Result<bool, Error> {
    get(dict, "Type")?.map_or(Ok(false), |value| is_name(&value, name))
}

/// The object number behind a reference; `None` for direct objects.
pub(crate) fn number(value: &PdfObject) -> Result<Option<i32>, Error> {
    Ok(if value.is_indirect()? { Some(value.as_indirect()?) } else { None })
}

/// A text string, which unlike `PdfObject::new_string` may hold zero characters.
pub(crate) fn text_string(doc: &PdfDocument, text: &str) -> Result<PdfObject, Error> {
    let bytes: Vec<u8> = std::iter::once(0xFEFF).chain(text.encode_utf16()).flat_map(u16::to_be_bytes).collect();
    byte_string(doc, &bytes)
}

/// A PDF string with exactly these bytes (`PdfObject::new_string` takes text).
fn byte_string(doc: &PdfDocument, bytes: &[u8]) -> Result<PdfObject, Error> {
    let hex: String = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
    doc.new_object_from_str(&format!("<{hex}>"))
}

/// A signature's value, as opposed to the value of any other field.
pub(crate) fn is_signature(value: &PdfObject) -> Result<bool, Error> {
    Ok(value.is_dict()?
        && (get(value, "ByteRange")?.is_some()
            || has_type(value, "Sig")?
            || has_type(value, "DocTimeStamp")?))
}

pub(crate) struct Copier<'a> {
    pub src: &'a PdfDocument,
    pub dst: &'a mut PdfDocument,
    cancel: &'a AtomicBool,
    /// Object number in the source -> in the result.
    copied: HashMap<i32, i32>,
    queue: VecDeque<(i32, i32)>,
    /// 0-based page indices in the source, in output page order.
    source_pages: Vec<i32>,
    /// 0-based page index in the source -> object number of its first copy.
    src_page_to_dst: HashMap<i32, i32>,
    /// Object numbers of included pages in the source.
    included_page_objs: HashSet<i32>,
    /// Object numbers of the copied pages, in page order.
    pub pages: Vec<i32>,
    /// Named destinations of the source, loaded when the first link needs them.
    dests: Option<HashMap<Vec<u8>, Rc<PdfObject>>>,
    /// Form fonts renamed because another file already uses the name.
    pub fonts: HashMap<Vec<u8>, String>,
    /// Whether a digital signature was left behind.
    pub signed: bool,
}

impl<'a> Copier<'a> {
    /// Registers every page before anything is copied, so that whatever refers
    /// to a page ends up pointing at its copy.
    pub fn new(
        src: &'a PdfDocument,
        page_count: u32,
        dst: &'a mut PdfDocument,
        cancel: &'a AtomicBool,
    ) -> Step<Self> {
        let count = i32::try_from(page_count).map_err(Error::from)?;
        let indices: Vec<i32> = (0..count).collect();
        Self::new_pages(src, &indices, dst, cancel)
    }

    /// Registers a selected list of 0-based source page indices in output order.
    pub fn new_pages(
        src: &'a PdfDocument,
        page_indices: &[i32],
        dst: &'a mut PdfDocument,
        cancel: &'a AtomicBool,
    ) -> Step<Self> {
        let mut copied = HashMap::new();
        let mut src_page_to_dst = HashMap::new();
        let mut included_page_objs = HashSet::new();
        let mut pages = Vec::with_capacity(page_indices.len());
        for &index in page_indices {
            if cancel.load(Ordering::Relaxed) {
                return Err(Stop::Cancelled);
            }
            let page = retry(|| src.find_page(index))?;
            let copy = dst.create_object()?.as_indirect()?;
            pages.push(copy);
            src_page_to_dst.entry(index).or_insert(copy);
            if let Some(num) = number(&page)? {
                // A page listed twice gets two copies; links go to the first.
                copied.entry(num).or_insert(copy);
                included_page_objs.insert(num);
            }
        }
        Ok(Self {
            src,
            dst,
            cancel,
            copied,
            queue: VecDeque::new(),
            source_pages: page_indices.to_vec(),
            src_page_to_dst,
            included_page_objs,
            pages,
            dests: None,
            fonts: HashMap::new(),
            signed: false,
        })
    }

    pub fn source_pages(&self) -> &[i32] {
        &self.source_pages
    }

    pub fn is_included_page_obj(&self, num: i32) -> bool {
        self.included_page_objs.contains(&num)
    }

    /// Reserves a destination object number for `src_num` without queuing it
    /// for automatic copying, so the caller can write a filtered replacement.
    pub fn reserve(&mut self, src_num: i32) -> Result<i32, Error> {
        if let Some(&copy) = self.copied.get(&src_num) {
            return Ok(copy);
        }
        let copy = self.dst.create_object()?.as_indirect()?;
        self.copied.insert(src_num, copy);
        Ok(copy)
    }

    /// Whether `dest` targets one of the pages included in this copier.
    pub fn dest_in_part(&mut self, dest: &PdfObject) -> Result<bool, Error> {
        let name = if dest.is_name()? {
            Some(dest.as_name()?)
        } else if dest.is_string()? {
            Some(dest.as_bytes()?)
        } else {
            None
        };
        let named = match name {
            Some(name) => self.named_dest(&name)?,
            None => None,
        };
        let explicit = match &named {
            Some(array) => array.as_ref(),
            None if dest.is_array()? => dest,
            None => return Ok(false),
        };
        let Some(first) = items(explicit)?.into_iter().next() else {
            return Ok(false);
        };
        if first.is_int()? && !first.is_indirect()? {
            return Ok(self.src_page_to_dst.contains_key(&first.as_int()?));
        }
        if let Some(num) = number(&first)? {
            let Some(resolved) = self.follow_aliases(num)? else {
                return Ok(false);
            };
            return Ok(self.included_page_objs.contains(&resolved));
        }
        Ok(false)
    }

    pub fn copy_pages(&mut self) -> Step<()> {
        let mut shared_resources = HashMap::new();
        for index in 0..self.pages.len() {
            self.check_cancelled()?;
            let src_index = self.source_pages[index];
            let page = retry(|| self.src.find_page(src_index))?;
            self.copy_page(&page, self.pages[index], &mut shared_resources)?;
            // One page at a time keeps the queue short.
            self.drain()?;
        }
        Ok(())
    }

    fn copy_page(&mut self, page: &PdfObject, num: i32, shared: &mut HashMap<i32, i32>) -> Step<()> {
        let mut copy = self.dst.new_dict()?;
        for entry in entries(page)? {
            // The page gets a new parent in `page_tree`.
            if !matches!(entry.name.as_slice(), b"Parent" | b"StructParents") {
                let value = self.copy_value(entry.value, 0)?;
                copy.dict_put(entry.key, value)?;
            }
        }
        copy.dict_put("Type", PdfObject::new_name("Page")?)?;

        for key in ["Resources", "MediaBox", "CropBox", "Rotate"] {
            if get(page, key)?.is_some() {
                continue;
            }
            let Some((owner, value)) = inherited(page, key)? else { continue };
            let value = match owner {
                // Written once for all the pages below that node.
                Some(owner) if key == "Resources" && !value.is_indirect()? => {
                    let resources = match shared.get(&owner) {
                        Some(&num) => num,
                        None => {
                            let copy = self.copy_value(value, 0)?;
                            let num = self.dst.add_object(&copy)?.as_indirect()?;
                            shared.insert(owner, num);
                            num
                        }
                    };
                    self.dst.new_indirect(resources, 0)?
                }
                _ => self.copy_value(value, 0)?,
            };
            copy.dict_put(key, value)?;
        }
        if copy.get_dict("MediaBox")?.is_none() {
            // Required by the format; Letter is what MuPDF assumes.
            copy.dict_put("MediaBox", self.dst.new_object_from_str("[0 0 612 792]")?)?;
        }
        self.dst.new_indirect(num, 0)?.write_object(&copy)?;
        Ok(())
    }

    /// Copies everything that was referred to and not copied yet.
    pub fn drain(&mut self) -> Step<()> {
        while let Some((from, to)) = self.queue.pop_front() {
            self.check_cancelled()?;
            self.copy_object(from, to)?;
        }
        Ok(())
    }

    fn check_cancelled(&self) -> Step<()> {
        if self.cancel.load(Ordering::Relaxed) { Err(Stop::Cancelled) } else { Ok(()) }
    }

    fn copy_object(&mut self, from: i32, to: i32) -> Step<()> {
        let source = self.src.new_indirect(from, 0)?;
        let mut target = self.dst.new_indirect(to, 0)?;
        let object = match lenient(|| source.resolve())? {
            Some(object) if !leads_out_of_the_pages(&object)? => object,
            _ => {
                target.write_object(&PdfObject::new_null())?;
                return Ok(());
            }
        };
        if !lenient(|| source.is_stream().map(Some))?.unwrap_or(false) {
            let copy = self.copy_value(object, 0)?;
            target.write_object(&copy)?;
            return Ok(());
        }
        match lenient(|| source.read_raw_stream().map(Some))? {
            Some(data) => {
                let copy = self.copy_dict(&object, true, 0)?;
                target.write_object(&copy)?;
                target.write_raw_stream_buffer(&Buffer::from_bytes(&data)?)?;
            }
            None => target.write_object(&PdfObject::new_null())?,
        }
        Ok(())
    }

    /// Copies a value; references are followed later, by [`Self::drain`].
    pub fn copy_value(&mut self, value: PdfObject, depth: usize) -> Step<PdfObject> {
        if value.is_indirect()? {
            let num = value.as_indirect()?;
            return Ok(self.reference(num)?);
        }
        if value.is_dict()? {
            if depth >= MAX_NESTING {
                return Ok(PdfObject::new_null());
            }
            return self.copy_dict(&value, false, depth);
        }
        if value.is_array()? {
            if depth >= MAX_NESTING {
                return Ok(PdfObject::new_null());
            }
            let mut copy = self.dst.new_array()?;
            for item in items(&value)? {
                let item = self.copy_value(item, depth + 1)?;
                copy.array_push(item)?;
            }
            return Ok(copy);
        }
        // Numbers, names and strings do not belong to a document.
        Ok(value)
    }

    fn follow_aliases(&self, num: i32) -> Result<Option<i32>, Error> {
        if num <= 0 {
            return Ok(None);
        }
        let mut target = num;
        for hops in 0.. {
            let object = self.src.new_indirect(target, 0)?;
            match lenient(|| object.resolve())? {
                Some(next) if next.is_indirect()? && hops < MAX_ALIASES => target = next.as_indirect()?,
                Some(next) if next.is_indirect()? => return Ok(None),
                _ => break,
            }
        }
        Ok(Some(target))
    }

    fn reference(&mut self, num: i32) -> Result<PdfObject, Error> {
        if num <= 0 {
            return Ok(PdfObject::new_null());
        }
        if let Some(&copy) = self.copied.get(&num) {
            return self.dst.new_indirect(copy, 0);
        }
        // An object cannot consist of a reference: use the one it leads to.
        let Some(target) = self.follow_aliases(num)? else {
            return Ok(PdfObject::new_null());
        };
        if target != num {
            let copy = self.reference(target)?;
            self.copied.extend(number(&copy)?.map(|copy| (num, copy)));
            return Ok(copy);
        }
        let copy = self.dst.create_object()?;
        let copy_num = copy.as_indirect()?;
        self.copied.insert(num, copy_num);
        self.queue.push_back((num, copy_num));
        Ok(copy)
    }

    fn copy_dict(&mut self, dict: &PdfObject, is_stream: bool, depth: usize) -> Step<PdfObject> {
        let entries = entries(dict)?;
        let has = |key: &[u8], name: &str| -> Result<bool, Error> {
            entries
                .iter()
                .find(|entry| entry.name == key)
                .map_or(Ok(false), |entry| is_name(&entry.value, name))
        };
        let goto = has(b"S", "GoTo")?;
        let link = has(b"Subtype", "Link")?;
        // Only fields look fonts up in the form; a free text does so in its page.
        let form_fonts = !self.fonts.is_empty()
            && (has(b"Subtype", "Widget")? || !entries.iter().any(|entry| entry.name == b"Subtype"));

        let mut copy = self.dst.new_dict_with_capacity(i32::try_from(entries.len()).map_err(Error::from)?)?;
        for Entry { name, key, value } in entries {
            let value = match name.as_slice() {
                // Written along with the stream.
                b"Length" if is_stream => continue,
                // The structure tree belongs to the source document as a whole.
                b"StructParent" | b"StructParents" => continue,
                b"SD" if goto => continue,
                b"D" if goto => self.copy_dest(value, depth + 1)?,
                b"Dest" if link => self.copy_dest(value, depth + 1)?,
                b"V" if is_signature(&value)? => {
                    self.signed = true;
                    continue;
                }
                b"DA" if form_fonts && value.is_string()? => self.copy_appearance(&value)?,
                _ => self.copy_value(value, depth + 1)?,
            };
            copy.dict_put(key, value)?;
        }
        Ok(copy)
    }

    /// Copies a link target. Names become explicit, because two files may use
    /// the same name for different places.
    pub fn copy_dest(&mut self, dest: PdfObject, depth: usize) -> Step<PdfObject> {
        let name = if dest.is_name()? {
            Some(dest.as_name()?)
        } else if dest.is_string()? {
            Some(dest.as_bytes()?)
        } else {
            None
        };
        let named = match name {
            Some(name) => self.named_dest(&name)?,
            None => None,
        };
        let explicit = match &named {
            Some(array) => array.as_ref(),
            None if dest.is_array()? => &dest,
            None => return self.copy_value(dest, depth),
        };

        let mut copy = self.dst.new_array()?;
        for (index, item) in items(explicit)?.into_iter().enumerate() {
            let item = if index == 0 && item.is_int()? && !item.is_indirect()? {
                // A page index, which only made sense in the source.
                match self.src_page_to_dst.get(&item.as_int()?) {
                    Some(&page) => self.dst.new_indirect(page, 0)?,
                    None => PdfObject::new_null(),
                }
            } else {
                self.copy_value(item, depth + 1)?
            };
            copy.array_push(item)?;
        }
        Ok(copy)
    }

    fn named_dest(&mut self, name: &[u8]) -> Result<Option<Rc<PdfObject>>, Error> {
        if self.dests.is_none() {
            self.dests = Some(load_dests(self.src)?);
        }
        Ok(self.dests.as_ref().and_then(|dests| dests.get(name)).cloned())
    }

    /// Copies a default appearance (`/Helv 12 Tf 0 g`), following renamed fonts.
    pub fn copy_appearance(&self, value: &PdfObject) -> Result<PdfObject, Error> {
        byte_string(self.dst, &rename_fonts(&value.as_bytes()?, &self.fonts))
    }
}

/// The page tree, the catalog and pages that are not in the tree: following
/// them would drag the rest of the source document along.
fn leads_out_of_the_pages(object: &PdfObject) -> Result<bool, Error> {
    if object.is_indirect()? || !object.is_dict()? {
        return Ok(false);
    }
    Ok(match get(object, "Type")? {
        Some(value) if value.is_name()? => {
            matches!(value.as_name()?.as_slice(), b"Page" | b"Pages" | b"Catalog")
        }
        _ => false,
    })
}

/// An attribute set on an ancestor of the page, with that ancestor's number.
pub(crate) fn inherited(page: &PdfObject, key: &str) -> Result<Option<(Option<i32>, PdfObject)>, Error> {
    let mut node = get_dict(page, "Parent")?;
    for _ in 0..MAX_TREE_DEPTH {
        let Some(current) = node else { break };
        if let Some(value) = get(&current, key)? {
            return Ok(Some((number(&current)?, value)));
        }
        node = get_dict(&current, "Parent")?;
    }
    Ok(None)
}

fn load_dests(src: &PdfDocument) -> Result<HashMap<Vec<u8>, Rc<PdfObject>>, Error> {
    let mut dests = HashMap::new();
    let mut add = |name: Vec<u8>, value: PdfObject| -> Result<(), Error> {
        let value = if value.is_dict()? { get(&value, "D")? } else { Some(value) };
        if let Some(value) = value {
            if value.is_array()? {
                dests.entry(name).or_insert_with(|| Rc::new(value));
            }
        }
        Ok(())
    };

    let catalog = src.catalog()?;
    if let Some(tree) = get_dict(&catalog, "Names")?.map(|names| get_dict(&names, "Dests")).transpose()?.flatten() {
        let mut seen = HashSet::new();
        let mut nodes = vec![tree];
        while let Some(node) = nodes.pop() {
            if !node.is_dict()? || number(&node)?.is_some_and(|num| !seen.insert(num)) {
                continue;
            }
            let mut pairs = get_items(&node, "Names")?.into_iter();
            while let (Some(name), Some(value)) = (pairs.next(), pairs.next()) {
                if name.is_string()? {
                    add(name.as_bytes()?, value)?;
                }
            }
            nodes.extend(get_items(&node, "Kids")?);
        }
    }
    // PDF 1.1 style: a plain dictionary in the catalog.
    if let Some(dict) = get_dict(&catalog, "Dests")? {
        for entry in entries(&dict)? {
            add(entry.name, entry.value)?;
        }
    }
    Ok(dests)
}

fn rename_fonts(appearance: &[u8], renamed: &HashMap<Vec<u8>, String>) -> Vec<u8> {
    let ends_name = |byte: &u8| byte.is_ascii_whitespace() || b"/[]()<>{}%\0".contains(byte);
    let mut result = Vec::with_capacity(appearance.len());
    let mut rest = appearance;
    while let Some((&first, tail)) = rest.split_first() {
        result.push(first);
        rest = tail;
        if first == b'/' {
            let (name, after) = tail.split_at(tail.iter().position(ends_name).unwrap_or(tail.len()));
            match renamed.get(name) {
                Some(new_name) => result.extend_from_slice(new_name.as_bytes()),
                None => result.extend_from_slice(name),
            }
            rest = after;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_only_the_whole_font_name() {
        let renamed = HashMap::from([(b"F1".to_vec(), "FolioF1".to_string())]);
        assert_eq!(rename_fonts(b"0 g /F1 12 Tf", &renamed), b"0 g /FolioF1 12 Tf");
        assert_eq!(rename_fonts(b"/F12 9 Tf /F1", &renamed), b"/F12 9 Tf /FolioF1");
    }
}
