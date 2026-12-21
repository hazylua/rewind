//! Which segment an audio packet belongs to: the one its start time falls in.

use crate::time::Ticks;

pub const SAMPLE_RATE: i64 = 48_000;
/// Samples in one AAC packet.
pub const PACKET_SAMPLES: i64 = 1024;

/// The time of a sample, counted from the start of the buffer.
pub fn sample_time(sample: i64) -> Ticks {
    Ticks((i128::from(sample) * i128::from(Ticks::PER_SECOND) / i128::from(SAMPLE_RATE)) as i64)
}

/// The first sample at or after `time`.
pub fn sample_at(time: Ticks) -> i64 {
    let samples = i128::from(time.0) * i128::from(SAMPLE_RATE);
    -((-samples).div_euclid(i128::from(Ticks::PER_SECOND))) as i64
}

/// How many of these packets start before `boundary`. The rest go to the segment
/// that starts there. `first_samples` is in order.
pub fn packets_before(first_samples: &[i64], boundary: Ticks) -> usize {
    let boundary = sample_at(boundary);
    first_samples.partition_point(|sample| *sample < boundary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_between_samples_and_time() {
        assert_eq!(sample_time(48_000), Ticks::from_seconds(1));
        assert_eq!(sample_at(Ticks::from_seconds(1)), 48_000);
        assert_eq!(sample_time(-1024), Ticks(-213_333));
        for sample in [-1024, 0, 1, 1024, 999_999_999] {
            assert!((sample_at(sample_time(sample)) - sample).abs() <= 1);
        }
    }

    #[test]
    fn a_packet_on_the_boundary_starts_the_next_segment() {
        let packets = [46_080, 47_104, 48_000, 49_024];
        assert_eq!(packets_before(&packets, Ticks::from_seconds(1)), 2);
    }

    #[test]
    fn a_packet_across_the_boundary_stays_in_the_earlier_segment() {
        assert_eq!(packets_before(&[47_999, 49_023], Ticks::from_seconds(1)), 1);
    }

    #[test]
    fn every_packet_lands_in_exactly_one_segment() {
        let packets: Vec<i64> = (-1..500).map(|n| n * PACKET_SAMPLES).collect();
        let boundaries = [2.0, 4.0069, 6.5, 9.0].map(|s| Ticks((s * 1e7) as i64));
        let mut rest = &packets[..];
        let mut seen = Vec::new();
        for boundary in boundaries {
            let (before, after) = rest.split_at(packets_before(rest, boundary));
            assert!(before.iter().all(|sample| sample_time(*sample) < boundary));
            seen.extend_from_slice(before);
            rest = after;
        }
        seen.extend_from_slice(rest);
        assert_eq!(seen, packets);
    }
}
