//! Rhythm generators.

/// A Euclidean rhythm: `hits` onsets spread as evenly as `steps` allow, moved `rotate` steps
/// later. Unrotated, it starts on a hit. `euclidean(3, 8, 0)` is `x..x..x.`.
///
/// More hits than steps fill every step, and no steps make an empty rhythm.
#[must_use]
pub fn euclidean(hits: usize, steps: usize, rotate: usize) -> Vec<bool> {
    let hits = hits.min(steps);
    let mut out: Vec<bool> = (0..steps).map(|i| (i * hits) % steps < hits).collect();
    if steps > 0 {
        out.rotate_right(rotate % steps);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(hits: usize, steps: usize, rotate: usize) -> String {
        euclidean(hits, steps, rotate)
            .into_iter()
            .map(|hit| if hit { 'x' } else { '.' })
            .collect()
    }

    #[test]
    fn hits_are_spread_evenly() {
        assert_eq!(drawn(3, 8, 0), "x..x..x.");
        assert_eq!(drawn(4, 16, 0), "x...x...x...x...");
        assert_eq!(drawn(5, 8, 0), "x.x.xx.x");
    }

    #[test]
    fn rotation_moves_hits_later_and_goes_round() {
        assert_eq!(drawn(4, 16, 2), "..x...x...x...x.");
        assert_eq!(drawn(3, 8, 9), drawn(3, 8, 1));
    }

    #[test]
    fn the_edges_do_not_panic() {
        assert_eq!(drawn(0, 4, 0), "....");
        assert_eq!(drawn(9, 4, 0), "xxxx");
        assert_eq!(drawn(3, 0, 5), "");
    }
}
