//! Parsing of 1-based page range expressions.

use crate::error::PdfError;

/// Parses a strict page expression such as `"1-3,5,8-10"` into its comma
/// separated groups, expanding each group in ascending order.
///
/// Groups are kept separate and in input order (no global sorting or
/// deduplication), which is what range-based splitting needs.
///
/// # Errors
///
/// Same as [`parse_page_ranges`].
pub fn parse_page_groups(input: &str, page_count: u32) -> Result<Vec<Vec<u32>>, PdfError> {
    if input.is_empty() {
        return Err(invalid_range("input is empty"));
    }
    if input.chars().any(char::is_whitespace) {
        return Err(invalid_range("whitespace is not allowed"));
    }

    let mut groups = Vec::new();
    for item in input.split(',') {
        let (start, end) = parse_item(item)?;

        if start > page_count {
            return Err(PdfError::PageOutOfBounds {
                page: start,
                page_count,
            });
        }
        if end > page_count {
            return Err(PdfError::PageOutOfBounds {
                page: end,
                page_count,
            });
        }

        groups.push((start..=end).collect());
    }

    Ok(groups)
}

/// Parses a strict page expression such as `"1-3,5,8-10"` into a sorted list
/// of unique, 1-based page numbers.
///
/// Syntax is `N` or `N-M`, with items separated by commas. Whitespace is not
/// accepted anywhere in the expression.
///
/// # Errors
///
/// * [`PdfError::InvalidRange`] for empty input, whitespace, empty items,
///   non-numeric tokens, zero, descending ranges, or malformed separators.
/// * [`PdfError::PageOutOfBounds`] when a page is greater than `page_count`.
pub fn parse_page_ranges(input: &str, page_count: u32) -> Result<Vec<u32>, PdfError> {
    let mut pages: Vec<u32> = parse_page_groups(input, page_count)?
        .into_iter()
        .flatten()
        .collect();
    pages.sort_unstable();
    pages.dedup();
    Ok(pages)
}

fn parse_item(item: &str) -> Result<(u32, u32), PdfError> {
    match item.split_once('-') {
        None => {
            let page = parse_page(item)?;
            Ok((page, page))
        }
        Some((start_text, end_text)) => {
            if end_text.contains('-') {
                return Err(invalid_range("a range may contain only one hyphen"));
            }
            let start = parse_page(start_text)?;
            let end = parse_page(end_text)?;
            if start > end {
                return Err(invalid_range("range start is after range end"));
            }
            Ok((start, end))
        }
    }
}

fn parse_page(text: &str) -> Result<u32, PdfError> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid_range("page numbers must contain only ASCII digits"));
    }

    let page = text
        .parse::<u32>()
        .map_err(|_| invalid_range("page number is too large"))?;

    if page == 0 {
        return Err(invalid_range("page numbers start at 1"));
    }

    Ok(page)
}

const fn invalid_range(reason: &'static str) -> PdfError {
    PdfError::InvalidRange { reason }
}

#[cfg(test)]
mod tests {
    use super::{parse_page_groups, parse_page_ranges};
    use crate::error::{ErrorCode, PdfError};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn groups_keep_input_order_and_overlap() -> TestResult {
        let groups = parse_page_groups("8-10,5,1-3,5", 10)?;
        assert_eq!(
            groups,
            vec![vec![8, 9, 10], vec![5], vec![1, 2, 3], vec![5]]
        );
        Ok(())
    }

    #[test]
    fn groups_report_the_same_errors_as_ranges() {
        for input in ["5-2,1", "0,1", "abc", " 1-3", "", "1-2,", "1-2,4-9"] {
            let groups = parse_page_groups(input, 5);
            let ranges = parse_page_ranges(input, 5);
            assert!(
                matches!(
                    groups,
                    Err(PdfError::InvalidRange { .. } | PdfError::PageOutOfBounds { .. })
                ),
                "expected error for {input:?}"
            );
            assert!(
                matches!(
                    ranges,
                    Err(PdfError::InvalidRange { .. } | PdfError::PageOutOfBounds { .. })
                ),
                "expected error for {input:?}"
            );
        }
    }

    #[test]
    fn single_item_group_is_supported() -> TestResult {
        assert_eq!(parse_page_groups("4-4", 5)?, vec![vec![4]]);
        assert_eq!(parse_page_groups("2", 5)?, vec![vec![2]]);
        Ok(())
    }

    #[test]
    fn groups_reject_out_of_bounds_pages() {
        assert!(matches!(
            parse_page_groups("1-2,6", 5),
            Err(PdfError::PageOutOfBounds {
                page: 6,
                page_count: 5
            })
        ));
    }

