use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, io};

use super::chooser::{Settling, from_text, to_text};
use crate::capture::{self, OpenProgram, Target};

const SEARCH: Duration = Duration::from_secs(2);

pub struct AutoRecord {
    file: PathBuf,
    programs: Vec<Target>,
    watch: Watch,
    searched: Option<Instant>,
}

impl AutoRecord {
    pub fn open(folder: &Path, assumed: impl FnOnce() -> Option<Target>) -> Self {
        let file = folder.join("auto-record.txt");
        let saved = fs::read_to_string(&file);
        let is_new = saved.as_ref().is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        let programs = match saved {
            Ok(text) => list_from_text(&text),
            Err(_) if is_new => {
                assumed().filter(|target| target.program.is_some()).into_iter().collect()
            }
            Err(error) => {
                tracing::error!(%error, "can't read which programs to record automatically");
                Vec::new()
            }
        };
        if is_new && let Err(error) = write(&file, &programs) {
            tracing::warn!(%error, "can't save which programs to record automatically");
        }
        Self { file, programs, watch: Watch::default(), searched: None }
    }

    pub fn programs(&self) -> &[Target] {
        &self.programs
    }

    pub fn includes(&self, target: &Target) -> bool {
        self.programs.iter().any(|known| known.program == target.program)
    }

    pub fn set(&mut self, target: &Target, on: bool) -> io::Result<()> {
        let mut programs = self.programs.clone();
        programs.retain(|known| known.program != target.program);
        if on {
            programs.push(target.clone());
        }
        write(&self.file, &programs)?;
        self.programs = programs;
        if on && let Some(program) = &target.program {
            self.watch.ignore_until_reopened(program);
        }
        Ok(())
    }

    pub fn rest(&mut self) {
        self.watch.rest();
        self.searched = None;
    }

    pub fn look(&mut self, except: Option<&Target>) -> Option<Target> {
        if self.programs.is_empty()
            || self.searched.is_some_and(|searched| searched.elapsed() < SEARCH)
        {
            return None;
        }
        self.searched = Some(Instant::now());
        let open = capture::open_programs(&self.programs)
            .inspect_err(|error| tracing::warn!(%error, "can't look for programs to record"))
            .ok()?;
        self.watch.look(open, except, Instant::now())
    }
}

struct Watch {
    ignored: Option<Vec<String>>,
    settling: Settling<capture::Shown>,
}

impl Default for Watch {
    fn default() -> Self {
        Self { ignored: Some(Vec::new()), settling: Settling::new() }
    }
}

impl Watch {
    fn rest(&mut self) {
        *self = Self { ignored: None, settling: Settling::new() };
    }

    fn ignore_until_reopened(&mut self, program: &str) {
        if let Some(ignored) = &mut self.ignored {
            ignored.push(program.to_owned());
        }
    }

    fn look(
        &mut self,
        open: Vec<OpenProgram>,
        except: Option<&Target>,
        now: Instant,
    ) -> Option<Target> {
        let is_open = |program: &String| open.iter().any(|open| open.program == *program);
        match &mut self.ignored {
            Some(ignored) => ignored.retain(is_open),
            None => self.ignored = Some(open.iter().map(|open| open.program.clone()).collect()),
        }
        let ignored = self.ignored.as_deref().unwrap_or_default();
        let except = except.and_then(|except| except.program.as_ref());
        let found = open.into_iter().find(|open| {
            open.shown.is_some()
                && !ignored.contains(&open.program)
                && except != Some(&open.program)
        });
        let shown = found.as_ref().and_then(|found| found.shown);
        if !self.settling.has_settled(shown, now) {
            return None;
        }
        self.rest();
        found.map(|OpenProgram { program, title, .. }| Target { title, program: Some(program) })
    }
}

fn write(file: &Path, programs: &[Target]) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(file, programs.iter().map(to_text).collect::<String>())
}

fn list_from_text(text: &str) -> Vec<Target> {
    let lines: Vec<&str> = text.lines().collect();
    let targets = lines.chunks(2).filter_map(|lines| from_text(&lines.join("\n")));
    targets.filter(|target| target.program.is_some()).collect()
}

#[cfg(test)]
mod tests {
    use rewind_core::placement::Size;

    use super::*;

