//! When the recordings in the buffer were started. The timeline leaves out how long it
//! was between two of them.

use rewind_core::ring::{Segment, SegmentId};
use windows::Globalization::Calendar;
use windows::core::h;

/// The local date and time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalTime {
    /// Like `2026-01-31`.
    pub date: String,
    /// Like `18:05:09`.
    pub time: String,
}

impl LocalTime {
    pub fn now() -> Result<Self, windows::core::Error> {
        let now = Calendar::new()?;
        now.ChangeCalendarSystem(h!("GregorianCalendar"))?;
        now.ChangeClock(h!("24HourClock"))?;
        now.SetToNow()?;
        let date = format!("{:04}-{:02}-{:02}", now.Year()?, now.Month()?, now.Day()?);
        let time = format!("{:02}:{:02}:{:02}", now.Hour()?, now.Minute()?, now.Second()?);
        Ok(Self { date, time })
    }
}

/// One recording, from when rewind started it until it ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub first: SegmentId,
    pub started: LocalTime,
}

/// The runs whose first segment is still in the buffer. A run that ended before its
/// first segment was complete left an entry too, and the next run used its number again.
pub fn still_there(runs: Vec<Run>, segments: &[Segment]) -> Vec<Run> {
    let is_there = |run: &Run| segments.binary_search_by_key(&run.first, |s| s.id).is_ok();
    runs.into_iter().filter(is_there).collect()
}

pub fn to_text(runs: &[Run]) -> String {
    let line = |run: &Run| format!("{} {} {}\n", run.first, run.started.date, run.started.time);
    runs.iter().map(line).collect()
}

/// Leaves out lines that can't be read. Only their labels are missing then.
pub fn from_text(text: &str) -> Vec<Run> {
    text.lines().filter_map(read_line).collect()
}

fn read_line(line: &str) -> Option<Run> {
    let mut parts = line.split(' ');
    let first = parts.next()?.parse().ok()?;
    let (date, time) = (parts.next()?.to_owned(), parts.next()?.to_owned());
    let is_whole = date.len() == "2026-01-31".len() && time.len() == "18:05:09".len();
    (is_whole && parts.next().is_none()).then_some(Run { first, started: LocalTime { date, time } })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(first: SegmentId, time: &str) -> Run {
        let started = LocalTime { date: "2026-01-31".to_owned(), time: time.to_owned() };
        Run { first, started }
    }

    #[test]
    fn reads_back_what_it_wrote() {
        let runs = [run(0, "18:05:09"), run(123, "23:59:59")];
        assert_eq!(from_text(&to_text(&runs)), runs);
        assert_eq!(from_text("0 2026-01-31 18:05:09\n123 2026-01-3"), runs[..1]);
    }

    #[test]
    fn the_time_sorts_as_text() {
        let now = LocalTime::now().unwrap();
        assert_eq!(now.date.len(), "2026-01-31".len(), "{now:?}");
        assert_eq!(now.time.len(), "18:05:09".len(), "{now:?}");
        assert!(now.date.starts_with("20"), "{now:?}");
    }
}
