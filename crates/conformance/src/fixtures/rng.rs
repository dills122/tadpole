//! Small deterministic generator (SplitMix64). No external crates, so a seed
//! gives the same bytes on every machine and toolchain.

pub(crate) struct Rng(u64);

impl Rng {
    /// Independent stream per (seed, tag, index), so editing one file's
    /// recipe never shifts the bytes of another.
    pub fn stream(seed: u64, tag: &str, index: u64) -> Self {
        // FNV-1a over the tag, then mix in seed and index.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in tag.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        let mut r = Rng(h ^ seed.rotate_left(17) ^ index.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        r.next_u64();
        r
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform-enough value in `0..n` (`n > 0`). Bias is irrelevant for fixtures.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    pub fn fill(&mut self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(8) {
            let bytes = self.next_u64().to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
    }

    /// Plain-English filler text of exactly `len` bytes. Fixed word list, so
    /// nothing in it can look like a credential.
    pub fn text(&mut self, len: usize) -> Vec<u8> {
        const WORDS: [&str; 32] = [
            "alder", "birch", "cedar", "dogwood", "elm", "fir", "ginkgo", "hazel", "ironwood",
            "juniper", "kauri", "larch", "maple", "nutmeg", "oak", "pine", "quince", "rowan",
            "spruce", "teak", "umbrella", "viburnum", "willow", "yew", "acacia", "banyan",
            "cypress", "date", "ebony", "fig", "grove", "holly",
        ];
        let mut out = Vec::with_capacity(len + 16);
        let mut col = 0;
        while out.len() < len {
            let w = WORDS[self.below(WORDS.len())];
            out.extend_from_slice(w.as_bytes());
            col += 1;
            if col == 8 {
                out.push(b'\n');
                col = 0;
            } else {
                out.push(b' ');
            }
        }
        out.truncate(len);
        out
    }
}
