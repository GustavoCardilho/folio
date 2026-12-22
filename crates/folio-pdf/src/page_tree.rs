//! The page tree of the merged document.

use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::Error;

/// Children per node. A flat tree would make readers scan every page.
const FAN_OUT: usize = 64;

/// Hangs `pages` (object numbers) under the document's root node.
///
/// `PdfDocument::insert_page` would look the last page up on every call.
pub(crate) fn build(doc: &mut PdfDocument, pages: &[i32]) -> Result<(), Error> {
    let mut level: Vec<(i32, i32)> = pages.iter().map(|&num| (num, 1)).collect();
    while level.len() > FAN_OUT {
        let mut parents = Vec::with_capacity(level.len() / FAN_OUT + 1);
        for children in level.chunks(FAN_OUT) {
            let mut node = doc.new_dict()?;
            node.dict_put("Type", PdfObject::new_name("Pages")?)?;
            let node = doc.add_object(&node)?;
            parents.push((node.as_indirect()?, adopt(doc, node, children)?));
        }
        level = parents;
    }
    let root = doc.catalog()?.get_dict("Pages")?.ok_or(Error::UnexpectedNullPtr)?;
    adopt(doc, root, &level)?;
    Ok(())
}

fn adopt(doc: &PdfDocument, mut node: PdfObject, children: &[(i32, i32)]) -> Result<i32, Error> {
    let parent = node.as_indirect()?;
    let mut kids = doc.new_array()?;
    let mut count = 0;
    for &(num, pages) in children {
        doc.new_indirect(num, 0)?.dict_put("Parent", doc.new_indirect(parent, 0)?)?;
        kids.array_push(doc.new_indirect(num, 0)?)?;
        count += pages;
    }
    node.dict_put("Kids", kids)?;
    node.dict_put("Count", PdfObject::new_int(count)?)?;
    Ok(count)
}
