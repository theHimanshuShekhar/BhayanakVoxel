//! How much GPU time tiles may take, and what a tile of each level costs. No GPU in it.

/// The levels told apart; any above share the last one.
const LEVELS: usize = 32;
/// What a tile is taken to cost before any has been measured, in ms.
const GUESS_MS: f64 = 0.5;
const LEAST_MS: f64 = 0.000_1;

/// What a tile of each level has cost on the GPU, in ms.
pub(super) struct Pacer {
    /// 0 for a level not yet measured.
    ms: [f64; LEVELS],
}

impl Pacer {
    pub fn new() -> Pacer {
        Pacer { ms: [0.0; LEVELS] }
    }

    fn at(level: u8) -> usize {
        usize::from(level).min(LEVELS - 1)
    }

    pub fn measured(&self, level: u8) -> bool {
        self.ms[Pacer::at(level)] > 0.0
    }

    /// What a tile of `level` is taken to cost: what it did, or for a level not seen yet what
    /// the dearest of the others did.
    pub fn cost(&self, level: u8) -> f64 {
        let own = self.ms[Pacer::at(level)];
        if own > 0.0 {
            return own;
        }
        let dearest = self.ms.iter().fold(0.0_f64, |a, &b| a.max(b));
        if dearest > 0.0 { dearest } else { GUESS_MS }
    }

    /// Takes a tile of `level` to cost `ms`, as if that had been measured.
    #[cfg(test)]
    pub fn take_as(&mut self, level: u8, ms: f64) {
        self.ms[Pacer::at(level)] = ms;
    }

    /// Learns from a batch that was taken to cost `estimated` ms and took `took`. `planned` is
    /// each of its levels with the cost it was given. A dearer tile counts at once; a cheaper
    /// one at most halves what is believed, so that a batch rarely takes more than its share.
    pub fn ran(&mut self, planned: &[(u8, f64)], estimated: f64, took: f64) {
        let ratio = took / estimated;
        for &(level, was) in planned {
            let ms = &mut self.ms[Pacer::at(level)];
            *ms = (was * ratio).max(0.5 * *ms).max(LEAST_MS);
        }
    }
}
