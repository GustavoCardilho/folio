//! Optional content (layers). Without it, layers that a file hides would show.

use std::collections::HashSet;

use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::Error;

use crate::copy::{get, get_dict, get_items, is_name, number, Copier, Step};

/// Lists of the default configuration that can simply be joined.
const JOINED: [&str; 4] = ["Order", "RBGroups", "Locked", "AS"];

pub(crate) struct Layers {
    groups: PdfObject,
    off: PdfObject,
    joined: [PdfObject; JOINED.len()],
}

impl Layers {
    pub fn new(doc: &PdfDocument) -> Result<Self, Error> {
        Ok(Self {
            groups: doc.new_array()?,
            off: doc.new_array()?,
            joined: [doc.new_array()?, doc.new_array()?, doc.new_array()?, doc.new_array()?],
        })
    }

    pub fn add_file(&mut self, copier: &mut Copier) -> Step<()> {
        let Some(properties) = get_dict(&copier.src.catalog()?, "OCProperties")? else { return Ok(()) };
        let config = get_dict(&properties, "D")?;
        let list = |key: &str| config.as_ref().map_or_else(|| Ok(Vec::new()), |config| get_items(config, key));

        let base = config.as_ref().map(|config| get(config, "BaseState")).transpose()?.flatten();
        let base_off = base.map_or(Ok(false), |base| is_name(&base, "OFF"))?;
        // The result starts from "everything on", so only exceptions are listed.
        let mut exceptions = HashSet::new();
        for group in list(if base_off { "ON" } else { "OFF" })? {
            exceptions.extend(number(&group)?);
        }
        for group in get_items(&properties, "OCGs")? {
            let Some(num) = number(&group)? else { continue };
            if exceptions.contains(&num) != base_off {
                self.off.array_push(copier.copy_value(copier.src.new_indirect(num, 0)?, 0)?)?;
            }
            self.groups.array_push(copier.copy_value(group, 0)?)?;
        }
        for (key, joined) in JOINED.iter().zip(&mut self.joined) {
            for item in list(key)? {
                joined.array_push(copier.copy_value(item, 0)?)?;
            }
        }
        Ok(())
    }

    pub fn write(self, doc: &PdfDocument) -> Result<(), Error> {
        if self.groups.len()? == 0 {
            return Ok(());
        }
        let mut config = doc.new_dict()?;
        for (key, list) in [("OFF", self.off)].into_iter().chain(JOINED.into_iter().zip(self.joined)) {
            if list.len()? > 0 {
                config.dict_put(key, list)?;
            }
        }
        let mut properties = doc.new_dict()?;
        properties.dict_put("OCGs", self.groups)?;
        properties.dict_put("D", config)?;
        doc.catalog()?.dict_put("OCProperties", properties)
    }
}
