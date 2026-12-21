//! Rustyard updating itself: what the update is doing while it runs, and
//! how it ended.

use super::*;
use iced::widget::Row;
use rustyard_core::console::{Need, Output};
use rustyard_core::install::Progress;
use std::time::{Duration, Instant};

/// How often the window redraws a running update when nothing else changes,
/// so the activity bar moves and the clock counts.
pub(super) const TICK: Duration = Duration::from_millis(80);
/// Output lines shown without opening the whole log.
const TAIL: usize = 6;
/// The tallest the whole log gets before it scrolls.
const LOG_HEIGHT: f32 = 260.0;
/// How long the activity bar takes to cross the track.
const SWEEP: f32 = 1.6;

#[derive(Debug, Clone)]
pub(super) struct OwnRun {
    started: Instant,
    now: Instant,
    /// The package manager's command, as the user would type it.
    command: Option<String>,
    output: Output,
    /// `None` while it runs.
    ended: Option<Result<(), String>>,
    /// The whole log is open.
    pub(super) open: bool,
}

impl OwnRun {
    pub(super) fn new() -> Self {
        let now = Instant::now();
        OwnRun {
            started: now,
            now,
            command: None,
            output: Output {
                step: "Starting".into(),
                ..Output::default()
            },
            ended: None,
            open: false,
        }
    }

    /// A report from the update, or `None` for time passing.
    pub(super) fn take(&mut self, p: Option<Progress>) {
        if self.ended.is_some() {
            return;
        }
        self.now = Instant::now();
        let step = |o: &mut Output, s: String| {
            o.lines.push(s.clone());
            o.step = s;
            o.fraction = None;
        };
        match p {
            None | Some(Progress::Failed(_)) => {}
            Some(Progress::Run(cmd)) => self.command = Some(cmd),
            Some(Progress::Output(out)) => self.output = out,
            Some(Progress::Download { done, total }) => {
                self.output.fraction = (total > 0).then(|| (done as f64 / total as f64) as f32);
                self.output.step = if total > 0 {
                    format!("Downloading {} of {}", mb(done), mb(total))
                } else {
                    format!("Downloading {}", mb(done))
                };
            }
            Some(Progress::Verify) => step(&mut self.output, "Checking the download against its checksum".into()),
            Some(Progress::Extract) => step(&mut self.output, "Unpacking".into()),
            Some(Progress::Install) => step(&mut self.output, "Putting the new version in place".into()),
        }
    }

    pub(super) fn end(&mut self, r: Result<(), String>) {
        self.now = Instant::now();
        self.ended = Some(r);
    }

    fn log(&self) -> String {
        let mut all = Vec::new();
        if let Some(cmd) = &self.command {
            all.push(format!("$ {cmd}"));
        }
        all.extend(self.output.lines.iter().cloned());
        all.join("\n")
    }

    /// The live status under the banner's sentence.
    pub(super) fn view(&self) -> Element<'_, Message> {
        let elapsed = clock(self.now.duration_since(self.started));
        let mut col = Column::new().spacing(10);
        match &self.ended {
            None => {
                let what = match self.output.fraction {
                    Some(f) => format!("{:.0}%", f * 100.0),
                    None => elapsed.clone(),
                };
                col = col
                    .push(
                        row![
                            text(self.output.step.clone())
                                .size(13)
                                .width(FILL)
                                .wrapping(text::Wrapping::None),
                            faint(what).size(12).font(style::MONO),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .push(meter(self.output.fraction, self.now.duration_since(self.started)));
            }
            Some(Ok(())) => {}
            Some(Err(e)) => {
                let mut line = row![
                    text(format!("The update failed after {elapsed}. {e}"))
                        .size(13)
                        .width(FILL)
                ]
                .spacing(8)
                .align_y(Alignment::Center);
                if self.output.needs.is_some() {
                    line = line.push(self.copy_command());
                }
                col = col.push(
                    container(line)
                        .padding([10, 14])
                        .width(FILL)
                        .style(style::tint(Tone::Danger)),
                );
            }
        }
        // Only while it runs: a failed update says the same in its error.
        if let (None, Some(need)) = (&self.ended, self.output.needs) {
            col = col.push(self.needs(need));
        }
        let lines = &self.output.lines;
        if lines.is_empty() {
            return col.into();
        }
        // Once it worked, the log is there for whoever wants it.
        let tail = if matches!(self.ended, Some(Ok(()))) { 0 } else { TAIL };
        let shown: Vec<&String> = if self.open {
            lines.iter().collect()
        } else {
            lines.iter().skip(lines.len().saturating_sub(tail)).collect()
        };
        let body = Column::with_children(shown.into_iter().map(|l| {
            text(l.as_str())
                .size(11)
                .font(style::MONO)
                .wrapping(text::Wrapping::None)
                .into()
        }))
        .spacing(2);
        let log = if self.open {
            container(
                scrolled(container(body).padding([8, 12]).width(FILL))
                    .anchor_bottom()
                    .height(Length::Shrink),
            )
            .max_height(LOG_HEIGHT)
        } else {
            container(body).padding([8, 12])
        };
        let count = match lines.len() {
            1 => "1 line".to_string(),
            n => format!("{n} lines"),
        };
        let toggle = match (self.open, tail) {
            (true, _) => "Show less".to_string(),
            (false, 0) => format!("Show log ({count})"),
            (false, _) => format!("Show full log ({count})"),
        };
        if self.open || tail > 0 {
            col = col.push(container(log).width(FILL).clip(true).style(style::code));
        }
        col.push(
            row![
                button(text(toggle).size(12))
                    .style(style::link)
                    .on_press(Message::ToggleOwnLog),
                button(text("Copy log").size(12))
                    .style(style::link)
                    .on_press(Message::Copy(self.log())),
            ]
            .spacing(4),
        )
        .into()
    }

    /// The command waits for something only the user can give.
    fn needs(&self, need: Need) -> Element<'_, Message> {
        // On macOS the password is asked for in a dialog, so seeing `sudo`
        // complain means it was cancelled or wrong.
        let mut line = row![text(need.sentence(cfg!(target_os = "macos"))).size(13).width(FILL)]
            .spacing(8)
            .align_y(Alignment::Center);
        line = line.push(self.copy_command());
        container(line)
            .padding([10, 14])
            .width(FILL)
            .style(style::tint(Tone::Warn))
            .into()
    }
}

