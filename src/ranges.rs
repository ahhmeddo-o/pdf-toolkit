//! Pure mirror of `ui/js/ranges.js` for live validation on the Split screen.
//! The grammar matches `pdf-core`'s one-based page range parser; whitespace is
//! stripped before parsing, duplicates and overlapping groups are preserved.

/// Same cap the shipped client-side parser enforces before expanding ranges.
pub const MAX_EXPANDED_PAGES: u64 = 1_000_000;
const MAX_PAGE_NUMBER: u64 = 4_294_967_295;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PartRange {
    pub start: u32,
    pub end: u32,
}

impl PartRange {
    pub fn len(self) -> u64 {
        u64::from(self.end.saturating_sub(self.start)) + 1
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RangeError {
    Invalid,
    Order,
    Zero,
    OutOfBounds { page: u64, page_count: u32 },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RangesError {
    Required,
    Parse(RangeError),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EveryNError;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ParsedRanges {
    pub groups: Vec<PartRange>,
    pub page_total: u64,
}

pub fn normalize_range_text(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_whitespace()).collect()
}

fn parse_page_number(text: &str) -> Result<u64, RangeError> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(RangeError::Invalid);
    }
    let Ok(value) = text.parse::<u64>() else {
        return Err(RangeError::Invalid);
    };
    if value > MAX_PAGE_NUMBER {
        return Err(RangeError::Invalid);
    }
    if value == 0 {
        return Err(RangeError::Zero);
    }
    Ok(value)
}

/// Mirrors the shipped `formatPageExpression`: ignores non-page values and
/// zero, removes duplicates, sorts ascending, and merges consecutive runs into
/// `start-end`, joined by commas. An empty selection formats as `""`.
pub fn format_page_expression(pages: &[u32]) -> String {
    let mut unique: Vec<u32> = pages.iter().copied().filter(|&page| page >= 1).collect();
    unique.sort_unstable();
    unique.dedup();
    if unique.is_empty() {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    let mut start = unique[0];
    let mut previous = unique[0];
    for &page in unique.iter().skip(1) {
        if page == previous.saturating_add(1) {
            previous = page;
            continue;
        }
        parts.push(if start == previous {
            start.to_string()
        } else {
            format!("{start}-{previous}")
        });
        start = page;
        previous = page;
    }
    parts.push(if start == previous {
        start.to_string()
    } else {
        format!("{start}-{previous}")
    });
    parts.join(",")
}

/// Parses a normalized expression such as `1-3,5`. When `page_count` is
/// `None` only the syntax (numbers, order, expansion cap) is checked.
pub fn parse_expression(
    normalized: &str,
    page_count: Option<u32>,
) -> Result<ParsedRanges, RangeError> {
    if normalized.is_empty() {
        return Err(RangeError::Invalid);
    }
    let mut groups = Vec::new();
    let mut page_total: u64 = 0;
    for item in normalized.split(',') {
        if item.is_empty() {
            return Err(RangeError::Invalid);
        }
        let (start, end) = match item.find('-') {
            None => {
                let value = parse_page_number(item)?;
                (value, value)
            }
            Some(hyphen) => {
                let rest = &item[hyphen + 1..];
                if rest.contains('-') {
                    return Err(RangeError::Invalid);
                }
                let start = parse_page_number(&item[..hyphen])?;
                let end = parse_page_number(rest)?;
                if start > end {
                    return Err(RangeError::Order);
                }
                (start, end)
            }
        };
        if let Some(count) = page_count {
            let count_u64 = u64::from(count);
            if start > count_u64 {
                return Err(RangeError::OutOfBounds {
                    page: start,
                    page_count: count,
                });
            }
            if end > count_u64 {
                return Err(RangeError::OutOfBounds {
                    page: end,
                    page_count: count,
                });
            }
        }
        let span = end - start + 1;
        if end - start > MAX_EXPANDED_PAGES || page_total.saturating_add(span) > MAX_EXPANDED_PAGES
        {
            return Err(RangeError::Invalid);
        }
        page_total += span;
        groups.push(PartRange {
            start: start as u32,
            end: end as u32,
        });
    }
    Ok(ParsedRanges { groups, page_total })
}

/// Validation used by the field and the run controls: an empty input reports
/// `Required` before the range grammar is applied.
pub fn check_ranges(raw: &str, page_count: Option<u32>) -> Result<ParsedRanges, RangesError> {
    let normalized = normalize_range_text(raw);
    if normalized.is_empty() {
        return Err(RangesError::Required);
    }
    parse_expression(&normalized, page_count).map_err(RangesError::Parse)
}

/// Mirrors `validateEveryN`: trimmed ASCII digits, at least 1, within the JS
/// safe integer range.
pub fn parse_every_n(raw: &str) -> Result<u64, EveryNError> {
    let text = raw.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(EveryNError);
    }
    let Ok(value) = text.parse::<u64>() else {
        return Err(EveryNError);
    };
    if !(1..=MAX_SAFE_INTEGER).contains(&value) {
        return Err(EveryNError);
    }
    Ok(value)
}

pub fn every_n_parts(page_count: u32, step: u64) -> u64 {
    if page_count == 0 {
        return 1;
    }
    u64::from(page_count).div_ceil(step.max(1)).max(1)
}

/// The parts a split will produce. Kept lazy for the page-count based modes so
/// a large document does not allocate one entry per output file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PartPlan {
    Ranges {
        groups: Vec<PartRange>,
        page_total: u64,
    },
    EveryN {
        step: u64,
        page_count: u32,
    },
    EachPage {
        page_count: u32,
    },
}

