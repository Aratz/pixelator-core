//! Bounded Levenshtein (edit) distance between two equal-length, 2-bit-packed
//! DNA sequences, for any bound.
//!
//! [`levenshtein_2_distance`](super::levenshtein_2_distance) answers the bound
//! of 2 with a few word operations. Above 2 the edits can sit in too many
//! places for that, so this module computes the whole-sequence (global) edit
//! distance with the bit-vector form of the dynamic-programming table: Myers'
//! algorithm in Hyyrö's D0 spelling, as in
//! [`within_bounded_levenshtein`](super::within_bounded_levenshtein). That
//! module searches for the pattern anywhere in the text (infix). Here the
//! horizontal shift brings in a `1` at row 0, which makes the score the
//! distance between the two whole sequences.
//!
//! Sequences shorter than 32 bases are compared as if padded to 32 with `A`
//! (code 0), which is how they sit in a `u64`. A common prefix or suffix does
//! not change the edit distance, so the padding does not either, and both are
//! stripped before the table is computed.
//!
//! # References
//!
//! - Myers, G. (1999). A fast bit-vector algorithm for approximate string
//!   matching based on dynamic programming. *J. ACM* 46(3):395–415.
//!   <https://doi.org/10.1145/316542.316550>
//! - Hyyrö, H. (2001). Explaining and Extending the Bit-Parallel Approximate
//!   String Matching Algorithm of Myers. University of Tampere, Report
//!   A-2001-10.

use super::levenshtein_2::symbol_mismatches;

/// Levenshtein distance between two equal-length 2-bit-packed DNA sequences
/// when it is at most `max_distance`, or `None` when it is larger.
///
/// Takes one word step per base that is not part of the common prefix or
/// suffix, and stops early once the bound can no longer be met.
pub fn bounded_levenshtein_distance(a: u64, b: u64, max_distance: u8) -> Option<u8> {
    let mismatches = symbol_mismatches(a, b);
    if mismatches == 0 {
        return Some(0);
    }
    // Bases from the first to the last mismatch, both included. The suffix
    // count relies on the top bit of each 2-bit slot being clear.
    let prefix = mismatches.trailing_zeros() / 2;
    let length = (32 - mismatches.leading_zeros() / 2 - prefix) as usize;
    let pattern = a >> (2 * prefix);
    let text = b >> (2 * prefix);
    let max_distance = u32::from(max_distance);

    // `peq[c]` has bit `i` set when pattern base `i` has code `c`.
    let mut peq = [0u64; 4];
    for i in 0..length {
        peq[((pattern >> (2 * i)) & 0b11) as usize] |= 1 << i;
    }
    let mask = (1u64 << length) - 1;
    let top_bit = 1u64 << (length - 1);

    // Column 0: the distance from each pattern prefix to the empty text.
    let mut vp = mask;
    let mut vn = 0u64;
    let mut score = length as u32;
    for j in 0..length {
        let eq = peq[((text >> (2 * j)) & 0b11) as usize];
        let x = eq | vn;
        let d0 = ((vp.wrapping_add(x & vp)) ^ vp) | x;
        let hn = vp & d0;
        let hp = vn | !(d0 | vp);
        if hp & top_bit != 0 {
            score += 1;
        } else if hn & top_bit != 0 {
            score -= 1;
        }
        // The score moves by at most one per remaining column.
        let remaining = (length - j - 1) as u32;
        if score > max_distance + remaining {
            return None;
        }
        // The `| 1` keeps row 0 at the text prefix length (global distance).
        let hp_shifted = ((hp << 1) | 1) & mask;
        vn = hp_shifted & d0;
        vp = ((hn << 1) | !(hp_shifted | d0)) & mask;
    }
    (score <= max_distance).then_some(score as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::distances::levenshtein_2_distance;
    use crate::encoding::encode_dna_2bit;

    fn distance(a: &[u8], b: &[u8], max_distance: u8) -> Option<u8> {
        bounded_levenshtein_distance(encode_dna_2bit(a), encode_dna_2bit(b), max_distance)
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
    /// then trims or fills with random bases back to `a`'s length.
    fn mutate(rng: &mut Rng, a: &[u8], edits: usize) -> Vec<u8> {
        let mut b = a.to_vec();
        for _ in 0..edits {
            match rng.below(3) {
                0 => {
                    let i = rng.below(b.len());
                    b[i] = rng.base();
                }
                1 => {
                    let i = rng.below(b.len() + 1);
                    let base = rng.base();
                    b.insert(i, base);
                }
                _ if b.len() > 1 => {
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
    fn equal_sequences_are_distance_zero() {
        assert_eq!(distance(b"ACGTACGT", b"ACGTACGT", 0), Some(0));
    }

    #[test]
    fn two_indels_shift_a_stretch_by_two() {
        // Two bases inserted after position 4 and the last two bases dropped:
        // two insertions and two deletions.
        let a = b"ACGTACGTACGTACGTACGTACGTACGT";
        let b = b"ACGTTTACGTACGTACGTACGTACGTAC";
        assert_eq!(distance(a, b, 3), None);
        assert_eq!(distance(a, b, 4), Some(4));
        assert_eq!(distance(a, b, 10), Some(4));
    }

    #[test]
    fn shift_with_a_substitution_is_three_edits() {
        // A one-base shift of the whole window plus a substitution inside it,
        // which the bound-2 check rejects.
        assert_eq!(distance(b"ACGTTGCAAC", b"CGTAGCAACG", 2), None);
        assert_eq!(distance(b"ACGTTGCAAC", b"CGTAGCAACG", 3), Some(3));
    }

    #[test]
    fn full_32_base_words_use_every_symbol() {
        let a = b"ACGTACGTACGTACGTACGTACGTACGTACGT";
        let b = b"GTACGTACGTACGTACGTACGTACGTACGTAC";
        assert_eq!(distance(a, b, 4), Some(4));
        assert_eq!(distance(a, b, 3), None);
    }

    #[test]
    fn agrees_with_dynamic_programming_on_random_pairs() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for round in 0..100_000 {
            let length = [4, 10, 16, 28, 28, 28, 32][round % 7];
            let a: Vec<u8> = (0..length).map(|_| rng.base()).collect();
            let b = if round % 10 == 0 {
                (0..length).map(|_| rng.base()).collect()
            } else {
                let edits = 1 + rng.below(6);
                mutate(&mut rng, &a, edits)
            };
            let expected = edit_distance(&a, &b);
            for max_distance in 0..=8u8 {
                let expected = (expected <= usize::from(max_distance)).then_some(expected as u8);
                assert_eq!(
                    distance(&a, &b, max_distance),
                    expected,
                    "{} vs {} within {max_distance}",
                    String::from_utf8_lossy(&a),
                    String::from_utf8_lossy(&b)
                );
            }
        }
    }

    #[test]
    fn agrees_with_the_bound_two_check() {
        let mut rng = Rng(0x2545_F491_4F6C_DD1D);
        for _ in 0..100_000 {
            let a = rng.next();
            let b = if rng.below(2) == 0 {
                rng.next()
            } else {
                let length = 32;
                let bases: Vec<u8> = (0..length)
                    .map(|i| b"ACGT"[((a >> (2 * i)) & 3) as usize])
                    .collect();
                let edits = 1 + rng.below(3);
                encode_dna_2bit(&mutate(&mut rng, &bases, edits))
            };
            assert_eq!(
                bounded_levenshtein_distance(a, b, 2),
                levenshtein_2_distance(a, b)
            );
        }
    }
}
