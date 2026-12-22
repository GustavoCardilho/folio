//! Form fields of all files in a single form.

use std::collections::{HashMap, HashSet};

use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::Error;

use crate::copy::{
    entries, get, get_dict, get_items, is_name, is_signature, number, text_string, Copier, Entry, Step,
};

const MAX_FIELD_DEPTH: usize = 256;

/// What to change in a copied field once its object exists.
pub(crate) struct Patch {
    field: i32,
    key: &'static str,
    value: PdfObject,
}

pub(crate) struct Forms {
    fields: PdfObject,
    calculation_order: PdfObject,
    resources: PdfObject,
    /// Font names in use, with what identifies it when it is a standard one.
    fonts: HashMap<Vec<u8>, Option<String>>,
    renamed_fonts: usize,
    /// Names of top-level fields in use, with the last suffix given to each.
    names: HashMap<String, u32>,
    need_appearances: bool,
}

impl Forms {
    pub fn new(doc: &PdfDocument) -> Result<Self, Error> {
        Ok(Self {
            fields: doc.new_array()?,
            calculation_order: doc.new_array()?,
            resources: doc.new_dict()?,
            fonts: HashMap::new(),
            renamed_fonts: 0,
            names: HashMap::new(),
            need_appearances: false,
        })
    }

    /// Adds the fields of one file. Call before copying its pages, whose
    /// widgets must follow renamed fonts, and [`apply`] the result after.
    pub fn add_file(&mut self, copier: &mut Copier) -> Step<Vec<Patch>> {
        let Some(form) = get_dict(&copier.src.catalog()?, "AcroForm")? else { return Ok(Vec::new()) };
        let fields = get_items(&form, "Fields")?;
        if fields.is_empty() {
            return Ok(Vec::new());
        }
        self.add_resources(copier, &form)?;

        // Defaults of the whole form move to its fields: each file has its own.
        let appearance = match get(&form, "DA")? {
            Some(value) if value.is_string()? => Some(value),
            _ => None,
        };
        let alignment = get(&form, "Q")?.map_or(Ok(0), |value| value.as_int())?;

        let mut patches = Vec::new();
        let mut named = Vec::new();
        let mut unnamed = Vec::new();
        let mut seen = HashSet::new();
        for field in fields {
            if !field.is_dict()? || number(&field)?.is_some_and(|num| !seen.insert(num)) {
                continue;
            }
            let name = field_name(&field)?;
            if name.is_none() {
                unnamed.extend(get_items(&field, "Kids")?);
            }
            let own_appearance = get(&field, "DA")?.is_some();
            let own_alignment = get(&field, "Q")?.is_some();
            let mut copy = copier.copy_value(field, 0)?;
            if !copy.is_indirect()? {
                copy = copier.dst.add_object(&copy)?;
            }
            let num = copy.as_indirect()?;
            if let (false, Some(value)) = (own_appearance, &appearance) {
                patches.push(Patch { field: num, key: "DA", value: copier.copy_appearance(value)? });
            }
            if !own_alignment && alignment != 0 {
                patches.push(Patch { field: num, key: "Q", value: PdfObject::new_int(alignment)? });
            }
            named.extend(name.map(|name| (num, name)));
            self.fields.array_push(copy)?;
        }
        // A group without a name does not count in the names of its fields.
        while let Some(field) = unnamed.pop() {
            let Some(num) = number(&field)? else { continue };
            if !field.is_dict()? || !seen.insert(num) {
                continue;
            }
            match field_name(&field)? {
                Some(name) => named.push((copier.copy_value(field, 0)?.as_indirect()?, name)),
                None => unnamed.extend(get_items(&field, "Kids")?),
            }
        }
        self.rename_clashing(copier.dst, named, &mut patches)?;

        for field in get_items(&form, "CO")? {
            if field.is_indirect()? && field.is_dict()? {
                self.calculation_order.array_push(copier.copy_value(field, 0)?)?;
            }
        }
        if let Some(value) = get(&form, "NeedAppearances")? {
            self.need_appearances |= value.is_bool()? && value.as_bool()?;
        }
        Ok(patches)
    }

