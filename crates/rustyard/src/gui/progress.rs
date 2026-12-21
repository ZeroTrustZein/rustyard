//! The window that shows installs while they run, and how they ended.

use super::*;
use iced::widget::{column, progress_bar};
use rustyard_core::install::Progress;
use std::time::Instant;

/// Where one app of a run stands.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Step {
    Waiting,
    /// The share downloaded, when the size is known.
    Download(Option<f32>),
    Verify,
    Install,
    /// A package manager or installer does the work.
    Run,
    /// The app takes over old names.
    Rename,
    /// Installed; what to know about it, if anything.
    Done(Option<String>),
    Failed(String),
}

impl Step {
    /// What the install pipeline reports, as a step. `None` when it is not
    /// worth a redraw (the download moved less than a percent).
    pub(super) fn from_progress(p: Progress, last: &mut Option<u32>) -> Option<Step> {
        Some(match p {
            Progress::Download { done, total } => {
                let pct = (total > 0).then(|| (done.saturating_mul(100) / total) as u32);
                if pct.is_some() && *last == pct {
                    return None;
                }
                if pct.is_none() && last.is_some_and(|l| l == u32::MAX) {
                    return None;
                }
                *last = Some(pct.unwrap_or(u32::MAX));
                Step::Download((total > 0).then(|| done as f32 / total as f32))
            }
            Progress::Verify => Step::Verify,
            Progress::Extract | Progress::Install => Step::Install,
            Progress::Run(_) => Step::Run,
            Progress::Failed(why) => Step::Failed(why),
            // What a package manager prints does not change the step.
            Progress::Output(_) => return None,
        })
    }

    fn over(&self) -> bool {
        matches!(self, Step::Done(_) | Step::Failed(_))
    }

    /// No share to show, only that something is happening.
    fn unknown(&self) -> bool {
        matches!(
            self,
            Step::Download(None) | Step::Verify | Step::Install | Step::Run | Step::Rename
        )
    }

