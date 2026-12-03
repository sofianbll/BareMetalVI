//! Exclusive GPU-clock intervals of the passes sampled by the legacy diagnostic.

#[derive(Clone, Copy)]
pub(super) enum Class {
    Compute = 0,
    Render,
    Blit,
    Ambient,
    Other,
}

const CLASSES: usize = Class::Other as usize + 1;

#[derive(Default)]
pub(super) struct Coverage {
    pub exclusive: [u64; CLASSES],
    pub overlap: u64,
}

pub(super) fn coverage(intervals: &[(u64, u64, Class)]) -> Coverage {
    let mut edges = Vec::with_capacity(intervals.len() * 2);
    for &(start, end, class) in intervals {
        if start < end {
            edges.push((start, class as usize, 1));
            edges.push((end, class as usize, -1));
        }
    }
    edges.sort_unstable();
    let mut output = Coverage::default();
    let mut active = [0i32; CLASSES];
    let mut previous = 0;
    for (tick, class, delta) in edges {
        let duration = tick - previous;
        if duration != 0 {
            let mut classes = active.iter().enumerate().filter(|(_, count)| **count != 0);
            if let Some((only, _)) = classes.next() {
                if classes.next().is_some() {
                    output.overlap += duration;
                } else {
                    output.exclusive[only] += duration;
                }
            }
        }
        active[class] += delta;
        previous = tick;
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_encoders_do_not_count_the_same_gpu_tick_twice() {
        let spans = [
            (7, 10, Class::Blit),
            (3, 7, Class::Compute),
            (0, 5, Class::Render),
            (4, 6, Class::Compute),
            (10, 10, Class::Other),
        ];
        let result = coverage(&spans);
        assert_eq!(result.exclusive, [2, 3, 3, 0, 0]);
        assert_eq!(result.overlap, 2);
        assert_eq!(result.exclusive.iter().sum::<u64>() + result.overlap, 10);
    }
}
