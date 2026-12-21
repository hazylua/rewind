use crate::audio_map::{PACKET_SAMPLES, SAMPLE_RATE};

const GAP: i64 = PACKET_SAMPLES;
const OVERLAP: i64 = SAMPLE_RATE / 50;
const JITTER: i64 = SAMPLE_RATE / 500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fit {
    pub silence: i64,
    pub skip: i64,
    pub repeat: bool,
}

pub fn place(end: i64, start: i64, samples: i64) -> Fit {
    let late = start - end;
    Fit { silence: late.max(0), skip: (-late).clamp(0, samples), repeat: false }
}

pub fn fit(end: i64, start: i64, samples: i64) -> Fit {
    let late = start - end;
    if late > GAP {
        Fit { silence: late, ..Fit::default() }
    } else if late < -OVERLAP {
        Fit { skip: (-late).min(samples), ..Fit::default() }
    } else if late < -JITTER {
        Fit { skip: 1.min(samples), ..Fit::default() }
    } else {
        Fit { repeat: late > JITTER, ..Fit::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: i64 = 480;

    fn length(fit: Fit) -> i64 {
        fit.silence - fit.skip + i64::from(fit.repeat) + BLOCK
    }

    #[test]
    fn jitter_changes_nothing() {
        for start in [1000 - JITTER, 1000, 1000 + JITTER] {
            assert_eq!(fit(1000, start, BLOCK), Fit::default());
        }
    }

    #[test]
    fn the_first_block_is_placed_exactly() {
        assert_eq!(place(1000, 1700, BLOCK), Fit { silence: 700, ..Fit::default() });
        assert_eq!(place(1000, 900, BLOCK), Fit { skip: 100, ..Fit::default() });
        assert_eq!(place(1000, 100, BLOCK), Fit { skip: BLOCK, ..Fit::default() });
    }

    #[test]
    fn a_gap_becomes_silence() {
        assert_eq!(fit(1000, 6000, BLOCK), Fit { silence: 5000, ..Fit::default() });
    }

    #[test]
    fn sound_that_is_already_there_is_left_out() {
        assert_eq!(fit(5000, 5000 - 1200, BLOCK), Fit { skip: BLOCK, ..Fit::default() });
        assert_eq!(fit(5000, 5000 - 1200, 4800), Fit { skip: 1200, ..Fit::default() });
    }

    #[test]
    fn follows_a_clock_that_runs_fast_or_slow() {
        for per_block in [480.1, 479.9] {
            let mut end = 0;
            for block in 0..360_000 {
                let start = (f64::from(block) * per_block) as i64;
                assert!((start - end).abs() <= JITTER + 1, "{} at block {block}", start - end);
                let fit = fit(end, start, BLOCK);
                assert_eq!(fit.silence, 0);
                end += length(fit);
            }
        }
    }
}
