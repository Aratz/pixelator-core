//! Single-word Myers bit-parallel bounded infix Levenshtein search.
//!
//! The pattern and text are both 2-bit-packed DNA (≤ 32 bases each, one `u64`
//! word; same little-endian packing as [`crate::encoding::encode_dna_2bit`]).
//! The search reports whether the *whole* pattern aligns to *any substring* of
//! the text within a bounded number of edits (substitutions + indels), i.e. an
//! infix (text-local) Levenshtein match with free end-gaps on the text side only.
//!
//! # Algorithm
//!
//! This is Myers' 1999 infix (semi-global) approximate string matching: after
//! column `j`, `score` is the edit distance from the whole pattern to the best
//! text substring *ending* at `j`. We short-circuit as soon as
//! `score <= max_edits`. Row 0 of the table stays 0 ([`Boundary::Infix`]), which
//! is what lets the match start anywhere in the text. The column step, the
//! references and the name map are in [`super::myers`]. This is **not** global
//! end-to-end Levenshtein; that is
//! [`bounded_levenshtein_distance`](super::bounded_levenshtein_distance).

use super::myers::{Boundary, MyersColumn};

/// Returns whether the packed `pattern` (low `2 * pattern_len` bits, base 0 in
/// the lowest bits) aligns to any substring of the packed `text` (low
/// `2 * text_len` bits) within `max_edits` edits (infix Levenshtein;
/// substitutions + indels).
///
/// Both `pattern_len` and `text_len` must be ≤ 32 (one `u64` of 2-bit codes).
/// Takes one word step per text base: O(n) for patterns of length ≤ 32.
pub fn within_bounded_levenshtein(
    pattern: u64,
    pattern_len: usize,
    text: u64,
    text_len: usize,
    max_edits: u32,
) -> bool {
    debug_assert!(pattern_len <= 32 && text_len <= 32);

    // Empty pattern aligns to the empty text substring with zero edits.
    if pattern_len == 0 {
        return true;
    }

    // Score against the empty text prefix: every pattern base is a deletion.
    let mut score = pattern_len as u32;
    if score <= max_edits {
        return true;
    }

    let mut column = MyersColumn::new(pattern, pattern_len, Boundary::Infix);
    for j in 0..text_len {
        score = score.wrapping_add_signed(column.step(text >> (2 * j)));

        if score <= max_edits {
            return true;
        }

        // The bottom-row score moves by at most one per column, so if even
        // driving it down every remaining column cannot reach the budget,
        // there is nothing left to find.
        let remaining = (text_len - j - 1) as u32;
        if score - max_edits > remaining {
            return false;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::encode_dna_2bit;

    fn matches(pattern: &[u8], text: &[u8], k: u32) -> bool {
        within_bounded_levenshtein(
            encode_dna_2bit(pattern),
            pattern.len(),
            encode_dna_2bit(text),
            text.len(),
            k,
        )
    }

    #[test]
    fn exact_substring_matches_at_zero_edits() {
        assert!(matches(b"ACGTACGT", b"ACGTACGT", 0));
        assert!(matches(b"ACGTACGT", b"TTTTACGTACGTTTT", 0));
    }

    #[test]
    fn single_substitution_needs_one_edit() {
        // Best substring "ACGTACCT" is one substitution from the pattern.
        assert!(!matches(b"ACGTACGT", b"TTTTACGTACCTTTT", 0));
        assert!(matches(b"ACGTACGT", b"TTTTACGTACCTTTT", 1));
    }

    #[test]
    fn single_deletion_needs_one_edit() {
        // Text "ACT" is the pattern "ACGT" with the G deleted.
        assert!(!matches(b"ACGT", b"ACT", 0));
        assert!(matches(b"ACGT", b"ACT", 1));
    }

    #[test]
    fn single_insertion_needs_one_edit() {
        // Text substring "ACAGT" is the pattern "ACGT" with an extra A inserted;
        // "ACGT" itself is not a contiguous substring here.
        assert!(!matches(b"ACGT", b"GGACAGTGG", 0));
        assert!(matches(b"ACGT", b"GGACAGTGG", 1));
    }

    #[test]
    fn distant_pattern_rejected_under_small_budget() {
        // "ACGTACGT" vs an all-G text: G matches only at pattern indices 2 and 6,
        // so at least six substitutions are required.
        assert!(!matches(b"ACGTACGT", b"GGGGGGGG", 1));
        assert!(!matches(b"ACGTACGT", b"GGGGGGGG", 5));
        assert!(matches(b"ACGTACGT", b"GGGGGGGG", 6));
    }

    #[test]
    fn empty_text_needs_full_length_deletions() {
        // With no text, the only alignment deletes every pattern base.
        assert!(!matches(b"ACGT", b"", 3));
        assert!(matches(b"ACGT", b"", 4));
    }

    #[test]
    fn empty_pattern_always_matches() {
        // Empty pattern aligns to the empty substring with zero edits.
        assert!(matches(b"", b"", 0));
        assert!(matches(b"", b"ACGT", 0));
    }

    #[test]
    fn budget_at_least_pattern_length_matches_without_scan() {
        // Score starts at m; if max_edits >= m the empty alignment already wins.
        // Homopolymer vs its complement has infix distance m, so k = m-1 fails.
        assert!(!matches(b"AAAA", b"CCCC", 3));
        assert!(matches(b"AAAA", b"CCCC", 4));
    }

    #[test]
    fn exact_match_at_text_start_and_end() {
        assert!(matches(b"ACGT", b"ACGTTTTT", 0));
        assert!(matches(b"ACGT", b"TTTTACGT", 0));
        // Near-miss only at the opposite end still fails at zero edits.
        assert!(!matches(b"ACGT", b"ACGCTTTT", 0));
        assert!(!matches(b"ACGT", b"TTTTACGC", 0));
    }

    #[test]
    fn two_substitutions_need_two_edits() {
        // Best substring "ACCTACCT" differs from "ACGTACGT" at two sites.
        assert!(!matches(b"ACGTACGT", b"TTTTACCTACCTTTTT", 1));
        assert!(matches(b"ACGTACGT", b"TTTTACCTACCTTTTT", 2));
    }

    #[test]
    fn substitution_plus_deletion_needs_two_edits() {
        // "ATT" from "ACGT": delete C and substitute G→T (length gap blocks any
        // single-edit path).
        assert!(!matches(b"ACGT", b"GGATTGG", 1));
        assert!(matches(b"ACGT", b"GGATTGG", 2));
    }

    #[test]
    fn length_32_exact_and_near_miss() {
        let pattern = b"ACGTACGTACGTACGTACGTACGTACGTACGT";
        assert_eq!(pattern.len(), 32);
        assert!(matches(pattern, pattern, 0));

        // One substitution in the middle of an otherwise exact text.
        let mut near = pattern.to_vec();
        near[16] = b'T'; // was A
        assert!(!matches(pattern, &near, 0));
        assert!(matches(pattern, &near, 1));

        // Unrelated length-32 text needs many edits; reject under a tight budget.
        let distant = b"GGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGG";
        assert!(!matches(pattern, distant, 1));
    }

    #[test]
    fn repeated_bases_exercise_multi_bit_peq() {
        // Homopolymer pattern: peq[A] has several bits set.
        assert!(matches(b"AAAA", b"AAAA", 0));
        // One deletion short of the pattern.
        assert!(!matches(b"AAAA", b"AAA", 0));
        assert!(matches(b"AAAA", b"AAA", 1));
        // One insertion; exact "AAAA" is still a substring of "AAAAA".
        assert!(matches(b"AAAA", b"AAAAA", 0));
    }

    #[test]
    fn infix_match_ignores_flanking_text() {
        // Pattern is an interior exact substring; free end-gaps on the text side.
        assert!(matches(b"ACGT", b"TTTTACGTAAAA", 0));
        // Same pattern is not a prefix or suffix of the full text.
        assert!(!b"TTTTACGTAAAA".starts_with(b"ACGT"));
        assert!(!b"TTTTACGTAAAA".ends_with(b"ACGT"));
    }
}
