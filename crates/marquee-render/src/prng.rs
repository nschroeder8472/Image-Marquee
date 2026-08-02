//! The one random number generator this crate has.
//!
//! Written out rather than pulled from `rand`, on purpose. `rand`'s algorithm
//! is not a stability guarantee across versions, so a routine minor bump would
//! silently change every seeded background and invalidate every golden image
//! (constraint #3). Xorshift64* is eight lines, and those eight lines are the
//! guarantee.
//!
//! At the crate root rather than inside `layout/` because both layers need it —
//! `layout::background` places mesh blobs with it and `raster::texture` grains
//! with it — and `raster/` is permitted to import the `DrawList` IR from
//! `layout/` and nothing else. A determinism primitive shared by two layers
//! belongs to neither.

use marquee_scene::Seed;

/// Xorshift64*, as published by Vigna.
pub struct Prng(u64);

impl Prng {
    /// `salt` separates uses of the same document seed, so blob placement and
    /// grain do not move in lockstep when an author nudges `seed`.
    pub fn seeded(seed: Seed, salt: u64) -> Self {
        // The generator's one forbidden state is zero, and `"seed": 0` is what
        // an author writes first.
        Self((seed.0 ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15)).max(1))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A value in `0.0..1.0`. Built from the top 24 bits, which is exactly the
    /// precision an `f32` mantissa can hold without rounding surprises.
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u32 << 24) as f32
    }

    /// A value in `-1.0..1.0`, for jitter around a stated position.
    pub fn signed(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(seed: u64, salt: u64, count: usize) -> Vec<f32> {
        let mut prng = Prng::seeded(Seed(seed), salt);
        (0..count).map(|_| prng.unit()).collect()
    }

    #[test]
    fn the_same_seed_produces_the_same_sequence() {
        assert_eq!(take(4711, 0, 8), take(4711, 0, 8));
    }

    #[test]
    fn a_different_seed_produces_a_different_sequence() {
        assert_ne!(take(4711, 0, 8), take(4712, 0, 8));
    }

    #[test]
    fn a_different_salt_separates_two_uses_of_one_seed() {
        assert_ne!(take(4711, 0, 8), take(4711, 1, 8));
    }

    #[test]
    fn a_zero_seed_still_generates() {
        let values = take(0, 0, 4);

        assert!(values.iter().any(|value| *value != 0.0), "zero is xorshift's dead state");
    }

    #[test]
    fn values_stay_inside_the_unit_interval() {
        let values = take(99, 7, 256);

        assert!(values.iter().all(|value| (0.0..1.0).contains(value)));
    }

    #[test]
    fn signed_values_straddle_zero() {
        let mut prng = Prng::seeded(Seed(12), 3);
        let values: Vec<f32> = (0..256).map(|_| prng.signed()).collect();

        assert!(values.iter().any(|v| *v < 0.0) && values.iter().any(|v| *v > 0.0));
    }
}
