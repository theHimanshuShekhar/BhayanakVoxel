use std::time::Instant;

/// Runs `f` three times: the last result, the middle time and the least and greatest, in ms.
pub fn thrice<R>(mut f: impl FnMut() -> R) -> (R, Time) {
    let mut times = [0.0f64; 3];
    let mut out = None;
    for t in &mut times {
        drop(out.take());
        let start = Instant::now();
        out = Some(f());
        *t = start.elapsed().as_secs_f64() * 1e3;
    }
    times.sort_by(f64::total_cmp);
    (
        out.expect("ran"),
        Time {
            mid: times[1],
            low: times[0],
            high: times[2],
        },
    )
}

#[derive(Clone, Copy)]
pub struct Time {
    pub mid: f64,
    pub low: f64,
    pub high: f64,
}

impl std::fmt::Display for Time {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:.3} ms ({:.3}–{:.3})", self.mid, self.low, self.high)
    }
}