    /// Adds only the form fields whose widgets appear on the pages selected in
    /// `copier`, filtering parent `/Kids` arrays so widgets from excluded pages
    /// are never copied.
    pub fn add_selected(&mut self, copier: &mut Copier) -> Step<Vec<Patch>> {
        let Some(form) = get_dict(&copier.src.catalog()?, "AcroForm")? else { return Ok(Vec::new()) };
        let fields = get_items(&form, "Fields")?;
        if fields.is_empty() {
            return Ok(Vec::new());
        }

        let included_annots = collect_included_annots(copier)?;
        let mut seen = HashSet::new();
        let mut kept_nums = HashSet::new();
        let mut surviving = Vec::new();
        for field in fields {
            if !field.is_dict()? {
                continue;
            }
            if let Some(filtered) =
                filter_field(copier, field, &included_annots, &mut seen, &mut kept_nums, 0)?
            {
                surviving.push(filtered);
            }
        }
        if surviving.is_empty() {
            return Ok(Vec::new());
        }

        self.add_resources(copier, &form)?;
        let appearance = match get(&form, "DA")? {
            Some(value) if value.is_string()? => Some(value),
            _ => None,
        };
        let alignment = get(&form, "Q")?.map_or(Ok(0), |value| value.as_int())?;

        let mut patches = Vec::new();
        for filtered in surviving {
            let own_appearance = get(&filtered.obj, "DA")?.is_some();
            let own_alignment = get(&filtered.obj, "Q")?.is_some();
            let mut copy = copy_filtered_field(copier, filtered)?;
            if !copy.is_indirect()? {
                copy = copier.dst.add_object(&copy)?;
            }
            let num = copy.as_indirect()?;
            if let (false, Some(value)) = (own_appearance, &appearance) {
                patches.push(Patch { field: num, key: "DA", value: copier.copy_appearance(value)? });
            }
            if !own_alignment && alignment != 0 {
                patches.push(Patch { field: num, key: "Q", value: PdfObject::new_int(alignment)? });
            }
            self.fields.array_push(copy)?;
        }

        for field in get_items(&form, "CO")? {
            if let Some(num) = number(&field)? {
                if kept_nums.contains(&num) && field.is_dict()? {
                    self.calculation_order.array_push(copier.copy_value(field, 0)?)?;
                }
            }
        }
        if let Some(value) = get(&form, "NeedAppearances")? {
            self.need_appearances |= value.is_bool()? && value.as_bool()?;
        }
        Ok(patches)
    }

    /// Fields with the same name are one field with one value, so a name used
    /// by an earlier file gets a suffix. Within a file, equal names stay equal.
    fn rename_clashing(
        &mut self,
        doc: &PdfDocument,
        named: Vec<(i32, String)>,
        patches: &mut Vec<Patch>,
    ) -> Result<(), Error> {
        let own: HashSet<String> = named.iter().map(|(_, name)| name.clone()).collect();
        let mut renamed = HashMap::new();
        for name in &own {
            let Some(suffix) = self.names.get_mut(name) else { continue };
            let mut suffix_now = *suffix;
            let new_name = loop {
                suffix_now += 1;
                let candidate = format!("{name}_{suffix_now}");
                if !own.contains(&candidate) && !self.names.contains_key(&candidate) {
                    break candidate;
                }
            };
            self.names.insert(name.clone(), suffix_now);
            self.names.insert(new_name.clone(), 1);
            renamed.insert(name.clone(), new_name);
        }
        for (field, name) in named {
            match renamed.get(&name) {
                Some(new_name) => {
                    patches.push(Patch { field, key: "T", value: text_string(doc, new_name)? });
                }
                None => {
                    self.names.entry(name).or_insert(1);
                }
            }
        }
        Ok(())
    }

    /// Joins the resources that default appearances refer to by name.
    fn add_resources(&mut self, copier: &mut Copier, form: &PdfObject) -> Step<()> {
        let Some(resources) = get_dict(form, "DR")? else { return Ok(()) };
        for category in entries(&resources)? {
            if !category.value.is_dict()? {
                continue;
            }
            let is_font = category.name == b"Font";
            let name = String::from_utf8_lossy(&category.name).into_owned();
            let mut merged = match self.resources.get_dict(name.as_str())? {
                Some(merged) => merged,
                None => {
                    self.resources.dict_put(name.as_str(), copier.dst.new_dict()?)?;
                    self.resources.get_dict(name.as_str())?.ok_or(Error::UnexpectedNullPtr)?
                }
            };
            for entry in entries(&category.value)? {
                if !is_font {
                    if merged.get_dict(PdfObject::new_name(&String::from_utf8_lossy(&entry.name))?)?.is_none() {
                        let value = copier.copy_value(entry.value, 0)?;
                        merged.dict_put(entry.key, value)?;
                    }
                    continue;
                }
                let standard = standard_font(&entry.value)?;
                let mut key = entry.key;
                match self.fonts.get(&entry.name) {
                    Some(known) if known.is_some() && *known == standard => continue,
                    Some(_) => {
                        let new_name = loop {
                            self.renamed_fonts += 1;
                            let candidate = format!("FolioF{}", self.renamed_fonts);
                            if !self.fonts.contains_key(candidate.as_bytes()) {
                                break candidate;
                            }
                        };
                        key = PdfObject::new_name(&new_name)?;
                        self.fonts.insert(new_name.clone().into_bytes(), None);
                        copier.fonts.insert(entry.name, new_name);
                    }
                    None => {
                        self.fonts.insert(entry.name, standard);
                    }
                }
                let value = copier.copy_value(entry.value, 0)?;
                merged.dict_put(key, value)?;
            }
        }
        Ok(())
    }