    fn words(&self) -> String {
        match self {
            Step::Waiting => "Waiting".into(),
            Step::Download(Some(f)) if *f >= 1.0 => "Downloaded".into(),
            Step::Download(Some(f)) => format!("Downloading {:.0}%", f * 100.0),
            Step::Download(None) => "Downloading…".into(),
            Step::Verify => "Verifying…".into(),
            Step::Install => "Installing…".into(),
            Step::Run => "Running…".into(),
            Step::Rename => "Taking over names…".into(),
            Step::Done(_) => "Done ✓".into(),
            Step::Failed(_) => "Failed".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct RunRow {
    pub id: String,
    pub name: String,
    pub step: Step,
}

/// Installs the user started and is watching.
#[derive(Debug, Clone)]
pub(super) struct Run {
    pub id: u64,
    pub update: bool,
    /// Some app takes over an old name.
    pub replacing: bool,
    pub rows: Vec<RunRow>,
    /// The user closed the window while the work goes on.
    pub hidden: bool,
    pub started: Instant,
    /// Once everything has finished: what to do now, and things that went
    /// wrong besides an install (the PATH, old names).
    pub summary: Option<(String, Vec<String>)>,
}

impl Run {
    pub(super) fn new(id: u64, update: bool, replacing: bool, apps: &[(String, String)]) -> Run {
        Run {
            id,
            update,
            replacing,
            rows: apps
                .iter()
                .map(|(id, name)| RunRow {
                    id: id.clone(),
                    name: name.clone(),
                    step: Step::Waiting,
                })
                .collect(),
            hidden: false,
            started: Instant::now(),
            summary: None,
        }
    }

    /// A bar is moving that needs frames to move.
    pub(super) fn moving(&self) -> bool {
        self.summary.is_none() && self.rows.iter().any(|r| r.step.unknown())
    }

    fn over(&self) -> usize {
        self.rows.iter().filter(|r| r.step.over()).count()
    }

    /// How much of the whole run is done, for the overall bar.
    fn share(&self) -> f32 {
        let part: f32 = self
            .rows
            .iter()
            .map(|r| match r.step {
                Step::Done(_) | Step::Failed(_) => 1.0,
                Step::Download(Some(f)) => 0.8 * f,
                Step::Verify | Step::Install => 0.85,
                Step::Rename => 0.95,
                _ => 0.0,
            })
            .sum();
        part / self.rows.len().max(1) as f32
    }

    fn title(&self) -> String {
        let n = self.rows.len();
        let one = (n == 1).then(|| self.rows[0].name.as_str());
        let failed = self.rows.iter().filter(|r| matches!(r.step, Step::Failed(_))).count();
        if self.summary.is_some() {
            let done = if self.update { "updated" } else { "installed" };
            return match (one, failed) {
                (Some(name), 0) => format!("{name} is {done}"),
                (Some(name), _) => format!("{name} was not {done}"),
                (None, 0) => format!("{n} apps {done}"),
                (None, f) => format!("{} of {n} {done}", n - f),
            };
        }
        let verb = if self.update {
            "Updating"
        } else if self.replacing {
            "Replacing"
        } else {
            "Installing"
        };
        match (one, self.replacing) {
            (Some(name), _) => format!("{verb} {name}"),
            (None, true) => format!("{verb} {n} tools"),
            (None, false) => format!("{verb} {n} apps"),
        }
    }
}

/// A bar that sweeps across its track: something is happening, nobody
/// knows how much is left.
pub(super) fn sweep<'a, M: 'a>(phase: f32) -> Element<'a, M> {
    // A third of the track slides in from the left and out at the right.
    let start = phase * 130.0 - 30.0;
    let (left, right) = (start.max(0.0), (start + 30.0).min(100.0));
    let mut bar = row![];
    let portion = |p: f32| p.round() as u16;
    if portion(left) > 0 {
        bar = bar.push(Space::new().width(Length::FillPortion(portion(left))).height(4));
    }
    if portion(right - left) > 0 {
        bar = bar.push(
            container(Space::new())
                .width(Length::FillPortion(portion(right - left)))
                .height(4)
                .style(style::meter),
        );
    }
    if portion(100.0 - right) > 0 {
        bar = bar.push(
            Space::new()
                .width(Length::FillPortion(portion(100.0 - right)))
                .height(4),
        );
    }
    container(bar).width(FILL).height(4).style(style::track).into()
}

fn bar<'a>(share: f32, girth: f32) -> Element<'a, Message> {
    progress_bar(0.0..=1.0, share).girth(girth).style(style::gauge).into()
}

impl Rustyard {
    pub(super) fn run_view<'a>(&'a self, run: &'a Run) -> Element<'a, Message> {
        let phase = (self.now.saturating_duration_since(run.started).as_secs_f32() / 1.4).fract();
        let n = run.rows.len();
        let over = run.over();
        let finished = run.summary.is_some();
        let mut head = column![text(run.title()).size(20).font(style::SEMIBOLD)].spacing(12);
        if !finished {
            head = head.push(
                row![
                    container(bar(run.share(), 6.0)).width(FILL),
                    muted(format!("{} of {n}", (over + 1).min(n))).size(12),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            );
        }
        let mut list = column![].spacing(4);
        for r in &run.rows {
            let tone = match &r.step {
                Step::Done(_) => Some(Tone::Patina),
                Step::Failed(_) => Some(Tone::Danger),
                _ => None,
            };
            let words = text(r.step.words()).size(12).style(move |t: &Theme| text::Style {
                color: Some(match tone {
                    Some(tone) => style::tone(t, tone),
                    None if r.step == Step::Waiting => style::pending(t),
                    None => style::muted(t),
                }),
            });
            let mut info = column![
                row![
                    text(r.name.clone()).size(14).font(style::SEMIBOLD).width(FILL),
                    words.font(if tone.is_some() { style::SEMIBOLD } else { style::UI })
                ]
                .spacing(12)
                .align_y(Alignment::Center)
            ]
            .spacing(6)
            .width(FILL);
            match &r.step {
                Step::Download(Some(f)) => info = info.push(bar(*f, 4.0)),
                s if s.unknown() => info = info.push(sweep(phase)),
                Step::Done(Some(why)) => info = info.push(muted(why.clone()).size(12)),
                Step::Failed(why) => info = info.push(muted(why.clone()).size(12)),
                _ => {}
            }
            list = list.push(
                container(
                    row![self.tile(&r.id, &r.name, 32.0), info]
                        .spacing(12)
                        .align_y(Alignment::Center),
                )
                .padding([8, 0]),
            );
        }
        let list: Element<'_, Message> = if n > 5 {
            container(scrolled(list).spacing(style::SCROLLBAR_GAP).width(FILL))
                .max_height(340)
                .into()
        } else {
            list.into()
        };
        let mut col = column![head, list].spacing(14);
        if let Some((hint, notes)) = &run.summary {
            if !hint.is_empty() {
                col = col.push(muted(hint.trim().to_string()).size(13));
            }
            for note in notes {
                col = col.push(text(note.clone()).size(12).style(|t: &Theme| text::Style {
                    color: Some(t.palette().warning),
                }));
            }
        }
        let action = if finished {
            button(text("Done").size(13))
                .padding([6, 18])
                .style(style::primary)
                .on_press(Message::CloseRun)
        } else {
            button(text("Hide").size(13))
                .padding([6, 14])
                .style(style::secondary)
                .on_press(Message::HideRun)
        };
        col.push(row![Space::new().width(FILL), action]).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_reports_each_percent_once() {
        let mut last = None;
        let mut steps = Vec::new();
        for done in [0, 5, 10, 15, 20, 1000] {
            steps.extend(Step::from_progress(Progress::Download { done, total: 1000 }, &mut last));
        }
        assert_eq!(steps.len(), 4, "0.5% is still 0%: {steps:?}");
        // Without a size there is nothing to count: once is enough.
        let mut last = None;
        let n = (0..5)
            .filter_map(|d| Step::from_progress(Progress::Download { done: d, total: 0 }, &mut last))
            .count();
        assert_eq!(n, 1);
    }

    #[test]
    fn several_rows_download_at_once() {
        let apps = ["eza", "bat", "fd", "rg"].map(|a| (a.to_string(), a.to_string()));
        let mut r = Run::new(1, true, false, &apps);
        r.rows[0].step = Step::Download(Some(0.25));
        r.rows[1].step = Step::Download(Some(0.5));
        r.rows[2].step = Step::Download(Some(1.0));
        assert!((r.share() - 0.35).abs() < 0.001, "{}", r.share());
        let words: Vec<String> = r.rows.iter().map(|r| r.step.words()).collect();
        assert_eq!(words, ["Downloading 25%", "Downloading 50%", "Downloaded", "Waiting"]);
        assert!(
            !r.moving(),
            "a download that waits for its turn does not redraw the window"
        );
        r.rows[1].step = Step::Failed("no".into());
        r.rows[2].step = Step::Verify;
        assert_eq!(r.over(), 1);
        assert_eq!(r.title(), "Updating 4 apps");
    }

    #[test]
    fn a_download_says_at_once_when_it_is_done_or_failed() {
        let mut last = None;
        let mut step = |done, total| Step::from_progress(Progress::Download { done, total }, &mut last);
        assert_eq!(step(10, 0), Some(Step::Download(None)));
        assert_eq!(step(20, 0), None);
        assert_eq!(step(20, 20), Some(Step::Download(Some(1.0))));
        assert_eq!(step(20, 20), None);
        let failed = Step::from_progress(Progress::Failed("no".into()), &mut last);
        assert_eq!(failed, Some(Step::Failed("no".into())));
    }

    #[test]
    fn the_title_says_how_it_went() {
        let apps = [("eza".to_string(), "eza".to_string()), ("bat".into(), "bat".into())];
        let mut r = Run::new(1, false, true, &apps);
        assert_eq!(r.title(), "Replacing 2 tools");
        r.rows[0].step = Step::Done(None);
        r.rows[1].step = Step::Failed("no".into());
        r.summary = Some((String::new(), Vec::new()));
        assert_eq!(r.title(), "1 of 2 installed");
        assert!(!r.moving());
    }
}
