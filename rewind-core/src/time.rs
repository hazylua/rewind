use std::ops::{Add, Sub};

/// Time in units of 100 ns on the QPC clock, the unit WGC and WASAPI report.
/// Also used for the distance between two such times.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ticks(pub i64);

impl Ticks {
    pub const PER_SECOND: i64 = 10_000_000;

    pub const fn from_seconds(seconds: i64) -> Self {
        Self(seconds * Self::PER_SECOND)
    }

    pub const fn from_millis(millis: i64) -> Self {
        Self(millis * (Self::PER_SECOND / 1000))
    }

    pub fn as_millis_f64(self) -> f64 {
        self.0 as f64 / (Self::PER_SECOND / 1000) as f64
    }
}

impl Add for Ticks {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self(self.0 + other.0)
    }
}

impl Sub for Ticks {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self(self.0 - other.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_seconds_and_millis_to_the_same_unit() {
        assert_eq!(Ticks::from_seconds(2), Ticks::from_millis(2000));
        assert_eq!(Ticks(166_667).as_millis_f64(), 16.6667);
    }

    #[test]
    fn difference_can_be_negative() {
        assert_eq!(Ticks(5) - Ticks(8), Ticks(-3));
    }
}