    const GAME: &str = "game.exe";
    const OTHER: &str = "other.exe";

    fn target(program: &str) -> Target {
        Target { title: format!("Window of {program}"), program: Some(program.to_owned()) }
    }

    fn open(program: &str) -> OpenProgram {
        let size = Size { width: 1920, height: 1080 };
        let Target { title, .. } = target(program);
        OpenProgram { program: program.to_owned(), title, shown: Some((1, size)) }
    }

    struct Clock(Instant);

    impl Clock {
        fn watch(&mut self, watch: &mut Watch, programs: &[&str]) -> Option<Target> {
            self.watch_except(watch, programs, None)
        }

        fn watch_except(
            &mut self,
            watch: &mut Watch,
            programs: &[&str],
            except: Option<&str>,
        ) -> Option<Target> {
            let except = except.map(target);
            (0..5).find_map(|_| {
                self.0 += SEARCH;
                let open = programs.iter().map(|program| open(program)).collect();
                watch.look(open, except.as_ref(), self.0)
            })
        }
    }

    #[test]
    fn a_program_that_is_open_at_the_start_is_recorded() {
        let mut clock = Clock(Instant::now());
        let mut watch = Watch::default();
        assert_eq!(clock.watch(&mut watch, &[]), None);
        assert_eq!(clock.watch(&mut watch, &[GAME]), Some(target(GAME)));
    }

    #[test]
    fn stopping_lasts_until_the_program_opens_again() {
        let mut clock = Clock(Instant::now());
        let mut watch = Watch::default();
        watch.rest();
        assert_eq!(clock.watch(&mut watch, &[GAME, OTHER]), None);
        assert_eq!(clock.watch(&mut watch, &[OTHER]), None);
        assert_eq!(clock.watch(&mut watch, &[GAME, OTHER]), Some(target(GAME)));
    }

    #[test]
    fn a_minimised_program_is_still_open_but_not_recorded() {
        let mut clock = Clock(Instant::now());
        let mut watch = Watch::default();
        watch.rest();
        assert_eq!(clock.watch(&mut watch, &[GAME]), None);
        let minimised = || vec![OpenProgram { shown: None, ..open(GAME) }];
        assert_eq!(watch.look(minimised(), None, clock.0), None);
        assert_eq!(clock.watch(&mut watch, &[GAME]), None);
        let mut fresh = Watch::default();
        assert_eq!(fresh.look(minimised(), None, clock.0), None);
        assert_eq!(fresh.look(minimised(), None, clock.0 + 5 * SEARCH), None);
    }

    #[test]
    fn choosing_an_open_program_waits_until_it_opens_again() {
        let mut clock = Clock(Instant::now());
        let mut watch = Watch::default();
        watch.ignore_until_reopened(GAME);
        assert_eq!(clock.watch(&mut watch, &[GAME]), None);
        assert_eq!(clock.watch(&mut watch, &[]), None);
        assert_eq!(clock.watch(&mut watch, &[GAME]), Some(target(GAME)));
    }

    #[test]
    fn the_program_the_recorder_waits_for_is_left_to_it() {
        let mut clock = Clock(Instant::now());
        let mut watch = Watch::default();
        watch.rest();
        assert_eq!(clock.watch(&mut watch, &[]), None);
        assert_eq!(clock.watch_except(&mut watch, &[GAME], Some(GAME)), None);
        let other = clock.watch_except(&mut watch, &[GAME, OTHER], Some(GAME));
        assert_eq!(other, Some(target(OTHER)));
    }

    #[test]
    fn remembers_the_programs() {
        let folder = std::env::temp_dir().join(format!("rewind-auto-{}", std::process::id()));
        let mut auto = AutoRecord::open(&folder, || Some(target(OTHER)));
        assert!(auto.includes(&target(OTHER)));
        auto.set(&target(GAME), true).unwrap();
        auto.set(&target(OTHER), false).unwrap();
        let again = AutoRecord::open(&folder, || panic!("the file is there"));
        assert_eq!(again.programs(), [target(GAME)]);
        auto.set(&target(GAME), false).unwrap();
        let again = AutoRecord::open(&folder, || panic!("the file is there"));
        assert!(again.programs().is_empty());
        fs::remove_dir_all(&folder).unwrap();
    }
}
