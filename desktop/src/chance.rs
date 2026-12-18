//! Numbers that nobody can guess, for shuffling cards and hiding mines.
//!
//! A clock alone would give them away, so the processor sends random numbers from its own
//! system once at the start ([`crate::event::Kind::Seed`]). The same seed always gives the
//! same numbers, so every game can be played again, also in tests.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Chance {
    seed: u64,
}

impl Chance {
    pub const fn new(seed: u64) -> Self {
        Chance { seed }
    }

    /// Mixes something in. What was there before still counts.
    pub fn stir(&mut self, with: u64) {
        self.seed ^= with;
        self.number();
    }

    /// The next number, from the "splitmix64" recipe.
    pub fn number(&mut self) -> u64 {
        self.seed = self.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number below `end`, which must not be zero. All are equally likely, to within one in
    /// many millions.
    pub fn below(&mut self, end: u32) -> u32 {
        (((self.number() >> 32) * end as u64) >> 32) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_numbers_and_another_does_not() {
        let numbers = |seed| {
            let mut chance = Chance::new(seed);
            [0; 8].map(|_| chance.below(1_000_000))
        };
        assert_eq!(numbers(7), numbers(7));
        assert_ne!(numbers(7), numbers(8));
        // Known answers of the recipe for seed zero.
        let mut chance = Chance::new(0);
        assert_eq!(chance.number(), 0xe220_a839_7b1d_cdaf);
        assert_eq!(chance.number(), 0x6e78_9e6a_a1b9_65f4);
    }

    #[test]
    fn every_number_turns_up_about_equally_often() {
        let mut chance = Chance::new(1);
        let mut counts = [0u32; 52];
        for _ in 0..520_000 {
            counts[chance.below(52) as usize] += 1;
        }
        assert!(counts.iter().all(|c| (9_500..10_500).contains(c)), "{counts:?}");
    }

    #[test]
    fn stirring_in_the_same_thing_twice_does_not_undo_it() {
        let mut chance = Chance::new(5);
        chance.stir(9);
        chance.stir(9);
        assert_ne!(chance, Chance::new(5));
    }
}