impl OwnRun {
    fn copy_command(&self) -> Option<Element<'_, Message>> {
        let cmd = self.command.as_ref()?;
        Some(
            button(text("Copy command").size(12))
                .padding([4, 10])
                .style(style::secondary)
                .on_press(Message::Copy(cmd.clone()))
                .into(),
        )
    }
}

fn clock(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// A bar that fills to `fraction`, or, when nothing says how far along it
/// is, a short piece that sweeps across to show it is working.
fn meter<'a>(fraction: Option<f32>, elapsed: Duration) -> Element<'a, Message> {
    const PARTS: f32 = 1000.0;
    let fill = |w: u16| {
        container(Space::new())
            .width(Length::FillPortion(w))
            .height(FILL)
            .style(style::meter)
    };
    let gap = |w: u16| Space::new().width(Length::FillPortion(w));
    let (before, piece, after) = match fraction {
        Some(f) => {
            let done = (f.clamp(0.0, 1.0) * PARTS).round();
            (0.0, done, PARTS - done)
        }
        None => {
            let piece = PARTS / 4.0;
            // Across and back.
            let t = (elapsed.as_secs_f32() / SWEEP).fract();
            let x = if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 };
            let before = (x * (PARTS - piece)).round();
            (before, piece, PARTS - piece - before)
        }
    };
    let mut bar = Row::new().height(FILL);
    if before >= 1.0 {
        bar = bar.push(gap(before as u16));
    }
    if piece >= 1.0 {
        bar = bar.push(fill(piece as u16));
    }
    if after >= 1.0 {
        bar = bar.push(gap(after as u16));
    }
    container(bar)
        .width(FILL)
        .height(6)
        .clip(true)
        .style(style::track)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_the_package_manager_said() {
        let mut run = OwnRun::new();
        run.take(Some(Progress::Run(
            "brew upgrade --cask rustyardorg/tap/rustyard".into(),
        )));
        run.take(Some(Progress::Output(Output {
            lines: vec!["==> Upgrading rustyard".into()],
            fraction: Some(0.5),
            step: "Upgrading rustyard".into(),
            needs: None,
        })));
        assert_eq!(run.output.fraction, Some(0.5));
        assert_eq!(
            run.log(),
            "$ brew upgrade --cask rustyardorg/tap/rustyard\n==> Upgrading rustyard"
        );
        run.end(Err("`brew upgrade` failed with exit code 1.".into()));
        let now = run.now;
        run.take(None);
        assert_eq!(run.now, now);
    }

    #[test]
    fn a_direct_download_reports_too() {
        let mut run = OwnRun::new();
        run.take(Some(Progress::Download {
            done: 5_000_000,
            total: 20_000_000,
        }));
        assert_eq!(run.output.fraction, Some(0.25));
        assert_eq!(run.output.step, "Downloading 5.0 MB of 20.0 MB");
        run.take(Some(Progress::Verify));
        assert_eq!(run.output.fraction, None);
        assert_eq!(run.output.lines, ["Checking the download against its checksum"]);
    }

    #[test]
    fn clocks_read_as_minutes() {
        assert_eq!(clock(Duration::from_secs(65)), "1:05");
    }
}
