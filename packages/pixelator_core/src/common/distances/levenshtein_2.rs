//! Constant-time check for Levenshtein (edit) distance ≤ 2 between two
//! equal-length, 2-bit-packed DNA sequences.
//!
//! Two sequences of the same length need as many insertions as deletions to
//! turn one into the other, so they are within two edits exactly when either
//!
//! - they differ by at most two substitutions (Hamming ≤ 2), or
//! - one insertion and one deletion, with no substitution, turn one into the
//!   other. The sequences then agree on a common prefix, agree with a one-base
//!   shift in the middle, and agree again on a common suffix.
//!
//! The second case is checked with a few word-wide bit operations instead of a
//! dynamic-programming table. It is what a single indel inside a fixed-length
//! UMI window looks like: the bases after the indel shift by one, and one base
//! enters or leaves at the window's edge.
//!
//! Sequences shorter than 32 bases are compared as if padded to 32 with `A`
//! (code 0), which is how they sit in a `u64`. Padding both sequences with the
//! same suffix does not change their edit distance, so the result holds for
//! any length up to 32 as long as both sequences have the same length.

const SYMBOL_LOW_BITS: u64 = 0x5555_5555_5555_5555;

/// One bit per differing symbol, at the low bit of the symbol's 2-bit slot.
pub(super) fn symbol_mismatches(a: u64, b: u64) -> u64 {
    let x = a ^ b;
    (x | (x >> 1)) & SYMBOL_LOW_BITS
}

/// Whether one insertion plus one deletion turn `a` into `b`.
///
/// Takes the symbol mismatch mask of `a` and `b`, which must be non-zero.
fn one_insertion_one_deletion(a: u64, b: u64, mismatches: u64) -> bool {
    // Common prefix and suffix, in symbols. The suffix count uses the top bit
    // of each 2-bit slot being clear, which `symbol_mismatches` guarantees.
    let prefix = mismatches.trailing_zeros() / 2;
    let suffix = mismatches.leading_zeros() / 2;
    // The shifted middle runs from the end of the prefix up to, but not
    // including, the base that leaves just before the suffix.
    let middle_end = 31 - suffix;
    if prefix >= middle_end {
        return true;
    }
    let middle = SYMBOL_LOW_BITS & ((1u64 << (2 * middle_end)) - 1) & !((1u64 << (2 * prefix)) - 1);
    // `a >> 2` lines `a[k + 1]` up with `b[k]`: `a` has the extra base at the
    // start of the middle and `b` has it at the end. `b >> 2` is the mirror.
    symbol_mismatches(a >> 2, b) & middle == 0 || symbol_mismatches(b >> 2, a) & middle == 0
}

/// Returns whether two equal-length 2-bit-packed DNA sequences are within
/// Levenshtein distance 2 (substitutions, insertions and deletions).
pub fn within_levenshtein_2(a: u64, b: u64) -> bool {
    levenshtein_2_distance(a, b).is_some()
}

