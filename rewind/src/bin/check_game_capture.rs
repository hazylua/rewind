use anyhow::{bail, ensure};
use rewind::game_check::{Outcome, fill_buffer, record, record_often, record_twice, refusal};
use rewind_core::frame_sequence::faults;

const WARP: &str = "Basic Render";

const EVERY_FRAME: [&str; 13] = [
    "--api 11 --fps 60",
    "--api 12 --fps 60",
    "--api 11 --fps 144",
    "--api 12 --fps 144",
    "--api 11 --fps 300 --width 400 --height 240",
    "--api 12 --fps 300 --width 400 --height 240",
    "--api 11 --fps 60 --format rgba",
    "--api 12 --fps 60 --format rgb10",
    "--api 11 --fps 60 --format bgra-srgb --blit --samples 4",
    "--api 11 --fps 144 --resize",
    "--api 12 --fps 144 --resize",
    "--api 12 --fps 144 --second-queue",
    "--api 12 --fps 144 --second-queue --resize",
];

const ACCOUNTED_FOR: [&str; 6] = [
    "--api 11 --fps 0",
    "--api 12 --fps 0",
    "--api 11 --fps 0 --vsync --retry",
    "--api 12 --fps 0 --vsync --retry",
    "--api 11 --fps 60 --renew",
    "--api 12 --fps 60 --renew",
];

fn main() -> anyhow::Result<()> {
    let mut extra = String::new();
    let mut only = None;
    let mut encode = false;
    let mut adapter = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--only" {
            only = arguments.next();
            continue;
        }
        if argument == "--encode" {
            encode = true;
            continue;
        }
        if argument == "--warp" {
            adapter = Some(WARP);
        }
        extra = format!("{extra} {argument}");
    }
    let mut failures = 0;
    let mut check = |name: &str, result: anyhow::Result<String>| match result {
        Ok(text) => println!("ok      {name}: {text}"),
        Err(error) => {
            failures += 1;
            println!("FAILED  {name}: {error:#}");
        }
    };
    if let Some(only) = only {
        check(
            &only,
            record(&format!("{only}{extra}"), adapter).and_then(|o| all_accounted_for(&o)),
        );
        return if failures == 0 { Ok(()) } else { bail!("failed") };
    }
    if encode {
        ffmpeg_next::init()?;
        for case in ["--api 11 --fps 60", "--api 12 --fps 60"] {
            let result = fill_buffer(&format!("{case} --seconds 12{extra}"), adapter);
            check(&format!("{case} encoded"), result.map(|report| format!("{report:?}")));
        }
        ensure!(failures == 0, "{failures} checks failed");
        return Ok(());
    }
    for case in EVERY_FRAME {
        let options = format!("{case} --seconds 4{extra}");
        check(case, record(&options, adapter).and_then(|outcome| every_frame(&outcome)));
    }
    for case in ["--api 11 --fps 60", "--api 12 --fps 60"] {
        let options = format!("{case} --seconds 6{extra}");
        let result = record_twice(&options, adapter).and_then(|outcome| every_frame(&outcome));
        check(&format!("{case} twice"), result);
    }
    for case in ["--api 11 --fps 0", "--api 12 --fps 0"] {
        let options = format!("{case} --seconds 8{extra}");
        let result =
            record_often(&options, adapter).and_then(|outcome| all_accounted_for(&outcome));
        check(&format!("{case} stopped often"), result);
    }
    for case in ACCOUNTED_FOR {
        let options = format!("{case} --seconds 4{extra}");
        check(case, record(&options, adapter).and_then(|outcome| all_accounted_for(&outcome)));
    }
    for case in ["--api 11 --format float", "--api 12 --format float"] {
        check(case, refusal(&format!("{case} --seconds 3{extra}"), adapter));
    }
    ensure!(failures == 0, "{failures} checks failed");
    Ok(())
}

fn every_frame(outcome: &Outcome) -> anyhow::Result<String> {
    let numbers: Vec<_> = outcome.seen.iter().map(|frame| frame.number).collect();
    let faults = faults(&numbers);
    let some = &faults[..faults.len().min(4)];
    ensure!(some.is_empty(), "{} lost, {} faults: {some:?}", outcome.lost, faults.len());
    let last = numbers.last().copied().flatten();
    ensure!(
        last == outcome.presented.checked_sub(1),
        "ends at {last:?}, not {}",
        outcome.presented
    );
    describe(outcome)
}

fn all_accounted_for(outcome: &Outcome) -> anyhow::Result<String> {
    let mut numbers: Vec<u32> = Vec::new();
    for (index, frame) in outcome.seen.iter().enumerate() {
        let (number, before) = (frame.number, numbers.last().copied());
        let place = format!("frame {} of {}", index + 1, outcome.seen.len());
        ensure!(number > before, "{place} has number {number:?} after {before:?}");
        numbers.extend(number);
    }
    let first = numbers.first().copied().unwrap_or_default();
    let presented = u64::from(outcome.presented - first);
    let found = numbers.len() as u64 + outcome.lost;
    ensure!(found == presented, "{presented} presented, {found} recorded or counted as lost");
    describe(outcome)
}

fn describe(outcome: &Outcome) -> anyhow::Result<String> {
    let seen = &outcome.seen;
    let wrong = seen.iter().filter(|frame| !frame.is_blue).count();
    ensure!(wrong == 0, "{wrong} frames have a wrong colour");
    ensure!(seen.is_sorted_by(|a, b| a.at < b.at), "the times don't increase");
    let first = seen.first().and_then(|frame| frame.number);
    let sizes = seen.windows(2).filter(|pair| pair[0].size != pair[1].size).count();
    let gaps = seen.windows(2).map(|pair| (pair[1].at - pair[0].at).as_millis_f64());
    let longest = gaps.fold(0.0, f64::max);
    let frames = seen.len();
    let Outcome { lost, printed, .. } = outcome;
    let printed = printed.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok(format!(
        "frames={frames} first={first:?} lost={lost} resized={sizes} gap_ms={longest:.1} {printed}"
    ))
}
