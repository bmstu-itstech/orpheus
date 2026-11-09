//! AUD-20 shuffle: no repeats until every item was played; history for "previous".

/// Small deterministic PRNG (xorshift64*) — no external dependency needed for shuffling.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }
    pub fn from_time() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        Self::new(nanos ^ 0x9E37_79B9_7F4A_7C15)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }
}

/// A bag of item indices drawn without replacement.
#[derive(Debug, Clone)]
pub struct ShuffleBag<T: Clone + PartialEq> {
    remaining: Vec<T>,
    rng: Rng,
    last: Option<T>,
}

impl<T: Clone + PartialEq> ShuffleBag<T> {
    pub fn new(rng: Rng) -> Self {
        Self {
            remaining: Vec::new(),
            rng,
            last: None,
        }
    }

    /// Draw the next item from `all`. Items no longer in `all` are dropped; new ones are added
    /// to the current round. When a round ends a new one starts, never beginning with the item
    /// that ended the previous round (unless there is only one item).
    pub fn next(&mut self, all: &[T]) -> Option<T> {
        if all.is_empty() {
            return None;
        }
        self.remaining.retain(|x| all.contains(x));
        if self.remaining.is_empty() {
            self.remaining = all.to_vec();
            if all.len() > 1 {
                if let Some(last) = &self.last {
                    self.remaining.retain(|x| x != last);
                    let pick = self.rng.below(self.remaining.len());
                    let first = self.remaining.swap_remove(pick);
                    self.remaining.push(last.clone());
                    self.last = Some(first.clone());
                    return Some(first);
                }
            }
        }
        let pick = self.rng.below(self.remaining.len());
        let item = self.remaining.swap_remove(pick);
        self.last = Some(item.clone());
        Some(item)
    }

    pub fn reset(&mut self) {
        self.remaining.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn aud_20_shuffle_no_repeats_until_exhausted(n in 1usize..40, seed in any::<u64>(), rounds in 1usize..4) {
            let all: Vec<usize> = (0..n).collect();
            let mut bag = ShuffleBag::new(super::Rng::new(seed));
            let mut prev_last = None;
            for _ in 0..rounds {
                let mut seen = std::collections::HashSet::new();
                let mut first = None;
                for _ in 0..n {
                    let x = bag.next(&all).unwrap();
                    if first.is_none() { first = Some(x); }
                    prop_assert!(seen.insert(x), "repeat before exhaustion");
                    prev_last = Some(x);
                }
                prop_assert_eq!(seen.len(), n);
                let _ = first;
            }
            let _ = prev_last;
        }

        #[test]
        fn aud_20_new_round_does_not_start_with_last(n in 2usize..20, seed in any::<u64>()) {
            let all: Vec<usize> = (0..n).collect();
            let mut bag = ShuffleBag::new(super::Rng::new(seed));
            let mut last = 0;
            for _ in 0..n { last = bag.next(&all).unwrap(); }
            let first_of_next = bag.next(&all).unwrap();
            prop_assert_ne!(first_of_next, last);
        }
    }
}