impl PartPlan {
    pub fn from_parsed(parsed: &ParsedRanges) -> Self {
        PartPlan::Ranges {
            groups: parsed.groups.clone(),
            page_total: parsed.page_total,
        }
    }

    pub fn parts(&self) -> u64 {
        match self {
            PartPlan::Ranges { groups, .. } => groups.len() as u64,
            PartPlan::EveryN { step, page_count } => every_n_parts(*page_count, *step),
            PartPlan::EachPage { page_count } => u64::from(*page_count),
        }
    }

    pub fn total_pages(&self) -> u64 {
        match self {
            PartPlan::Ranges { page_total, .. } => *page_total,
            PartPlan::EveryN { page_count, .. } | PartPlan::EachPage { page_count } => {
                u64::from(*page_count)
            }
        }
    }

    /// Returns the zero-based `index`-th part.
    pub fn part(&self, index: u64) -> Option<PartRange> {
        match self {
            PartPlan::Ranges { groups, .. } => {
                let index = usize::try_from(index).ok()?;
                groups.get(index).copied()
            }
            PartPlan::EveryN { step, page_count } => {
                let count = u64::from(*page_count);
                if *page_count == 0 || index >= self.parts() {
                    return None;
                }
                let step = (*step).max(1);
                let start = index.saturating_mul(step).saturating_add(1);
                let end = index.saturating_add(1).saturating_mul(step).min(count);
                Some(PartRange {
                    start: u32::try_from(start.min(count)).ok()?,
                    end: u32::try_from(end).ok()?,
                })
            }
            PartPlan::EachPage { page_count } => {
                let count = u64::from(*page_count);
                if index >= count {
                    return None;
                }
                let page = u32::try_from(index + 1).ok()?;
                Some(PartRange {
                    start: page,
                    end: page,
                })
            }
        }
    }

