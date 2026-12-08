//! The column step of Myers' bit-parallel edit-distance algorithm, shared by
//! the infix search in [`within_bounded_levenshtein`](super::within_bounded_levenshtein)
//! and the whole-sequence distance in
//! [`bounded_levenshtein_distance`](super::bounded_levenshtein_distance).
//!
//! The pattern is one 2-bit-packed DNA word of at most 32 bases. Instead of
//! filling an `(m+1)×(n+1)` dynamic-programming table, the vertical deltas of
//! one column are packed into two `u64` bit vectors and advanced one text base
//! at a time with word-wide bit operations. Each step reports how the score in
//! the bottom row (the whole pattern) changed.
//!
//! The two callers differ only in the bit shifted into row 0 of the horizontal
//! deltas ([`Boundary`]): row 0 stays 0 for an infix search, and grows by one
//! per text base for a whole-sequence distance.
//!
//! The recurrences follow Hyyrö's D0 spelling of Myers' algorithm. This is not
//! Wu–Manber/`agrep` NFA matching, and not Damerau (no transpositions).
//!
//! # References
//!
//! - Myers, G. (1999). A fast bit-vector algorithm for approximate string
//!   matching based on dynamic programming. *J. ACM* 46(3):395–415.
//!   <https://doi.org/10.1145/316542.316550>
//! - Hyyrö, H. (2001). Explaining and Extending the Bit-Parallel Approximate
//!   String Matching Algorithm of Myers. University of Tampere, Dept. of
//!   Computer and Information Sciences, Report A-2001-10.
//!   <https://researchportal.tuni.fi/en/publications/explaining-and-extending-the-bit-parallel-approximate-string-matc/>
//!
//! # Name map (ours → Myers 1999 → Hyyrö 2001)
//!
//! - `peq` → Peq → Peq
//! - `vp` → Pv → VP
//! - `vn` → Mv → VN
//! - `eq` → Eq → (pattern-match bits for the current text base)
//! - `x` → Xv → Xv
//! - `d0` → (related to Xh; D0 ≈ Xv | Xh) → D0
//! - `hp` → Ph → HP
//! - `hn` → Mh → HN

/// What row 0 of the table holds, which decides the bit shifted into it.
#[derive(Clone, Copy)]
pub(super) enum Boundary {
    /// Row 0 stays 0: the pattern may start anywhere in the text (infix).
    Infix,
    /// Row 0 is the text prefix length: the whole pattern is aligned to the
    /// whole text (global edit distance).
    Global,
}

/// One column of the table for a fixed pattern, advanced one text base at a time.
pub(super) struct MyersColumn {
    /// `peq[c]` has bit `i` set when pattern base `i` has 2-bit code `c`.
    peq: [u64; 4],
    /// The low `pattern_len` bits. Masking after every `!` and `<<` keeps high
    /// garbage out of the `(Eq & VP) + VP` carry chain, which otherwise wraps
    /// around the word and corrupts the low bits.
    mask: u64,
    /// The bit of the last pattern base, whose delta moves the score.
    top_bit: u64,
    shift_in: u64,
    vp: u64,
    vn: u64,
}

impl MyersColumn {
    /// Column 0 for the low `pattern_len` bases of `pattern`, against the
    /// empty text: every pattern base is a deletion, so the score starts at
    /// `pattern_len`.
    ///
    /// `pattern_len` must be between 1 and 32.
    #[inline]
    pub(super) fn new(pattern: u64, pattern_len: usize, boundary: Boundary) -> Self {
        debug_assert!((1..=32).contains(&pattern_len));
        let mut peq = [0u64; 4];
        for i in 0..pattern_len {
            peq[((pattern >> (2 * i)) & 0b11) as usize] |= 1 << i;
        }
        let mask = (1u64 << pattern_len) - 1;
        Self {
            peq,
            mask,
            top_bit: 1 << (pattern_len - 1),
            shift_in: match boundary {
                Boundary::Infix => 0,
                Boundary::Global => 1,
            },
            vp: mask,
            vn: 0,
        }
    }

    /// Advances to the next column for a text base with 2-bit `code`, and
    /// returns the change of the bottom-row score: -1, 0 or 1.
    #[inline]
    pub(super) fn step(&mut self, code: u64) -> i32 {
        let eq = self.peq[(code & 0b11) as usize];
        let x = eq | self.vn;
        let d0 = ((self.vp.wrapping_add(x & self.vp)) ^ self.vp) | x;
        let hn = self.vp & d0;
        let hp = self.vn | !(d0 | self.vp);

        let delta = if hp & self.top_bit != 0 {
            1
        } else if hn & self.top_bit != 0 {
            -1
        } else {
            0
        };

        let hp_shifted = ((hp << 1) | self.shift_in) & self.mask;
        self.vn = hp_shifted & d0;
        self.vp = ((hn << 1) | !(hp_shifted | d0)) & self.mask;
        delta
    }
}
