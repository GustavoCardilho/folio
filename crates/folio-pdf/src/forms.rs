//! Form fields of all files in a single form.

use std::collections::{HashMap, HashSet};

use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::Error;

use crate::copy::{entries, get, get_dict, get_items, is_name, number, text_string, Copier, Step};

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
