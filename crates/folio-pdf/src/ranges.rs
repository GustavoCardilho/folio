//! Parsing and validating 1-based PDF page ranges such as `"1-3, 5, 8-"`.

use std::fmt;
use std::ops::RangeInclusive;

/// An inclusive 1-based page range (`1 <= start <= end`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageRange {
    /// First page (1-based, inclusive).
    pub start: u32,
    /// Last page (1-based, inclusive).
    pub end: u32,
}

impl PageRange {
    /// Creates a range when `1 <= start <= end`, or returns `None`.
    pub fn new(start: u32, end: u32) -> Option<Self> {
        (start >= 1 && start <= end).then_some(Self { start, end })
    }

    /// Creates a single-page range when `page >= 1`, or returns `None`.
    pub fn single(page: u32) -> Option<Self> {
        Self::new(page, page)
    }

    /// Number of pages covered by this range.
    pub fn len(self) -> u32 {
        if self.is_empty() { 0 } else { self.end - self.start + 1 }
    }

    /// Whether this range is invalid or contains no pages.
    pub fn is_empty(self) -> bool {
        self.start == 0 || self.start > self.end
    }

    /// Iterates over every 1-based page number in this range.
    pub fn pages(self) -> RangeInclusive<u32> {
        self.start..=self.end
    }
}

impl fmt::Display for PageRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.start == self.end {
            write!(f, "{}", self.start)
        } else {
            write!(f, "{}-{}", self.start, self.end)
        }
    }
}

/// Error returned when parsing or validating 1-based page ranges.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RangeError {
    /// The range text or slice contained no entries.
    #[error("page range list is empty")]
    Empty,
    /// A comma-separated entry could not be parsed as a page number or range.
    #[error("invalid page range '{part}'")]
    InvalidPart { part: String },
    /// A page number was `0` or greater than the document's page count.
    #[error("page {page} in '{part}' is out of range (document has {pages} pages)")]
    OutOfBounds { part: String, page: u32, pages: u32 },
    /// A range had `start > end`.
    #[error("invalid page range '{part}': start {start} is greater than end {end}")]
    Reversed { part: String, start: u32, end: u32 },
}

/// Parses 1-based range text such as `"1-3, 5, 8-"` against a document with
/// `pages` pages.
///
/// Supported forms per comma-separated item:
/// - `N`: single page `N`
/// - `A-B`: inclusive range from `A` through `B` (`A <= B`)
/// - `A-`: inclusive range from `A` through `pages`
///
/// Order and overlaps are preserved. Errors name the offending item.
pub fn parse_ranges(text: &str, pages: u32) -> Result<Vec<PageRange>, RangeError> {
    if text.trim().is_empty() {
        return Err(RangeError::Empty);
    }

    let mut result = Vec::new();
    for raw in text.split(',') {
        let part = raw.trim();
        if part.is_empty() {
            return Err(RangeError::InvalidPart { part: String::new() });
        }
        let range = if let Some((left, right)) = part.split_once('-') {
            if right.contains('-') {
                return Err(RangeError::InvalidPart { part: part.to_string() });
            }
            let left = left.trim();
            let right = right.trim();
            if left.is_empty() {
                return Err(RangeError::InvalidPart { part: part.to_string() });
            }
            let start = parse_u32(left, part)?;
            if start == 0 || start > pages {
                return Err(RangeError::OutOfBounds { part: part.to_string(), page: start, pages });
            }
            let end = if right.is_empty() {
                pages
            } else {
                let end = parse_u32(right, part)?;
                if end == 0 || end > pages {
                    return Err(RangeError::OutOfBounds { part: part.to_string(), page: end, pages });
                }
                if start > end {
                    return Err(RangeError::Reversed { part: part.to_string(), start, end });
                }
                end
            };
            PageRange { start, end }
        } else {
            let page = parse_u32(part, part)?;
            if page == 0 || page > pages {
                return Err(RangeError::OutOfBounds { part: part.to_string(), page, pages });
            }
            PageRange { start: page, end: page }
        };
        result.push(range);
    }

    Ok(result)
}

/// Validates programmatically constructed [`PageRange`] values against `pages`.
pub(crate) fn validate_ranges(ranges: &[PageRange], pages: u32) -> Result<(), RangeError> {
    if ranges.is_empty() {
        return Err(RangeError::Empty);
    }
    for &range in ranges {
        let part = range.to_string();
        if range.start == 0 {
            return Err(RangeError::OutOfBounds { part, page: 0, pages });
        }
        if range.end == 0 {
            return Err(RangeError::OutOfBounds { part, page: 0, pages });
        }
        if range.start > range.end {
            return Err(RangeError::Reversed { part, start: range.start, end: range.end });
        }
        if range.start > pages {
            return Err(RangeError::OutOfBounds { part, page: range.start, pages });
        }
        if range.end > pages {
            return Err(RangeError::OutOfBounds { part, page: range.end, pages });
        }
    }
    Ok(())
}