    #[test]
    fn parses_mixed_ranges_and_single_pages() -> TestResult {
        let parsed = parse_page_ranges("1-3,5,8-10", 10)?;
        assert_eq!(parsed, vec![1, 2, 3, 5, 8, 9, 10]);
        Ok(())
    }

    #[test]
    fn sorts_and_deduplicates_overlapping_input() -> TestResult {
        let parsed = parse_page_ranges("8-10,1-3,5,3-5,2", 10)?;
        assert_eq!(parsed, vec![1, 2, 3, 4, 5, 8, 9, 10]);
        Ok(())
    }

    #[test]
    fn accepts_single_pages_and_single_page_ranges() -> TestResult {
        assert_eq!(parse_page_ranges("7", 7)?, vec![7]);
        assert_eq!(parse_page_ranges("4-4", 7)?, vec![4]);
        assert_eq!(parse_page_ranges("01-03", 3)?, vec![1, 2, 3]);
        Ok(())
    }

    #[test]
    fn accepts_every_page() -> TestResult {
        let parsed = parse_page_ranges("1-5", 5)?;
        assert_eq!(parsed, vec![1, 2, 3, 4, 5]);
        Ok(())
    }

    #[test]
    fn rejects_descending_range() {
        assert!(matches!(
            parse_page_ranges("5-2", 10),
            Err(PdfError::InvalidRange { .. })
        ));
    }

    #[test]
    fn rejects_zero_in_any_position() {
        for input in ["0", "0-3", "1-0", "00"] {
            let error = parse_page_ranges(input, 10);
            assert!(
                matches!(error, Err(PdfError::InvalidRange { .. })),
                "expected InvalidRange for {input:?}"
            );
        }
    }

    #[test]
    fn rejects_non_numeric_and_signed_tokens() {
        for input in ["abc", "1-abc", "abc-2", "+1", "-1", "1.5", "١"] {
            let error = parse_page_ranges(input, 10);
            assert!(
                matches!(error, Err(PdfError::InvalidRange { .. })),
                "expected InvalidRange for {input:?}"
            );
        }
    }

    #[test]
    fn rejects_malformed_items_and_separators() {
        for input in [",", "1,", ",1", "1,,2", "-", "1-", "-3", "1-2-3"] {
            let error = parse_page_ranges(input, 10);
            assert!(
                matches!(error, Err(PdfError::InvalidRange { .. })),
                "expected InvalidRange for {input:?}"
            );
        }
    }

    #[test]
    fn rejects_extra_whitespace_anywhere() {
        for input in [
            " 1-3",
            "1-3 ",
            "1, 2",
            "1 - 3",
            "1\t-\t3",
            "1\n,2",
            "1,\u{00A0}2",
        ] {
            let error = parse_page_ranges(input, 10);
            assert!(
                matches!(error, Err(PdfError::InvalidRange { .. })),
                "expected InvalidRange for {input:?}"
            );
        }
    }

    #[test]
    fn rejects_empty_string() {
        assert!(matches!(
            parse_page_ranges("", 10),
            Err(PdfError::InvalidRange { .. })
        ));
    }

    #[test]
    fn rejects_number_that_overflows_u32() {
        assert!(matches!(
            parse_page_ranges("4294967296", 10),
            Err(PdfError::InvalidRange { .. })
        ));
    }

    #[test]
    fn reports_single_page_out_of_bounds() {
        let error = parse_page_ranges("6", 5);
        assert!(matches!(
            error,
            Err(PdfError::PageOutOfBounds {
                page: 6,
                page_count: 5
            })
        ));
    }

    #[test]
    fn reports_range_end_out_of_bounds() {
        let error = parse_page_ranges("4-6", 5);
        assert!(matches!(
            error,
            Err(PdfError::PageOutOfBounds {
                page: 6,
                page_count: 5
            })
        ));
    }

    #[test]
    fn reports_range_start_out_of_bounds_first() {
        let error = parse_page_ranges("7-9", 5);
        assert!(matches!(
            error,
            Err(PdfError::PageOutOfBounds {
                page: 7,
                page_count: 5
            })
        ));
    }

    #[test]
    fn rejects_any_page_when_document_has_zero_pages() {
        let error = parse_page_ranges("1", 0);
        assert!(matches!(
            error,
            Err(PdfError::PageOutOfBounds {
                page: 1,
                page_count: 0
            })
        ));
    }

    #[test]
    fn range_errors_map_to_translatable_codes() -> TestResult {
        let Err(invalid) = parse_page_ranges("", 5) else {
            return Err("empty input must fail".into());
        };
        assert_eq!(invalid.code(), ErrorCode::InvalidRange);

        let Err(out_of_bounds) = parse_page_ranges("6", 5) else {
            return Err("out-of-bounds page must fail".into());
        };
        assert_eq!(out_of_bounds.code(), ErrorCode::PageOutOfBounds);
        Ok(())
    }
}
