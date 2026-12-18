//! Where the columns or the rows of a sheet start, in pixels.

/// The starts of columns or rows, most of which have the same size.
#[derive(Debug, Clone)]
pub(crate) struct Steps {
    /// The size of one that has none of its own.
    usual: f64,
    /// Those with a size of their own in rising order, each with how much
    /// farther than usual the next one starts, all before it counted in.
    own: Vec<(u32, f64)>,
}

impl Steps {
    /// From the sizes that differ, in rising order.
    pub(crate) fn new(usual: f64, sizes: impl Iterator<Item = (u32, f64)>) -> Self {
        let mut sum = 0.0;
        let own = sizes
            .map(|(at, size)| {
                sum += size - usual;
                (at, sum)
            })
            .collect();
        Self { usual, own }
    }

    /// Where one starts.
    pub(crate) fn start(&self, n: u32) -> f64 {
        let before = self.own.partition_point(|x| x.0 < n);
        let more = before.checked_sub(1).map_or(0.0, |i| self.own[i].1);
        f64::from(n) * self.usual + more
    }

    /// The one that covers a place, of `count`. One that is hidden covers
    /// nothing.
    pub(crate) fn at(&self, place: f64, count: u32) -> u32 {
        let (mut low, mut high) = (0, count.max(1));
        // It starts at or before the place, and the next one after it.
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            if self.start(middle) <= place {
                low = middle;
            } else {
                high = middle;
            }
        }
        low
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_found_again() {
        let s = Steps::new(20.0, [(1, 0.0), (2, 50.0), (5, 7.0)].into_iter());
        assert_eq!(
            [0, 1, 2, 3, 5, 6].map(|n| s.start(n)),
            [0.0, 20.0, 20.0, 70.0, 110.0, 117.0]
        );
        assert_eq!(
            [0.0, 19.9, 20.0, 69.0, 70.0, 116.0, 117.0, 1e9].map(|p| s.at(p, 100)),
            [0, 0, 2, 2, 3, 5, 6, 99]
        );
    }
}