    pub fn write(self, doc: &PdfDocument) -> Result<(), Error> {
        if self.fields.len()? == 0 {
            return Ok(());
        }
        let mut form = doc.new_dict()?;
        form.dict_put("Fields", self.fields)?;
        if self.calculation_order.len()? > 0 {
            form.dict_put("CO", self.calculation_order)?;
        }
        if self.resources.dict_len()? > 0 {
            form.dict_put("DR", self.resources)?;
        }
        if self.need_appearances {
            form.dict_put("NeedAppearances", PdfObject::new_bool(true))?;
        }
        doc.catalog()?.dict_put("AcroForm", form)
    }
}

struct FilteredField {
    obj: PdfObject,
    /// `None` means the subtree is unchanged and can be copied verbatim.
    kids: Option<Vec<FilteredField>>,
}

fn collect_included_annots(copier: &Copier) -> Result<HashSet<i32>, Error> {
    let mut annots = HashSet::new();
    for &src_index in copier.source_pages() {
        let page = copier.src.find_page(src_index)?;
        for annot in get_items(&page, "Annots")? {
            if let Some(num) = number(&annot)? {
                annots.insert(num);
            }
        }
    }
    Ok(annots)
}

fn is_widget_in_part(copier: &Copier, field: &PdfObject, included_annots: &HashSet<i32>) -> Result<bool, Error> {
    if let Some(page_ref) = get(field, "P")? {
        if let Some(page_num) = number(&page_ref)? {
            return Ok(copier.is_included_page_obj(page_num));
        }
    }
    if let Some(num) = number(field)? {
        if included_annots.contains(&num) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn looks_like_widget(field: &PdfObject) -> Result<bool, Error> {
    if get(field, "Subtype")?.map_or(Ok(false), |v| is_name(&v, "Widget"))? {
        return Ok(true);
    }
    Ok(get(field, "P")?.is_some() || get(field, "Rect")?.is_some())
}

fn filter_field(
    copier: &Copier,
    field: PdfObject,
    included_annots: &HashSet<i32>,
    seen: &mut HashSet<i32>,
    kept_nums: &mut HashSet<i32>,
    depth: usize,
) -> Result<Option<FilteredField>, Error> {
    if depth >= MAX_FIELD_DEPTH || !field.is_dict()? {
        return Ok(None);
    }
    let obj_num = number(&field)?;
    if obj_num.is_some_and(|num| !seen.insert(num)) {
        return Ok(None);
    }

    let raw_kids = get_items(&field, "Kids")?;
    if !raw_kids.is_empty() {
        let mut kept_kids = Vec::new();
        let mut any_modified = false;
        for kid in raw_kids {
            if let Some(filtered) =
                filter_field(copier, kid, included_annots, seen, kept_nums, depth + 1)?
            {
                if filtered.kids.is_some() {
                    any_modified = true;
                }
                kept_kids.push(filtered);
            } else {
                any_modified = true;
            }
        }
        let self_widget = looks_like_widget(&field)? && is_widget_in_part(copier, &field, included_annots)?;
        if kept_kids.is_empty() && !self_widget {
            return Ok(None);
        }
        if let Some(num) = obj_num {
            kept_nums.insert(num);
        }
        let kids = if any_modified { Some(kept_kids) } else { None };
        return Ok(Some(FilteredField { obj: field, kids }));
    }

    let keep = if looks_like_widget(&field)? {
        is_widget_in_part(copier, &field, included_annots)?
    } else {
        true
    };
    if !keep {
        return Ok(None);
    }
    if let Some(num) = obj_num {
        kept_nums.insert(num);
    }
    Ok(Some(FilteredField { obj: field, kids: None }))
}

fn copy_filtered_field(copier: &mut Copier, filtered: FilteredField) -> Step<PdfObject> {
    let Some(kids) = filtered.kids else {
        return copier.copy_value(filtered.obj, 0);
    };
    let reserved = match number(&filtered.obj)? {
        Some(num) => Some(copier.reserve(num)?),
        None => None,
    };

    let field_entries = entries(&filtered.obj)?;
    let form_fonts = !copier.fonts.is_empty();
    let mut dict = copier
        .dst
        .new_dict_with_capacity(i32::try_from(field_entries.len()).map_err(Error::from)?)?;
    for Entry { name, key, value } in field_entries {
        match name.as_slice() {
            b"StructParent" | b"StructParents" => continue,
            b"Kids" => {
                let mut copied_kids = copier.dst.new_array()?;
                for kid in kids {
                    let copied = copy_filtered_field(copier, kid)?;
                    copied_kids.array_push(copied)?;
                }
                dict.dict_put(key, copied_kids)?;
                // `kids` moved above; PDF dicts have unique keys.
                break;
            }
            b"V" if is_signature(&value)? => {
                copier.signed = true;
                continue;
            }
            b"DA" if form_fonts && value.is_string()? => {
                let da = copier.copy_appearance(&value)?;
                dict.dict_put(key, da)?;
            }
            _ => {
                let copied = copier.copy_value(value, 1)?;
                dict.dict_put(key, copied)?;
            }
        }
    }

    // Re-add any remaining entries after `Kids` if `Kids` was not last.
    let mut after_kids = false;
    for Entry { name, key, value } in entries(&filtered.obj)? {
        if !after_kids {
            if name.as_slice() == b"Kids" {
                after_kids = true;
            }
            continue;
        }
        match name.as_slice() {
            b"StructParent" | b"StructParents" | b"Kids" => continue,
            b"V" if is_signature(&value)? => {
                copier.signed = true;
                continue;
            }
            b"DA" if form_fonts && value.is_string()? => {
                let da = copier.copy_appearance(&value)?;
                dict.dict_put(key, da)?;
            }
            _ => {
                let copied = copier.copy_value(value, 1)?;
                dict.dict_put(key, copied)?;
            }
        }
    }

    match reserved {
        Some(num) => {
            let mut target = copier.dst.new_indirect(num, 0)?;
            target.write_object(&dict)?;
            Ok(target)
        }
        None => Ok(dict),
    }
}

/// Reports whether `doc` contains any digital signature dictionary (in
/// `/AcroForm /Fields`, catalog `/Perms`, or page `/Annots`).
pub(crate) fn has_digital_signature(doc: &PdfDocument, pages: u32) -> Result<bool, Error> {
    let catalog = doc.catalog()?;
    if let Some(perms) = get_dict(&catalog, "Perms")? {
        for entry in entries(&perms)? {
            if is_signature(&entry.value)? {
                return Ok(true);
            }
        }
    }
    if let Some(form) = get_dict(&catalog, "AcroForm")? {
        let mut seen = HashSet::new();
        let mut stack = get_items(&form, "Fields")?;
        while let Some(field) = stack.pop() {
            if !field.is_dict()? || number(&field)?.is_some_and(|num| !seen.insert(num)) {
                continue;
            }
            if let Some(value) = get(&field, "V")? {
                if is_signature(&value)? {
                    return Ok(true);
                }
            }
            stack.extend(get_items(&field, "Kids")?);
        }
    }
    for index in 0..i32::try_from(pages)? {
        let page = doc.find_page(index)?;
        for annot in get_items(&page, "Annots")? {
            if !annot.is_dict()? {
                continue;
            }
            if let Some(value) = get(&annot, "V")? {
                if is_signature(&value)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Applies the changes to fields that have been copied by now.
pub(crate) fn apply(patches: Vec<Patch>, doc: &PdfDocument) -> Result<(), Error> {
    for Patch { field, key, value } in patches {
        let mut field = doc.new_indirect(field, 0)?;
        if field.is_dict()? {
            field.dict_put(key, value)?;
        }
    }
    Ok(())
}

fn field_name(field: &PdfObject) -> Result<Option<String>, Error> {
    let name = match get(field, "T")? {
        Some(name) if name.is_string()? => name,
        _ => return Ok(None),
    };
    // MuPDF's text ends at the first zero, which would make names equal.
    let bytes = name.as_bytes()?;
    if let Some(utf16) = bytes.strip_prefix(b"\xFE\xFF") {
        let units: Vec<u16> = utf16.as_chunks().0.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
        return Ok(Some(String::from_utf16_lossy(&units)));
    }
    Ok(Some(match name.as_string() {
        Ok(text) if !bytes.contains(&0) => text,
        _ => String::from_utf8_lossy(&bytes).into_owned(),
    }))
}

/// What tells a standard font that is not embedded from another, as text.
/// `None` for fonts that say more about themselves, which are never shared.
fn standard_font(font: &PdfObject) -> Result<Option<String>, Error> {
    if !get(font, "Subtype")?.map_or(Ok(false), |subtype| is_name(&subtype, "Type1"))? {
        return Ok(None);
    }
    let mut identity = String::new();
    for key in ["BaseFont", "Encoding"] {
        let value = match get(font, key)? {
            Some(value) => value.resolve()?.map_or_else(String::new, |value| value.to_string()),
            None => String::new(),
        };
        identity += &format!("{key} {value} ");
    }
    let plain = [&b"Type"[..], b"Subtype", b"Name", b"BaseFont", b"Encoding"];
    let only_plain = entries(font)?.iter().all(|entry| plain.contains(&entry.name.as_slice()));
    // References mean nothing in another file.
    Ok((only_plain && !identity.contains(" R")).then_some(identity))
}
