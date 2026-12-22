//! 1-based page range parser (`1-3, 5, 8-`), used to validate PDF step parameters.

use serde::{Deserialize, Serialize};

/// A 1-based inclusive page range (`end == None` means "through the last page").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageRangeSpec {
    pub start: u32,
    pub end: Option<u32>,
}

/// Error returned when a page range string is malformed, naming the bad part.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid page range '{part}': {reason}")]
pub struct PageRangeError {
    pub part: String,
    pub reason: &'static str,
}

/// Parses a comma-separated 1-based page range string such as `"1-3, 5, 8-"`.
pub fn parse_page_ranges(input: &str) -> Result<Vec<PageRangeSpec>, PageRangeError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(PageRangeError {
            part: String::new(),
            reason: "page range cannot be empty",
        });
    }

    let mut ranges = Vec::new();
    for raw_part in trimmed.split(',') {
        let part = raw_part.trim();
        if part.is_empty() {
            return Err(PageRangeError {
                part: raw_part.to_string(),
                reason: "empty range entry",
            });
        }

        if let Some((left, right)) = part.split_once('-') {
            if right.contains('-') {
                return Err(PageRangeError {
                    part: part.to_string(),
                    reason: "too many dashes",
                });
            }
            let start = parse_positive_page(left.trim(), part)?;
            let end = if right.trim().is_empty() {
                None
            } else {
                let end_val = parse_positive_page(right.trim(), part)?;
                if end_val < start {
                    return Err(PageRangeError {
                        part: part.to_string(),
                        reason: "end page is smaller than start page",
                    });
                }
                Some(end_val)
            };
            ranges.push(PageRangeSpec { start, end });
        } else {
            let page = parse_positive_page(part, part)?;
            ranges.push(PageRangeSpec {
                start: page,
                end: Some(page),
            });
        }
    }

    Ok(ranges)
}

fn parse_positive_page(token: &str, whole_part: &str) -> Result<u32, PageRangeError> {
    if token.is_empty() {
        return Err(PageRangeError {
            part: whole_part.to_string(),
            reason: "missing page number",
        });
    }
    let n: u32 = token.parse().map_err(|_| PageRangeError {
        part: whole_part.to_string(),
        reason: "not a valid positive page number",
    })?;
    if n == 0 {
        return Err(PageRangeError {
            part: whole_part.to_string(),
            reason: "pages are 1-based",
        });
    }
    Ok(n)
}