/// Levenshtein distance between two equal-length 2-bit-packed DNA sequences
/// when it is at most 2, or `None` when it is larger.
pub fn levenshtein_2_distance(a: u64, b: u64) -> Option<u8> {
    let mismatches = symbol_mismatches(a, b);
    // For equal lengths, one edit can only be a substitution, so a distance
    // of 0 or 1 is the Hamming distance, and Hamming 2 is edit distance 2.
    let hamming = mismatches.count_ones() as u8;
    if hamming <= 2 {
        return Some(hamming);
    }
    one_insertion_one_deletion(a, b, mismatches).then_some(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::encode_dna_2bit;

    fn distance(a: &[u8], b: &[u8]) -> Option<u8> {
        levenshtein_2_distance(encode_dna_2bit(a), encode_dna_2bit(b))
    }

    /// Textbook dynamic-programming edit distance, as the reference.
    fn edit_distance(a: &[u8], b: &[u8]) -> usize {
        let mut previous: Vec<usize> = (0..=b.len()).collect();
        for i in 1..=a.len() {
            let mut current = vec![i; b.len() + 1];
            for j in 1..=b.len() {
                current[j] = (previous[j] + 1)
                    .min(current[j - 1] + 1)
                    .min(previous[j - 1] + usize::from(a[i - 1] != b[j - 1]));
            }
            previous = current;
        }
        previous[b.len()]
    }

    /// xorshift64, so the randomized test needs no extra dependency.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }

        fn base(&mut self) -> u8 {
            b"ACGT"[self.below(4)]
        }
    }

    /// Applies `edits` random substitutions, insertions or deletions to `a`,
    /// then trims or fills with random bases back to `a`'s length, the way a
    /// fixed-length UMI window is cut from a read.
    fn mutate(rng: &mut Rng, a: &[u8], edits: usize) -> Vec<u8> {
        let mut b = a.to_vec();
        for _ in 0..edits {
            match rng.below(3) {
                0 if !b.is_empty() => {
                    let i = rng.below(b.len());
                    b[i] = rng.base();
                }
                1 => {
                    let i = rng.below(b.len() + 1);
                    let base = rng.base();
                    b.insert(i, base);
                }
                _ if !b.is_empty() => {
                    let i = rng.below(b.len());
                    b.remove(i);
                }
                _ => {}
            }
        }
        while b.len() < a.len() {
            b.push(rng.base());
        }
        b.truncate(a.len());
        b
    }

    #[test]
    fn substitutions_count_as_hamming_up_to_two() {
        assert_eq!(distance(b"ACGTACGT", b"ACGTACGT"), Some(0));
        assert_eq!(distance(b"ACGTACGT", b"ACCTACGT"), Some(1));
        assert_eq!(distance(b"ACGTACGT", b"ACCTACCT"), Some(2));
        assert_eq!(distance(b"ACGTACGT", b"TCCTACCT"), None);
    }

    #[test]
    fn indel_inside_the_window_is_two_edits_but_not_within_hamming_two() {
        // An extra T after position 4 shifts the rest right, and the last base
        // leaves the window: one insertion plus one deletion at the end.
        let a = b"ACGTACGTACGTACGTACGTACGTACGT";
        let b = b"ACGTTACGTACGTACGTACGTACGTACG";
        let (pa, pb) = (encode_dna_2bit(a), encode_dna_2bit(b));
        assert!(!crate::common::distances::within_hamming_distance(
            pa, pb, 2
        ));
        assert_eq!(levenshtein_2_distance(pa, pb), Some(2));
        assert_eq!(levenshtein_2_distance(pb, pa), Some(2));
    }

    #[test]
    fn whole_window_shift_by_one_is_two_edits() {
        // The first base is lost and a new one enters at the end.
        assert_eq!(distance(b"ACGTTGCAAC", b"CGTTGCAACG"), Some(2));
    }

    #[test]
    fn insertion_and_deletion_at_both_inner_positions() {
        // Insert G after position 2 and delete the C at position 6.
        assert_eq!(distance(b"AATTACTTAA", b"AATGTATTAA"), Some(2));
    }

    #[test]
    fn shift_with_an_extra_substitution_is_more_than_two_edits() {
        // As the whole-window shift above, plus a substitution in the middle.
        assert_eq!(distance(b"ACGTTGCAAC", b"CGTAGCAACG"), None);
    }

    #[test]
    fn full_32_base_words_use_every_symbol() {
        let a = b"ACGTACGTACGTACGTACGTACGTACGTACGT";
        let b = b"CGTACGTACGTACGTACGTACGTACGTACGTA";
        assert_eq!(distance(a, b), Some(2));
        let c = b"GGGGACGTACGTACGTACGTACGTACGTACGT";
        assert_eq!(distance(a, c), None);
    }

    #[test]
    fn agrees_with_dynamic_programming_on_random_pairs() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for round in 0..200_000 {
            let length = [4, 10, 16, 28, 28, 28, 32][round % 7];
            let a: Vec<u8> = (0..length).map(|_| rng.base()).collect();
            let b = if round % 10 == 0 {
                (0..length).map(|_| rng.base()).collect()
            } else {
                let edits = 1 + rng.below(3);
                mutate(&mut rng, &a, edits)
            };
            let expected = edit_distance(&a, &b);
            let expected = (expected <= 2).then_some(expected as u8);
            assert_eq!(
                distance(&a, &b),
                expected,
                "{} vs {}",
                String::from_utf8_lossy(&a),
                String::from_utf8_lossy(&b)
            );
            assert_eq!(
                within_levenshtein_2(encode_dna_2bit(&a), encode_dna_2bit(&b)),
                expected.is_some()
            );
        }
    }
}
