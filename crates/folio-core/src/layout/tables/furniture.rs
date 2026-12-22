//! Rules that belong to the page and not to its text: the lines under a running
//! header and over a footer, at the same place page after page.

use crate::model::{Page, Rect};

use super::super::lines::is_finite_rect;

/// Rules at most this far apart on two pages are the same one (points).
const SAME_PLACE: f32 = 1.0;
/// Shortest rule worth looking for (points).
const MIN_WIDTH: f32 = 60.0;

/// The pages' rules without those of the running header and footer.
pub fn without_page_rules(pages: &[Page]) -> Vec<Vec<Rect>> {
    let outer: Vec<Vec<Rect>> = pages.iter().map(outermost).collect();
    let same = |a: &Rect, b: &Rect| {
        (a.x0 - b.x0).abs() <= SAME_PLACE
            && (a.x1 - b.x1).abs() <= SAME_PLACE
            && (a.y0 - b.y0).abs() <= SAME_PLACE
    };
    let mut kept = Vec::with_capacity(pages.len());
    for (page, own) in pages.iter().zip(&outer) {
        let repeated: Vec<&Rect> = own
            .iter()
            .filter(|r| outer.iter().filter(|o| o.iter().any(|x| same(r, x))).take(3).count() >= 3)
            .collect();
        let rules = page.rules.iter().filter(|r| !repeated.contains(r)).copied().collect();
        kept.push(rules);
    }
    kept
}

/// The first and last horizontal rules of `page`, if there is little text
/// beyond them and they are not the border of a table that continues.
fn outermost(page: &Page) -> Vec<Rect> {
    let rules: Vec<&Rect> = page
        .rules
        .iter()
        .filter(|r| is_finite_rect(r) && r.width() >= MIN_WIDTH && r.width() > r.height())
        .collect();
    let mut found = Vec::new();
    for top in [true, false] {
        let first = rules.iter().copied().min_by(|a, b| {
            let order = a.y0.total_cmp(&b.y0);
            if top { order } else { order.reverse() }
        });
        let Some(rule) = first else { continue };
        let beyond = |y: f32| if top { y < rule.y0 } else { y > rule.y1 };
        let mut lines: Vec<f32> =
            page.runs.iter().map(|r| r.baseline).filter(|y| y.is_finite() && beyond(*y)).collect();
        lines.sort_by(f32::total_cmp);
        lines.dedup_by(|a, b| (*a - *b).abs() <= 3.0);
        // The next rule of a table is as wide, and a line or two away.
        let continues = rules.iter().any(|r| {
            let distance = (r.y0 - rule.y0).abs();
            distance > 2.0
                && distance <= 40.0
                && (r.x0 - rule.x0).abs() <= 4.0
                && (r.x1 - rule.x1).abs() <= 4.0
        });
        // A header or footer has text; the first table of a page may not.
        if (1..=3).contains(&lines.len()) && !continues {
            found.push(*rule);
        }
    }
    found
}
