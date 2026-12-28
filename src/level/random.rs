//! The game's random numbers: .NET's `System.Random`, seeded from the level word.

/// .NET's seeded `System.Random` (the subtractive generator).
pub(super) struct NetRandom {
    seed_array: [i32; 56],
    inext: usize,
    inextp: usize,
}

const MBIG: i32 = i32::MAX;

#[expect(clippy::indexing_slicing, reason = "indices stay inside the table, as in the .NET source")]
impl NetRandom {
    pub(super) fn new(seed: i32) -> NetRandom {
        let mut sa = [0i32; 56];
        let subtraction = if seed == i32::MIN { i32::MAX } else { seed.abs() };
        let mut mj = 161_803_398 - subtraction;
        sa[55] = mj;
        let mut mk = 1i32;
        for i in 1..55 {
            let ii = (21 * i) % 55;
            sa[ii] = mk;
            mk = mj - mk;
            if mk < 0 {
                mk += MBIG;
            }
            mj = sa[ii];
        }
        for _ in 1..5 {
            for i in 1..56 {
                sa[i] = sa[i].wrapping_sub(sa[1 + (i + 30) % 55]);
                if sa[i] < 0 {
                    sa[i] += MBIG;
                }
            }
        }
        NetRandom { seed_array: sa, inext: 0, inextp: 21 }
    }

    fn internal_sample(&mut self) -> i32 {
        let mut i = self.inext + 1;
        if i >= 56 {
            i = 1;
        }
        let mut p = self.inextp + 1;
        if p >= 56 {
            p = 1;
        }
        let mut ret = self.seed_array[i].wrapping_sub(self.seed_array[p]);
        if ret == MBIG {
            ret -= 1;
        }
        if ret < 0 {
            ret += MBIG;
        }
        self.seed_array[i] = ret;
        self.inext = i;
        self.inextp = p;
        ret
    }

    pub(super) fn next_double(&mut self) -> f64 {
        f64::from(self.internal_sample()) * (1.0 / f64::from(MBIG))
    }

    /// A whole number from 0 up to, not including, `max`.
    #[expect(clippy::cast_possible_truncation, reason = "truncating is how .NET picks the number")]
    pub(super) fn next(&mut self, max: i32) -> i32 {
        // Kept as the game has it: the sample scaled, then cut to a whole number.
        (self.next_double() * f64::from(max)) as i32
    }

    /// One of `items`, or `None` (without drawing) if there are none.
    pub(super) fn choose<T: Copy>(&mut self, items: &[T]) -> Option<T> {
        if items.is_empty() {
            return None;
        }
        let n = self.next(i32::try_from(items.len()).unwrap_or(i32::MAX));
        items.get(usize::try_from(n).unwrap_or(0)).copied()
    }
}

/// The game's hash of a level word (FNV-1a over its letters, uppercased).
pub(super) fn stable_seed(word: &str) -> i32 {
    let mut h: u32 = 2_166_136_261;
    for b in word.bytes() {
        let c = b.to_ascii_uppercase();
        if c.is_ascii_uppercase() {
            h = (h ^ u32::from(c)).wrapping_mul(16_777_619);
        }
    }
    h.cast_signed()
}

/// A generator for one aspect of a level; each aspect has its own `salt`.
pub(super) fn rng(seed: i32, salt: i32) -> NetRandom {
    NetRandom::new((seed ^ salt) & 0x7FFF_FFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// First values of .NET's `new Random(42)`, a well-known reference sequence.
    #[test]
    fn matches_dotnet() {
        let mut r = NetRandom::new(42);
        let got: Vec<i32> = (0..3).map(|_| r.internal_sample()).collect();
        assert_eq!(got, [1_434_747_710, 302_596_119, 269_548_474]);
        let mut r = NetRandom::new(0);
        assert_eq!(r.next(100), 72);
    }
}