fn parse_u32(token: &str, part: &str) -> Result<u32, RangeError> {
    if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(RangeError::InvalidPart { part: part.to_string() });
    }
    token.parse::<u32>().map_err(|_| RangeError::InvalidPart { part: part.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_ranges_and_open_ended() {
        assert_eq!(
            parse_ranges("1-3, 5, 8-", 10).unwrap(),
            vec![
                PageRange { start: 1, end: 3 },
                PageRange { start: 5, end: 5 },
                PageRange { start: 8, end: 10 },
            ]
        );
        assert_eq!(
            parse_ranges("  4 - 4 , 10 - ", 10).unwrap(),
            vec![PageRange { start: 4, end: 4 }, PageRange { start: 10, end: 10 }]
        );
    }

    #[test]
    fn preserves_order_and_overlaps() {
        assert_eq!(
            parse_ranges("5, 2-4, 3-5, 1", 6).unwrap(),
            vec![
                PageRange { start: 5, end: 5 },
                PageRange { start: 2, end: 4 },
                PageRange { start: 3, end: 5 },
                PageRange { start: 1, end: 1 },
            ]
        );
    }

    #[test]
    fn rejects_empty_input_and_empty_parts() {
        assert_eq!(parse_ranges("", 5), Err(RangeError::Empty));
        assert_eq!(parse_ranges("   ", 5), Err(RangeError::Empty));
        assert_eq!(parse_ranges("1, , 3", 5), Err(RangeError::InvalidPart { part: String::new() }));
        assert_eq!(parse_ranges("1,", 5), Err(RangeError::InvalidPart { part: String::new() }));
        assert_eq!(parse_ranges(",2", 5), Err(RangeError::InvalidPart { part: String::new() }));
    }

    #[test]
    fn errors_name_the_bad_part() {
        let err = parse_ranges("1-3, foo, 5", 10).unwrap_err();
        assert_eq!(err, RangeError::InvalidPart { part: "foo".into() });
        assert!(err.to_string().contains("foo"));

        let err = parse_ranges("1, 1-2-3", 10).unwrap_err();
        assert_eq!(err, RangeError::InvalidPart { part: "1-2-3".into() });
        assert!(err.to_string().contains("1-2-3"));

        let err = parse_ranges("-3", 10).unwrap_err();
        assert_eq!(err, RangeError::InvalidPart { part: "-3".into() });
        assert!(err.to_string().contains("-3"));

        let err = parse_ranges("+1", 10).unwrap_err();
        assert_eq!(err, RangeError::InvalidPart { part: "+1".into() });

        let err = parse_ranges("99999999999999999999", 10).unwrap_err();
        assert_eq!(err, RangeError::InvalidPart { part: "99999999999999999999".into() });

        let err = parse_ranges("1, 7-4", 10).unwrap_err();
        assert_eq!(err, RangeError::Reversed { part: "7-4".into(), start: 7, end: 4 });
        assert!(err.to_string().contains("7-4"));

        let err = parse_ranges("0-2", 10).unwrap_err();
        assert_eq!(err, RangeError::OutOfBounds { part: "0-2".into(), page: 0, pages: 10 });
        assert!(err.to_string().contains("0-2"));

        let err = parse_ranges("1-3, 12-", 10).unwrap_err();
        assert_eq!(err, RangeError::OutOfBounds { part: "12-".into(), page: 12, pages: 10 });
        assert!(err.to_string().contains("12-"));

        let err = parse_ranges("1-11", 10).unwrap_err();
        assert_eq!(err, RangeError::OutOfBounds { part: "1-11".into(), page: 11, pages: 10 });
        assert!(err.to_string().contains("1-11"));

        let err = parse_ranges("1", 0).unwrap_err();
        assert_eq!(err, RangeError::OutOfBounds { part: "1".into(), page: 1, pages: 0 });
    }

    #[test]
    fn validates_constructed_ranges() {
        assert_eq!(validate_ranges(&[], 5), Err(RangeError::Empty));
        assert!(validate_ranges(&[PageRange { start: 0, end: 2 }], 5).is_err());
        assert!(validate_ranges(&[PageRange { start: 4, end: 2 }], 5).is_err());
        assert!(validate_ranges(&[PageRange { start: 1, end: 6 }], 5).is_err());
        assert!(validate_ranges(&[PageRange { start: 2, end: 5 }], 5).is_ok());
    }

    #[test]
    fn formats_and_measures_ranges() {
        let single = PageRange::single(4).unwrap();
        assert_eq!(single.to_string(), "4");
        assert_eq!(single.len(), 1);
        assert!(!single.is_empty());
        assert!(PageRange::single(0).is_none());

        let span = PageRange::new(2, 5).unwrap();
        assert_eq!(span.to_string(), "2-5");
        assert_eq!(span.len(), 4);
        assert_eq!(span.pages().collect::<Vec<_>>(), vec![2, 3, 4, 5]);
        assert!(PageRange::new(5, 2).is_none());
    }
}
