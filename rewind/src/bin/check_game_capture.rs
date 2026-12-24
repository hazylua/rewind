use anyhow::{Context, bail, ensure};
use rewind::game_check::{
    Outcome, cut_off, fill_buffer, record, record_often, record_twice, refusal,
};
use rewind::logging;
use rewind_core::frame_sequence::faults;

const WARP: &str = "basic render";

const EVERY_FRAME: [&str; 16] = [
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
    "--api 11 --fps 144 --composition",
    "--api 12 --fps 144 --composition --border 2",
    "--api 12 --fps 144 --composition --resize",
];

const ACCOUNTED_FOR: [&str; 9] = [
    "--api 11 --fps 0",
    "--api 12 --fps 0",
    "--api 11 --fps 0 --vsync --retry",
    "--api 12 --fps 0 --vsync --retry",
    "--api 11 --fps 60 --renew",
    "--api 12 --fps 60 --renew",
    "--api 11 --fps 144 --composition --resize",
    "--api 11 --fps 60 --composition --renew",
    "--api 12 --fps 60 --composition --renew",
];

const OVERLAYS: [&str; 7] =
    ["jump", "long-jump", "table", "follow", "jump-again", "table-again", "overwrite"];

const BESIDE_OVERLAYS: [&str; 12] = [
    "--fps 144 --overlay jump --overlay-until 2",
    "--fps 144 --overlay table --overlay-until 2",
    "--fps 144 --overlay follow --overlay-until 2 --resize",
    "--fps 144 --overlay jump-again --overlay-until 2",
    "--fps 144 --overlay follow --renew",
    "--fps 144 --overlay table --resize",
    "--fps 144 --overlay follow --second-window",
    "--fps 0 --overlay follow",
    "--fps 144 --deep",
    "--fps 144 --composition --overlay follow",
    "--fps 144 --composition --second-window",
    "--fps 144 --decoy",
];

const WITH_OWN_DIRECT3D12: [&str; 4] = [
    "--api 12 --fps 60",
    "--api 12 --fps 144 --second-queue",
    "--api 12 --fps 144 --resize",
    "--api 12 --fps 144 --composition --border 2",
];

fn main() -> anyhow::Result<()> {
    let _log_guard = logging::start()?;
    let mut own_direct3d12 = None;
    let mut extra = String::new();
    let mut only = None;
    let mut encode = false;
    let mut overlays = false;
    let mut adapter = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--only" {
            only = arguments.next();
            continue;
        }
        if argument == "--own-d3d12" {
            own_direct3d12 = arguments.next();
            continue;
        }
        if argument == "--encode" {
            encode = true;
            continue;
        }
        if argument == "--overlays" {
            overlays = true;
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
    if let Some(folder) = own_direct3d12 {
        for case in WITH_OWN_DIRECT3D12 {
            let options = format!("{case} --own-d3d12 {folder} --seconds 4{extra}");
            let result = record(&options, adapter).and_then(|outcome| every_frame(&outcome));
            check(&format!("own Direct3D 12: {case}"), result);
        }
        ensure!(failures == 0, "{failures} checks failed");
        return Ok(());
    }
    if encode {
        for case in ["--api 11 --fps 60", "--api 12 --fps 60"] {
            let result = fill_buffer(&format!("{case} --seconds 12{extra}"), adapter);
            check(&format!("encoded: {case}"), result.map(|report| format!("{report:?}")));
        }
        ensure!(failures == 0, "{failures} checks failed");
        return Ok(());
    }
    if overlays {
        for api in ["--api 11", "--api 12"] {
            for overlay in OVERLAYS {
                for after in [0, 1] {
                    let case =
                        format!("{api} --fps 144 --overlay {overlay} --overlay-after {after}");
                    let result = if (overlay, after) == ("overwrite", 0) {
                        cut_off(&format!("{case} --seconds 8{extra}"), adapter)
                    } else {
                        record(&format!("{case} --seconds 3{extra}"), adapter)
                            .and_then(|outcome| all_accounted_for(&outcome))
                    };
                    check(&case, result);
                }
            }
            for case in BESIDE_OVERLAYS {
                let case = format!("{api} {case}");
                let result = record(&format!("{case} --seconds 4{extra}"), adapter);
                check(&case, result.and_then(|outcome| all_accounted_for(&outcome)));
            }
            let case = [api, "--fps 144 --overlay follow"].join(" ");
            let result = record_often(&format!("{case} --seconds 8{extra}"), adapter);
            let result = result.and_then(|outcome| all_accounted_for(&outcome));
            check(&format!("stopped often: {case}"), result);
        }
        for case in
            ["--lose-device", "--lose-device --overlay follow", "--overlay table --second-queue"]
        {
            let case = format!("--api 12 --fps 144 {case}");
            let result = record(&format!("{case} --seconds 4{extra}"), adapter);
            check(&case, result.and_then(|outcome| all_accounted_for(&outcome)));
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
        check(&format!("recorded twice: {case}"), result);
    }
    for case in ["--api 11 --fps 0", "--api 12 --fps 0"] {
        let options = format!("{case} --seconds 8{extra}");
        let result =
            record_often(&options, adapter).and_then(|outcome| all_accounted_for(&outcome));
        check(&format!("stopped often: {case}"), result);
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
    let first = numbers.first().copied().flatten();
    ensure!(
        some.is_empty(),
        "{} lost, {} faults: {some:?}, first={first:?}",
        outcome.lost,
        faults.len()
    );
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
    let may_lose_one_before = u64::from(outcome.printed.contains("deep=true"));
    ensure!(
        (presented..=presented + may_lose_one_before).contains(&found),
        "{presented} presented, {found} recorded or counted as lost"
    );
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
    overlay_drew_once(printed)?;
    let printed = printed.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok(format!(
        "frames={frames} first={first:?} lost={lost} resized={sizes} gap_ms={longest:.1} {printed}"
    ))
}

fn overlay_drew_once(printed: &str) -> anyhow::Result<()> {
    let Some(line) = printed.lines().find_map(|line| line.strip_prefix("overlaid=")) else {
        return Ok(());
    };
    let (drawn, presented) = line.split_once('/').context("no number of overlaid frames")?;
    let (drawn, presented): (u64, u64) = (drawn.parse()?, presented.parse()?);
    let may_draw_more = [
        "overlay_draws_again=true",
        "overlay_closed=true",
        "lost_device=true",
        "second_window=true",
    ];
    ensure!(drawn >= presented, "the overlay drew on {drawn} of {presented} frames");
    ensure!(
        drawn == presented || may_draw_more.iter().any(|line| printed.contains(line)),
        "the overlay drew {drawn} times on {presented} frames"
    );
    Ok(())
}