    /// Maps copied-page progress reported by `pdf-core` to the number of
    /// completed parts and the part being copied next (or the last one once
    /// every page is done).
    pub fn progress_at(&self, pages_done: u64) -> (u64, PartRange) {
        let total = self.total_pages();
        let pages = pages_done.min(total);
        let fallback = PartRange { start: 1, end: 1 };
        match self {
            PartPlan::Ranges { groups, .. } => {
                let mut covered = 0u64;
                let mut done = 0u64;
                for group in groups {
                    let next = covered.saturating_add(group.len());
                    if pages < next {
                        return (done, *group);
                    }
                    covered = next;
                    done = done.saturating_add(1);
                }
                (done, groups.last().copied().unwrap_or(fallback))
            }
            PartPlan::EveryN { step, page_count } => {
                let count = u64::from(*page_count);
                let step = (*step).max(1);
                let parts = self.parts();
                let done = if pages >= count {
                    parts
                } else {
                    (pages / step).min(parts)
                };
                let index = if done < parts {
                    done
                } else {
                    parts.saturating_sub(1)
                };
                (done, self.part(index).unwrap_or(fallback))
            }
            PartPlan::EachPage { page_count } => {
                let count = u64::from(*page_count);
                let done = pages.min(count);
                let index = if done < count {
                    done
                } else {
                    count.saturating_sub(1)
                };
                (done, self.part(index).unwrap_or(fallback))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_examples_from_the_shipped_ui() {
        let parsed = parse_expression("1-3,5,7-9", Some(500)).expect("valid expression");
        assert_eq!(
            parsed.groups,
            vec![
                PartRange { start: 1, end: 3 },
                PartRange { start: 5, end: 5 },
                PartRange { start: 7, end: 9 },
            ]
        );
        assert_eq!(parsed.page_total, 7);
    }

    #[test]
    fn strips_whitespace_and_keeps_duplicate_groups() {
        assert_eq!(normalize_range_text(" 1-3, 5 , 7-9 "), "1-3,5,7-9");
        let parsed = parse_expression("2,2-3,2", Some(5)).expect("valid expression");
        assert_eq!(parsed.groups.len(), 3);
        assert_eq!(parsed.page_total, 4);
    }

    #[test]
    fn reports_the_same_errors_as_the_shipped_parser() {
        assert_eq!(parse_expression("", None), Err(RangeError::Invalid));
        assert_eq!(parse_expression("1,,3", None), Err(RangeError::Invalid));
        assert_eq!(parse_expression("abc", None), Err(RangeError::Invalid));
        assert_eq!(parse_expression("1-", None), Err(RangeError::Invalid));
        assert_eq!(parse_expression("-3", None), Err(RangeError::Invalid));
        assert_eq!(parse_expression("1-2-3", None), Err(RangeError::Invalid));
        assert_eq!(parse_expression("3-1", None), Err(RangeError::Order));
        assert_eq!(parse_expression("0", None), Err(RangeError::Zero));
        assert_eq!(parse_expression("0-2", None), Err(RangeError::Zero));
        assert_eq!(parse_expression("3-0", None), Err(RangeError::Zero));
        assert_eq!(
            parse_expression("4294967296", None),
            Err(RangeError::Invalid)
        );
        assert_eq!(
            parse_expression("6", Some(5)),
            Err(RangeError::OutOfBounds {
                page: 6,
                page_count: 5
            })
        );
        assert_eq!(
            parse_expression("2-6", Some(5)),
            Err(RangeError::OutOfBounds {
                page: 6,
                page_count: 5
            })
        );
    }

    #[test]
    fn enforces_the_expansion_cap_like_the_shipped_parser() {
        assert!(parse_expression("1-1000000", None).is_ok());
        assert_eq!(
            parse_expression("1-1000001", None),
            Err(RangeError::Invalid)
        );
        assert_eq!(
            parse_expression("1-600000,1-600000", None),
            Err(RangeError::Invalid)
        );
    }

    #[test]
    fn page_expression_formats_like_the_shipped_helper() {
        assert_eq!(format_page_expression(&[]), "");
        assert_eq!(format_page_expression(&[3]), "3");
        assert_eq!(format_page_expression(&[1, 2, 3, 5, 7, 8, 9]), "1-3,5,7-9");
        assert_eq!(format_page_expression(&[5, 3, 3, 1, 2, 0]), "1-3,5");
        assert_eq!(format_page_expression(&[10, 4, 6, 5]), "4-6,10");
        assert_eq!(format_page_expression(&[2, 1]), "1-2");
        // Every formatted expression parses back to the same sorted set.
        let round_trip: Vec<u32> = (1..=12).filter(|p| p % 3 != 0).collect();
        let text = format_page_expression(&round_trip);
        assert_eq!(text, "1-2,4-5,7-8,10-11");
        let parsed = parse_expression(&text, Some(12)).expect("own output parses");
        let mut expanded = Vec::new();
        for group in parsed.groups {
            expanded.extend(group.start..=group.end);
        }
        assert_eq!(expanded, round_trip);
    }

    #[test]
    fn check_ranges_reports_required_before_syntax() {
        assert_eq!(check_ranges("   ", Some(5)), Err(RangesError::Required));
        assert_eq!(
            check_ranges(" 1-9 ", Some(5)),
            Err(RangesError::Parse(RangeError::OutOfBounds {
                page: 9,
                page_count: 5
            }))
        );
    }

    #[test]
    fn every_n_mirrors_the_shipped_rules() {
        assert_eq!(parse_every_n("1"), Ok(1));
        assert_eq!(parse_every_n(" 12 "), Ok(12));
        assert_eq!(parse_every_n("0"), Err(EveryNError));
        assert_eq!(parse_every_n("-3"), Err(EveryNError));
        assert_eq!(parse_every_n("1.5"), Err(EveryNError));
        assert_eq!(parse_every_n("abc"), Err(EveryNError));
        assert_eq!(parse_every_n(""), Err(EveryNError));
        assert_eq!(parse_every_n("9007199254740992"), Err(EveryNError));
        assert_eq!(every_n_parts(120, 25), 5);
        assert_eq!(every_n_parts(120, 120), 1);
        assert_eq!(every_n_parts(120, 500), 1);
    }

    #[test]
    fn part_plans_enumerate_ranges_every_n_and_each_page() {
        let parsed = parse_expression("1-3,5,7-9", Some(10)).expect("valid expression");
        let ranges = PartPlan::from_parsed(&parsed);
        assert_eq!(ranges.parts(), 3);
        assert_eq!(ranges.total_pages(), 7);
        assert_eq!(ranges.part(1), Some(PartRange { start: 5, end: 5 }));
        assert_eq!(ranges.part(3), None);

        let every = PartPlan::EveryN {
            step: 4,
            page_count: 10,
        };
        assert_eq!(every.parts(), 3);
        assert_eq!(every.total_pages(), 10);
        assert_eq!(every.part(0), Some(PartRange { start: 1, end: 4 }));
        assert_eq!(every.part(2), Some(PartRange { start: 9, end: 10 }));
        assert_eq!(every.part(3), None);

        let each = PartPlan::EachPage { page_count: 3 };
        assert_eq!(each.parts(), 3);
        assert_eq!(each.part(0), Some(PartRange { start: 1, end: 1 }));
        assert_eq!(each.part(2), Some(PartRange { start: 3, end: 3 }));
        assert_eq!(each.part(3), None);
    }

    #[test]
    fn progress_maps_copied_pages_to_parts() {
        let parsed = parse_expression("1-3,5,7-9", Some(10)).expect("valid expression");
        let ranges = PartPlan::from_parsed(&parsed);
        assert_eq!(ranges.progress_at(0), (0, PartRange { start: 1, end: 3 }));
        assert_eq!(ranges.progress_at(2), (0, PartRange { start: 1, end: 3 }));
        assert_eq!(ranges.progress_at(3), (1, PartRange { start: 5, end: 5 }));
        assert_eq!(ranges.progress_at(4), (2, PartRange { start: 7, end: 9 }));
        assert_eq!(ranges.progress_at(7), (3, PartRange { start: 7, end: 9 }));
        assert_eq!(ranges.progress_at(99), (3, PartRange { start: 7, end: 9 }));

        let every = PartPlan::EveryN {
            step: 4,
            page_count: 10,
        };
        assert_eq!(every.progress_at(0), (0, PartRange { start: 1, end: 4 }));
        assert_eq!(every.progress_at(3), (0, PartRange { start: 1, end: 4 }));
        assert_eq!(every.progress_at(4), (1, PartRange { start: 5, end: 8 }));
        assert_eq!(every.progress_at(8), (2, PartRange { start: 9, end: 10 }));
        assert_eq!(every.progress_at(10), (3, PartRange { start: 9, end: 10 }));

        let each = PartPlan::EachPage { page_count: 3 };
        assert_eq!(each.progress_at(0), (0, PartRange { start: 1, end: 1 }));
        assert_eq!(each.progress_at(1), (1, PartRange { start: 2, end: 2 }));
        assert_eq!(each.progress_at(3), (3, PartRange { start: 3, end: 3 }));
    }
}
