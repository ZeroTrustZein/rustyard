use super::*;
use iced::widget::{Row, column, responsive};
use pixels::Ink;
use rustyard_core::compat::Outcome;
use rustyard_core::features::{Claim, State};
use rustyard_core::manifest::Alternative;

/// A button of an app's page, as wide as its label.
fn wide<'a>(label: impl text::IntoFragment<'a>, style: ButtonStyle) -> iced::widget::Button<'a, Message> {
    button(
        text(label)
            .size(14.5)
            .font(style::SEMIBOLD)
            .height(FILL)
            .align_y(Alignment::Center),
    )
    .height(42)
    .padding([0, 20])
    .style(style)
}

/// A card of the catalog has room for two lines of description; the name,
/// what it replaces and how closely get a line each.
const CARD_HEIGHT: f32 = 302.0;
const CARD_MIN: f32 = 280.0;
const GAP: f32 = 18.0;
/// The size of the name on a card.
const HEADING_SIZE: f32 = 21.0;
/// The size of the "for X." line on every card: the largest that shows nearly
/// every program's name whole.
const FOR_SIZE: f32 = 17.0;
const HEADING_LINE: f32 = 1.2;
/// How much of its category's colour shows along the top of a card.
const CARD_ART: f32 = 0.46;

/// `s` cut to `n` characters, with an ellipsis where it was cut.
pub(super) fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    s.chars()
        .take(n.saturating_sub(1))
        .collect::<String>()
        .trim_end()
        .to_string()
        + "…"
}

/// How wide `s` is drawn as a heading of a card, on one line.
fn heading_width(s: &str) -> f32 {
    use iced::advanced::text::{Alignment, Paragraph, Renderer, Text};
    <iced::Renderer as Renderer>::Paragraph::with_text(Text {
        content: s,
        bounds: iced::Size::INFINITE,
        size: HEADING_SIZE.into(),
        line_height: HEADING_LINE.into(),
        font: style::SEMIBOLD,
        align_x: Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::default(),
        wrapping: text::Wrapping::None,
    })
    .min_width()
}

/// `s` as a heading of a card, cut with an ellipsis where it is wider than
/// `room`.
fn fit_line(s: &str, room: f32) -> String {
    let whole = heading_width(s);
    if whole <= room {
        return s.to_string();
    }
    let fits = |n: usize| heading_width(&clip(s, n)) <= room;
    let most = s.chars().count().saturating_sub(1);
    // Guess from the average letter, then step to the exact length.
    let mut n = ((most as f32 * room / whole) as usize).clamp(1, most.max(1));
    while n > 1 && !fits(n) {
        n -= 1;
    }
    while n < most && fits(n + 1) {
        n += 1;
    }
    clip(s, n)
}

/// `s` on as many whole lines as `room` holds, cut with an ellipsis where it
/// needs more. Line breaks in it count as spaces.
fn fit_lines(s: &str, size: f32, line_height: text::LineHeight, room: iced::Size) -> String {
    use iced::advanced::text::{Alignment, Paragraph, Renderer, Text};
    let shape = |s: &str| {
        <iced::Renderer as Renderer>::Paragraph::with_text(Text {
            content: s,
            bounds: iced::Size::new(room.width, f32::INFINITY),
            size: size.into(),
            line_height,
            font: style::UI,
            align_x: Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::default(),
            wrapping: text::Wrapping::WordOrGlyph,
        })
    };
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    // A line that only rounding makes higher than the room still fits.
    let most = (room.height / line_height.to_absolute(size.into()).0 + 0.01) as usize;
    let Some(last) = most.checked_sub(1) else {
        return String::new();
    };
    let whole = shape(&s);
    let mut lines = whole.buffer().layout_runs().skip(last);
    let (Some(line), Some(_)) = (lines.next(), lines.next()) else {
        return s;
    };
    // Where its letters end, from the last back: a letter made of
    // several characters is never split. A line read from the right has them
    // in the order they are drawn, so they are sorted.
    let mut ends: Vec<usize> = line.glyphs.iter().map(|g| g.end).collect();
    ends.sort_unstable_by(|a, b| b.cmp(a));
    ends.into_iter()
        .filter_map(|end| Some(format!("{}…", s.get(..end)?.trim_end())))
        .find(|cut| shape(cut).buffer().layout_runs().count() <= most)
        .unwrap_or_else(|| "…".to_string())
}

/// What an app is, on as many whole lines as there is room for.
pub(super) fn description<'a>(s: &'a str, size: f32, line_height: text::LineHeight) -> Element<'a, Message> {
    responsive(move |room| {
        muted(fit_lines(s, size, line_height, room))
            .size(size)
            .line_height(line_height)
            .wrapping(text::Wrapping::WordOrGlyph)
            .into()
    })
    .into()
}

/// The line of a card on the programs `old` it is for, cut with an ellipsis
/// where `room` cannot hold it.
fn for_line(old: &str, room: f32) -> String {
    fit_line(&format!("for {old}."), room * HEADING_SIZE / FOR_SIZE)
}

/// How many cards fit across a page `page` wide, and how wide each is.
fn columns(page: f32) -> (usize, f32) {
    let cols = (((page + GAP) / (CARD_MIN + GAP)) as usize).clamp(1, 3);
    (cols, (page - GAP * (cols - 1) as f32) / cols as f32)
}

/// The pixel top of an app's card in its category's colour.
fn card_art(app: &App) -> pixels::Pixels {
    pixels::dissolve(Ink::for_category(app.manifest.category.as_deref()), seed(app.id()))
        .cell(6.0)
        .corner(style::CARD_RADIUS)
        .on_paper()
        .strength(CARD_ART)
}

/// Cards in rows of `cols`, the last row filled out so every card keeps
/// its width.
pub(super) fn grid<'a>(cards: Vec<Element<'a, Message>>, cols: usize) -> Element<'a, Message> {
    let mut out = column![].spacing(GAP);
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        let mut r = row![].spacing(GAP);
        for _ in 0..cols {
            r = r.push(cards.next().unwrap_or_else(|| Space::new().width(FILL).into()));
        }
        out = out.push(r);
    }
    out.into()
}

const CALLOUT_SIZE: f32 = 14.5;
const CALLOUT_LINE: f32 = 1.45;

/// "Drop-in" or "Similar" in an outlined box, as on a card of the website.
fn fit_box<'a>(rel: Relation) -> Element<'a, Message> {
    container(fit(rel))
        .height(26)
        .padding([0.0, 6.5])
        .center_y(26)
        .style(style::fit)
        .into()
}

/// A heading of a card, on one line.
fn card_heading<'a>(s: String, faint: bool) -> text::Text<'a> {
    text(s)
        .size(HEADING_SIZE)
        .font(style::SEMIBOLD)
        .line_height(HEADING_LINE)
        .wrapping(text::Wrapping::None)
        .style(move |t: &Theme| text::Style {
            color: Some(if faint { style::faint(t) } else { style::heading(t) }),
        })
}

/// The programs `old` a card is for, on a `line` of that width, and under it
/// how closely it replaces them.
fn for_rows<'a>(old: &str, rel: Relation, line: f32) -> Element<'a, Message> {
    column![card_heading(for_line(old, line), true).size(FOR_SIZE), fit_box(rel)]
        .spacing(8)
        .into()
}

/// What a card `width` wide says: its `logo` and the marks on the app with
/// the `notes` on the features asked for, each as shown and whole, the name,
/// what it is for, the description and the `meta` row.
fn card_body<'a>(
    app: &'a App,
    old: &str,
    rel: Relation,
    width: f32,
    logo: Element<'a, Message>,
    meta: Row<'a, Message>,
    notes: Vec<(String, String)>,
) -> Element<'a, Message> {
    let line = width - 44.0;
    // About how many characters of the name fit.
    let big = (line / 12.2) as usize;

    let mut marks = column![].spacing(6).align_x(Alignment::End);
    if app.unofficial().is_some() {
        marks = marks.push(unofficial(app));
    }
    if app.partial_rust() {
        marks = marks.push(partly_rust(app));
    }
    if app.new_project() {
        marks = marks.push(pill("New project", Tone::Warn));
    }
    for mark in trust_marks(app, Place::Card) {
        marks = marks.push(mark);
    }
    for (shown, whole) in notes {
        let tag = pill(shown.clone(), Tone::Neutral);
        marks = marks.push(match shown == whole {
            true => tag,
            false => tooltip(
                tag,
                container(text(whole).size(12)).padding([7, 10]).style(style::hint),
                tooltip::Position::Bottom,
            )
            .gap(6)
            .into(),
        });
    }
    let mut what = column![card_heading(clip(&app.manifest.name, big), false)];
    if !old.is_empty() {
        what = what.push(for_rows(old, rel, line));
    }
    let body = column![
        row![logo, Space::new().width(FILL), marks].align_y(Alignment::Start),
        what,
        description(app.description(), 14.5, text::LineHeight::default()),
        soft_line(),
        meta.height(30),
    ]
    .spacing(12);
    container(body)
        .padding(iced::Padding {
            top: 34.0,
            right: 22.0,
            bottom: 18.0,
            left: 22.0,
        })
        .height(FILL)
        .into()
}

const SHOP_NAME_SIZE: f32 = 16.0;

/// The name of an app on a compact card, cut with an ellipsis where the card
/// is too narrow for it.
fn shop_name(name: &str) -> Element<'_, Message> {
    container(responsive(move |room| {
        text(fit_line(name, room.width * HEADING_SIZE / SHOP_NAME_SIZE))
            .size(SHOP_NAME_SIZE)
            .font(style::SEMIBOLD)
            .wrapping(text::Wrapping::None)
            .into()
    }))
    .height(21)
    .into()
}

/// Two lines on what an app is, for a compact card.
fn shop_about(app: &App) -> Element<'_, Message> {
    container(description(app.description(), 13.0, text::LineHeight::Relative(1.35)))
        .height(36)
        .into()
}

const NOTICE_SIZE: f32 = 14.0;
const NOTICE_LINE: f32 = 1.45;

fn notice_text<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).size(NOTICE_SIZE).line_height(NOTICE_LINE)
}

/// Something to know before installing an app. The box carries the tone; the
/// words stay in the text colour, so they are easy to read.
fn notice<'a>(content: impl Into<Element<'a, Message>>, tone: Tone) -> Element<'a, Message> {
    container(content)
        .padding([12, 18])
        .width(FILL)
        .style(style::notice_box(tone))
        .into()
}

/// A fact about an app in a small box: its kind, its category.
fn chip<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content).padding([2, 8]).style(style::chip).into()
}

fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A stable number for an app, so its art looks the same every time.
pub(super) fn seed(id: &str) -> u32 {
    id.bytes()
        .fold(2_166_136_261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16_777_619))
}

fn filter_button<'a>(label: impl text::IntoFragment<'a>, active: bool, message: Message) -> Element<'a, Message> {
    button(text(label).size(13).height(FILL).align_y(Alignment::Center))
        .height(32)
        .padding([0, 12])
        .style(style::filter(active))
        .on_press(message)
        .into()
}

/// What a search that finds nothing says.
pub(super) fn nothing_found(query: &str) -> String {
    format!(
        "Nothing found for “{}”. Try what the software does, like “search” or “terminal”, or a program you use now.",
        query.trim()
    )
}

fn empty_search<'a>(query: &str) -> Element<'a, Message> {
    muted(nothing_found(query)).size(14).into()
}

impl Rustyard {
    /// The single Install / Update / Open control for an application.
    pub(super) fn action<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let id = app.id().to_string();
        if self.busy.contains_key(app.id()) {
            return self.busy_button(app.id(), 84.0, 30.0);
        }
        if app.manifest.kind != Kind::Application {
            return badge(app.manifest.kind.label(), Tone::Neutral);
        }
        if self.receipt(&id).is_some() {
            if self.updates().iter().any(|u| u.id == id) {
                return small("Update", style::primary)
                    .width(84)
                    .on_press(Message::Install(vec![id], Intent::Update))
                    .into();
            }
            return small("Open", style::secondary)
                .width(84)
                .on_press(Message::Launch(id))
                .into();
        }
        if !self.available_here(app) {
            return faint(format!("Not for {}", self.host.platform.os.label()))
                .size(12)
                .into();
        }
        small("Install", style::secondary)
            .width(84)
            .on_press(Message::Install(vec![id], Intent::Copy))
            .into()
    }

    /// How many cards fit across the page, and how wide each is.
    pub(super) fn columns(&self) -> (usize, f32) {
        columns(self.page_width())
    }

    /// An app as a card of the website's catalog: the pixel dissolve of its
    /// category along the top, the logo, the name, what it is for and how
    /// closely it replaces that, then its stars, its share of Rust and its
    /// one action.
    pub(super) fn card<'a>(
        &'a self,
        app: &'a App,
        replaces: Option<(String, Relation)>,
        width: f32,
    ) -> Element<'a, Message> {
        let (old, rel) = replaces.unwrap_or_else(|| {
            let alts = &app.manifest.alternatives_to;
            let names: Vec<&str> = alts.iter().map(|a| self.index.incumbent_name(a.name())).collect();
            (names.join(", "), app.manifest.overall_relation())
        });
        let theme = self.theme();
        let mut meta = row![
            rich_text![
                span::<(), _>("★ ").color(style::ORANGE),
                span(short_number(app.meta.stars)).color(style::muted(&theme))
            ]
            .size(13.5)
        ]
        .spacing(16)
        .align_y(Alignment::Center);
        if app.meta.rust_percent > 0 {
            meta = meta.push(muted(format!("{}% Rust", app.meta.rust_percent)).size(13.5));
        }
        meta = meta.push(Space::new().width(FILL)).push(self.action(app));
        let logo = self.framed(app.id(), &app.manifest.name, 46.0);
        let notes = self.coverage_parts(app, ((width - 44.0) / 9.0) as usize);
        let body = card_body(app, &old, rel, width, logo, meta, notes);
        button(container(stack![body, card_art(app)]).clip(true))
            .width(FILL)
            .height(CARD_HEIGHT)
            .padding(0)
            .style(style::swap)
            .on_press(Message::Open(app.id().to_string()))
            .into()
    }

    pub(super) fn stars<'a>(&self, n: u64) -> Element<'a, Message> {
        let theme = self.theme();
        rich_text![
            span::<(), _>("★ ").color(style::ORANGE),
            span(short_number(n)).color(style::muted(&theme))
        ]
        .size(12.5)
        .into()
    }

    /// The app suggested for each program found here: its first alternative
    /// that runs on this system.
    pub(super) fn suggested(&self) -> Vec<(&App, Listed<'_>)> {
        let os = self.host.platform.os;
        let fits = |app: &&App| app.manifest.kind == Kind::Application && app.supports(os);
        self.found
            .iter()
            .flatten()
            .filter_map(|f| {
                f.alternatives.iter().find_map(|(id, rel, note)| {
                    let app = self.index.app(id).filter(fits)?;
                    Some((app, (f, *rel, note.as_deref())))
                })
            })
            .collect()
    }

    /// One row per suggested app, however many of the tools here it is
    /// suggested for (ripgrep for grep, ag and ack): those tools, how it
    /// relates to them, and whether any comes with a caveat.
    pub(super) fn swap_rows(&self) -> Vec<(String, &App, Relation, bool)> {
        let mut apps: Vec<(&App, Vec<Listed>)> = Vec::new();
        for (app, listed) in self.suggested() {
            match apps.iter_mut().find(|(a, _)| a.id() == app.id()) {
                Some((_, all)) => all.push(listed),
                None => apps.push((app, vec![listed])),
            }
        }
        apps.into_iter()
            .map(|(app, all)| {
                let (rel, old) = stands_in(all);
                let names: Vec<&str> = old.iter().map(|(f, ..)| f.incumbent.as_str()).collect();
                let caveat = old.iter().any(|(.., note)| note.is_some());
                (names.join(", "), app, rel, caveat)
            })
            .collect()
    }

    /// The apps "Replace all" installs: plain direct replacements only.
    pub(super) fn replace_all(&self, rows: &[(String, &App, Relation, bool)]) -> Vec<String> {
        let todo = rows
            .iter()
            // Partial ones, and those with a caveat, deserve a look one by one.
            .filter(|(_, a, rel, caveat)| *rel == Relation::Direct && !caveat && self.replaceable(a))
            // A row covers what its app was suggested for; the names it takes
            // over can belong to other programs.
            .filter(|(_, a, ..)| self.standing(a.id()) == (Relation::Direct, None))
            .map(|(_, a, ..)| a.id().to_string())
            .filter(|id| self.receipt(id).is_none() && !self.busy.contains_key(id.as_str()));
        // eza and lsd both stand in for ls: the first keeps it, and the other
        // is left for the user to replace or install on its own.
        takeover::one_owner(todo.map(|id| {
            let names = self.old_names(&id);
            (id, names)
        }))
    }

    /// Featured swaps: what people replace most, each a shortcut to the
    /// alternative's page, with the website's pixel dissolve along the top.
    pub(super) fn swaps(&self) -> Element<'_, Message> {
        let mut r = row![].spacing(12);
        for id in FEATURED {
            let Some(inc) = self.index.incumbent(id) else { continue };
            let Some((app, rel, _)) = self
                .index
                .alternatives_for(inc)
                .into_iter()
                .find(|(a, ..)| !a.partial_rust())
            else {
                continue;
            };
            let ink = Ink::for_category(app.manifest.category.as_deref());
            let body = column![
                rich_text![span::<(), _>(inc.name.clone()).strikethrough(true)]
                    .size(13)
                    .style(|t: &Theme| text::Style {
                        color: Some(style::faint(t)),
                    }),
                text(app.manifest.name.clone()).size(20).font(style::SEMIBOLD),
                fit(rel),
            ]
            .spacing(6);
            let card = column![
                pixels::dissolve(ink, seed(app.id()))
                    .corner(style::CARD_RADIUS)
                    .on_paper(),
                container(body).padding(iced::Padding {
                    top: 10.0,
                    right: 18.0,
                    bottom: 18.0,
                    left: 18.0,
                }),
            ];
            r = r.push(
                button(card)
                    .width(FILL)
                    .padding(0)
                    .style(style::swap)
                    .on_press(Message::Open(app.id().to_string())),
            );
        }
        r.into()
    }

    /// Whether Discover lists `app` under the category picked.
    pub(super) fn in_category(&self, app: &App) -> bool {
        self.category
            .as_deref()
            .is_none_or(|c| app.manifest.category.as_deref() == Some(c))
    }

    fn result_row<'a>(&'a self, app: &'a App, replaces: Option<(String, Relation)>) -> Element<'a, Message> {
        let mut name = row![text(app.manifest.name.clone()).size(15).font(style::SEMIBOLD)]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some((old, rel)) = replaces.or_else(|| {
            let names: Vec<&str> = app
                .manifest
                .alternatives_to
                .iter()
                .map(|a| self.index.incumbent_name(a.name()))
                .collect();
            (!names.is_empty()).then(|| (names.join(", "), app.manifest.overall_relation()))
        }) {
            name = name
                .push(faint(format!("for {}", clip(&old, 40))).size(14))
                .push(fit(rel));
        }
        if app.unofficial().is_some() {
            name = name.push(unofficial(app));
        }
        if app.partial_rust() {
            name = name.push(partly_rust(app));
        }
        let mut about = column![name].spacing(3);
        if let Some(note) = self.coverage_note(app) {
            about = about.push(muted(note).size(13));
        }
        let line = row![
            self.framed(app.id(), &app.manifest.name, 36.0),
            about
                .push(
                    muted(clip(app.description(), ((self.page_width() - 300.0) / 7.2) as usize))
                        .size(13.5)
                        .wrapping(text::Wrapping::None)
                )
                .width(FILL)
                .clip(true),
            container(self.stars(app.meta.stars)).width(64).align_x(Alignment::End),
            container(self.action(app)).width(96).align_x(Alignment::End),
        ]
        .spacing(14)
        .align_y(Alignment::Center);
        button(line)
            .padding([9, 8])
            .width(FILL)
            .style(style::row)
            .on_press(Message::Open(app.id().to_string()))
            .into()
    }

    /// The apps Discover features, each with its line.
    pub(super) fn featured_apps(&self) -> Vec<(&App, &'static str)> {
        [
            ("zed", "Code at the speed of thought."),
            ("typst", "LaTeX, without the pain."),
            ("uv", "Python packages, up to 100× faster."),
        ]
        .into_iter()
        .filter_map(|(id, line)| Some((self.index.app(id)?, line)))
        .collect()
    }

    /// Install, Update or Open in the size of a page's main button, or how
    /// far an install has come.
    fn main_action<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let id = app.id().to_string();
        if self.busy.contains_key(app.id()) {
            return self.busy_button(app.id(), 150.0, 42.0);
        }
        let big = |label: String, style: ButtonStyle, press: Message| -> Element<'a, Message> {
            button(
                text(label)
                    .size(15)
                    .font(style::SEMIBOLD)
                    .height(FILL)
                    .align_y(Alignment::Center),
            )
            .height(42)
            .padding([0, 24])
            .style(style)
            .on_press(press)
            .into()
        };
        if self.receipt(&id).is_some() {
            if self.updates().iter().any(|u| u.id == id) {
                return big(
                    "Update".into(),
                    style::primary,
                    Message::Install(vec![id], Intent::Update),
                );
            }
            return big("Open".into(), style::secondary, Message::Launch(id));
        }
        if !app.supports(self.host.platform.os) || app.manifest.kind != Kind::Application {
            return faint(format!("Not for {}", self.host.platform.os.label()))
                .size(13)
                .into();
        }
        big(
            "Install".into(),
            style::primary,
            Message::Install(vec![id], Intent::Copy),
        )
    }

    /// An install under way, as a button filling up with its progress.
    pub(super) fn busy_button<'a>(&self, id: &str, width: f32, height: f32) -> Element<'a, Message> {
        let (share, label) = match self.progress.get(id) {
            Some(Progress::Download { done, total }) if *total > 0 => {
                let f = *done as f32 / *total as f32;
                (0.8 * f, format!("{:.0}%", f * 100.0))
            }
            Some(Progress::Download { .. }) => (0.2, "Downloading".into()),
            Some(Progress::Verify) => (0.85, "Checking".into()),
            Some(Progress::Extract | Progress::Install) => (0.92, "Installing".into()),
            _ => (
                0.06,
                self.busy
                    .get(id)
                    .map_or("Working", |s| s.trim_end_matches('…'))
                    .to_string(),
            ),
        };
        stack![
            iced::widget::progress_bar(0.0..=1.0, share)
                .length(width)
                .girth(height)
                .style(style::fill_button),
            container(text(label).size(12.5).font(style::MEDIUM))
                .width(width)
                .height(height)
                .center_x(width)
                .center_y(height),
        ]
        .into()
    }

    /// The featured app at the top of Discover, changing every few seconds.
    fn featured_view(&self) -> Option<Element<'_, Message>> {
        let list = self.featured_apps();
        if list.is_empty() {
            return None;
        }
        let at = self.featured % list.len();
        let (app, line) = list[at];
        let eyebrow = match &app.manifest.category {
            Some(c) => format!("FEATURED  ·  {}", c.to_uppercase()),
            None => "FEATURED".into(),
        };
        let words = column![
            text(eyebrow).size(12).font(style::SEMIBOLD).color(style::ORANGE),
            text(line)
                .size(36)
                .font(style::SEMIBOLD)
                .line_height(1.1)
                .style(|t: &Theme| text::Style {
                    color: Some(style::heading(t)),
                }),
            row![
                text(app.manifest.name.clone()).size(16).font(style::SEMIBOLD),
                self.stars(app.meta.stars)
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            muted(clip(app.description(), 150)).size(15).line_height(1.45),
            Space::new().height(4),
            row![
                self.main_action(app),
                button(text("See details").size(14).font(style::SEMIBOLD))
                    .padding([0, 8])
                    .style(style::link)
                    .on_press(Message::Open(app.id().to_string())),
            ]
            .spacing(14)
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .width(FILL);
        let mut dots = row![].spacing(6).align_y(Alignment::Center);
        for i in 0..list.len() {
            dots = dots.push(
                button(
                    container(Space::new())
                        .width(if i == at { 20 } else { 7 })
                        .height(7)
                        .style(style::dot(i == at)),
                )
                .padding(4)
                .style(style::quiet)
                .on_press(Message::Feature(Some(i))),
            );
        }
        let top = row![words, self.framed(app.id(), &app.manifest.name, 132.0)]
            .spacing(32)
            .align_y(Alignment::Center)
            .padding(iced::Padding {
                top: 34.0,
                right: 40.0,
                bottom: 8.0,
                left: 40.0,
            });
        Some(
            container(column![
                top,
                container(dots).padding([4, 36]),
                pixels::yard(3.0).sunk(40.0).corner(style::CARD_RADIUS - 1.0)
            ])
            // Inside the edge, which the band would cover.
            .padding(1)
            .width(FILL)
            .clip(true)
            .style(style::featured)
            .into(),
        )
    }

    /// Up to four programs found here, each with its Rust version.
    fn found_shelf(&self) -> Option<Element<'_, Message>> {
        let rows = self.swap_rows();
        if rows.is_empty() {
            return None;
        }
        let total = rows.len();
        let mut order: Vec<&(String, &App, Relation, bool)> = rows.iter().collect();
        order.sort_by_key(|(_, app, ..)| self.receipt(app.id()).is_some());
        let swap_all = self.replace_all(&rows);
        let head = row![
            column![
                group_title("Faster versions of what you use"),
                faint(format!(
                    "Found on this {}",
                    match self.host.platform.os {
                        Os::Macos => "Mac",
                        Os::Windows => "PC",
                        _ => "computer",
                    }
                ))
                .size(13.5),
            ]
            .spacing(2)
            .width(FILL),
            (swap_all.len() > 1).then(|| {
                small(format!("Swap in all {}", swap_all.len()), style::secondary)
                    .on_press(Message::Install(swap_all.clone(), Intent::Replace))
            }),
            button(text(format!("See all {total} \u{2192}")).size(14).font(style::SEMIBOLD))
                .padding([0, 4])
                .style(style::link)
                .on_press(Message::Nav(Page::Oxidize)),
        ]
        .spacing(14)
        .align_y(Alignment::End);
        let cols = if self.page_width() > 860.0 { 4 } else { 2 };
        let cards: Vec<Element<'_, Message>> = order
            .into_iter()
            .take(cols)
            .map(|(old, app, rel, caveat)| {
                let id = app.id().to_string();
                let control: Element<'_, Message> = if self.busy.contains_key(&id) {
                    self.busy_button(&id, 96.0, 30.0)
                } else if self.receipt(&id).is_some_and(|r| !r.replaces.is_empty()) {
                    badge("Swapped in", Tone::Patina)
                } else if self.receipt(&id).is_some() {
                    badge("Installed", Tone::Patina)
                } else if *rel == Relation::Direct && !caveat && self.replaceable(app) {
                    small("Swap in", style::primary)
                        .width(96)
                        .on_press(Message::Install(vec![id.clone()], Intent::Replace))
                        .into()
                } else {
                    small("Install", style::secondary)
                        .width(96)
                        .on_press(Message::Install(vec![id.clone()], Intent::Copy))
                        .into()
                };
                let body = column![
                    rich_text![span::<(), _>(clip(old, 28)).strikethrough(true)]
                        .size(13)
                        .font(style::MONO)
                        .style(|t: &Theme| text::Style {
                            color: Some(style::faint(t)),
                        }),
                    row![
                        self.framed(app.id(), &app.manifest.name, 36.0),
                        text(clip(&app.manifest.name, 18)).size(17).font(style::SEMIBOLD),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    fit(*rel),
                    row![Space::new().width(FILL), control],
                ]
                .spacing(10);
                button(column![
                    pixels::dissolve(Ink::for_category(app.manifest.category.as_deref()), seed(app.id()))
                        .corner(style::CARD_RADIUS)
                        .on_paper()
                        .strength(0.75),
                    container(body).padding(iced::Padding {
                        top: 6.0,
                        right: 16.0,
                        bottom: 16.0,
                        left: 16.0,
                    }),
                ])
                .width(FILL)
                .padding(0)
                .style(style::swap)
                .on_press(Message::Open(id))
                .into()
            })
            .collect();
        Some(column![head, grid(cards, cols)].spacing(14).into())
    }

    /// An app on Discover in a compact card: its logo, name, two lines on
    /// what it is, its stars and category, and its one action.
    fn shop_card<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let theme = self.theme();
        let meta = rich_text![
            span::<(), _>("★ ").color(style::ORANGE),
            span(short_number(app.meta.stars)).color(style::muted(&theme)),
            span(match &app.manifest.category {
                Some(c) => format!("  ·  {}", capitalize(c)),
                None => String::new(),
            })
            .color(style::faint(&theme)),
        ]
        .size(12.5)
        .wrapping(text::Wrapping::None);
        let info = column![shop_name(&app.manifest.name), shop_about(app)]
            .spacing(4)
            .width(FILL);
        button(
            column![
                row![self.framed(app.id(), &app.manifest.name, 56.0), info]
                    .spacing(14)
                    .align_y(Alignment::Start),
                row![container(meta).width(FILL).clip(true), self.action(app)]
                    .spacing(8)
                    .align_y(Alignment::Center),
            ]
            .spacing(10),
        )
        .width(FILL)
        .padding(16)
        .style(style::swap)
        .on_press(Message::Open(app.id().to_string()))
        .into()
    }

    /// Applications for this system, most starred first.
    fn popular(&self) -> Vec<&App> {
        let os = self.host.platform.os;
        let mut apps: Vec<&App> = self
            .index
            .apps
            .iter()
            .filter(|a| a.manifest.kind == Kind::Application && a.supports(os))
            .collect();
        apps.sort_by_key(|a| std::cmp::Reverse(a.meta.stars));
        apps
    }

    fn category_tiles(&self) -> Element<'_, Message> {
        let cols = if self.page_width() > 760.0 { 4 } else { 2 };
        let tiles: Vec<Element<'_, Message>> = self
            .category_counts()
            .into_iter()
            .take(8)
            .map(|(c, n)| {
                let ink = Ink::for_category(Some(c.as_str()));
                button(column![
                    pixels::dissolve(ink, seed(&c)).corner(14.0).on_paper().strength(0.8),
                    container(
                        column![
                            text(capitalize(&c)).size(16).font(style::SEMIBOLD),
                            faint(format!("{n} apps")).size(13),
                        ]
                        .spacing(2)
                    )
                    .padding(iced::Padding {
                        top: 4.0,
                        right: 16.0,
                        bottom: 14.0,
                        left: 16.0,
                    }),
                ])
                .width(FILL)
                .padding(0)
                .style(style::category_tile(ink))
                .on_press(Message::Category(Some(c)))
                .into()
            })
            .collect();
        grid(tiles, cols)
    }

    /// A short ranked list in a card: number, logo, name, a fact, action.
    fn ranked<'a>(&'a self, title: &str, apps: Vec<&'a App>, fact: impl Fn(&App) -> String) -> Element<'a, Message> {
        let mut rows = column![].spacing(2);
        for (i, app) in apps.into_iter().enumerate() {
            rows = rows.push(
                button(
                    row![
                        faint((i + 1).to_string()).size(14).font(style::MONO).width(18),
                        self.framed(app.id(), &app.manifest.name, 38.0),
                        column![
                            text(clip(&app.manifest.name, 26)).size(14.5).font(style::SEMIBOLD),
                            faint(fact(app)).size(12.5).wrapping(text::Wrapping::None),
                        ]
                        .spacing(1)
                        .width(FILL)
                        .clip(true),
                        self.action(app),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .width(FILL)
                .padding([8, 8])
                .style(style::row)
                .on_press(Message::Open(app.id().to_string())),
            );
        }
        container(column![group_title(title), rows].spacing(10))
            .padding([18, 16])
            .width(FILL)
            .style(style::card)
            .into()
    }

    /// The front of the marketplace, or what a search found.
    pub(super) fn discover(&self) -> Element<'_, Message> {
        if !self.query.trim().is_empty() {
            return self.results();
        }
        let mut col = column![self.own_update_row()].spacing(40);
        if let Some(ask) = self.start_menu_ask() {
            col = col.push(ask);
        }
        col = col.push(self.featured_view());
        col = col.push(match self.found_shelf() {
            Some(shelf) => shelf,
            None => column![group_title("Popular swaps"), self.swaps()].spacing(14).into(),
        });
        let (cols, _) = self.columns();
        let cards: Vec<Element<'_, Message>> = self
            .popular()
            .into_iter()
            .take(cols * 2)
            .map(|a| self.shop_card(a))
            .collect();
        col = col.push(
            column![
                row![
                    group_title("Most popular").width(FILL),
                    button(text("See all \u{2192}").size(14).font(style::SEMIBOLD))
                        .padding([0, 4])
                        .style(style::link)
                        .on_press(Message::Nav(Page::Browse)),
                ]
                .align_y(Alignment::End),
                grid(cards, cols)
            ]
            .spacing(14),
        );
        col = col.push(column![group_title("Browse by category"), self.category_tiles()].spacing(14));
        let desktop: Vec<&App> = self.popular().into_iter().filter(|a| a.manifest.gui).take(5).collect();
        let mut recent: Vec<&App> = self
            .popular()
            .into_iter()
            .filter(|a| a.meta.released_at.is_some())
            .collect();
        recent.sort_by(|a, b| b.meta.released_at.cmp(&a.meta.released_at));
        recent.truncate(5);
        let desktop = self.ranked("Desktop apps", desktop, |a| {
            capitalize(a.manifest.category.as_deref().unwrap_or("app"))
        });
        let recent = self.ranked("New releases", recent, |a| {
            let version = a.meta.latest_version.as_deref().map(version::display).unwrap_or("");
            let day = a.meta.released_at.as_deref().and_then(dates::day);
            [Some(version.to_string()), day]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("  ·  ")
        });
        col = col.push(if self.page_width() > 760.0 {
            Element::from(row![desktop, recent].spacing(18))
        } else {
            column![desktop, recent].spacing(18).into()
        });
        col.into()
    }

    /// The offer to install Rustyard itself, or add it to the Start menu.
    fn start_menu_ask(&self) -> Option<Element<'_, Message>> {
        let (words, yes, press) = if self.installable && !self.config.start_menu_answered {
            (
                "Install Rustyard on this computer, so it stays in the Start menu and Windows search finds it.",
                "Install",
                Message::InstallSelf,
            )
        } else if self.start_menu == Some(Own::Missing) && !self.config.start_menu_answered {
            (
                "Add Rustyard to the Start menu, so you can search for it?",
                "Add",
                Message::StartMenu(true),
            )
        } else {
            return None;
        };
        Some(panel(
            row![
                muted(words).size(13).width(FILL),
                button(text("Not now").size(13))
                    .padding([6, 14])
                    .style(style::secondary)
                    .on_press(Message::SkipStartMenu),
                button(text(yes).size(13).font(style::SEMIBOLD))
                    .padding([6, 14])
                    .style(style::primary)
                    .on_press(press),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ))
    }

    fn more_button<'a>(&self, count: usize) -> Option<Element<'a, Message>> {
        (count > self.shown).then(|| {
            container(
                button(
                    text(format!("Show {} more", (count - self.shown).min(PAGE)))
                        .size(14)
                        .font(style::MEDIUM)
                        .height(FILL)
                        .align_y(Alignment::Center),
                )
                .height(38)
                .padding([0, 18])
                .style(style::secondary)
                .on_press(Message::More),
            )
            .center_x(FILL)
            .padding([8, 0])
            .into()
        })
    }

    /// What a search found, the closest first.
    fn results(&self) -> Element<'_, Message> {
        let os = self.host.platform.os;
        let filters = self.search_filters;
        let active = filters.desktop || filters.current_os;
        let (total, count, hits, unknown) = self.found(self.shown);
        if total == 0 && !active && self.need.is_empty() {
            return empty_search(&self.query);
        }
        let mut controls = row![
            filter_button(
                "Desktop apps only",
                filters.desktop,
                Message::FilterSearch(SearchFilters {
                    desktop: !filters.desktop,
                    ..filters
                }),
            ),
            filter_button(
                format!("For {}", os.label()),
                filters.current_os,
                Message::FilterSearch(SearchFilters {
                    current_os: !filters.current_os,
                    ..filters
                }),
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if active {
            controls = controls.push(
                button(text("Clear filters").size(13))
                    .style(style::link)
                    .on_press(Message::FilterSearch(SearchFilters::default())),
            );
        }
        let controls = controls.wrap().vertical_spacing(6);
        let filtered_out = || -> Element<'_, Message> {
            muted("No results match these filters. Clear filters to see the full list.")
                .size(14)
                .into()
        };
        if count == 0 && self.need.is_empty() {
            let hint = if total == 0 {
                empty_search(&self.query)
            } else {
                filtered_out()
            };
            return column![controls, hint].spacing(16).into();
        }
        let rows: Vec<Element<'_, Message>> = hits
            .into_iter()
            .map(|(app, replaces)| self.result_row(app, replaces))
            .collect();
        let body: Element<'_, Message> = match (rows.is_empty(), total) {
            (false, _) => list(rows, [2, 0]),
            (true, 0) => muted(self.nothing_listed()).size(14).into(),
            (true, _) => filtered_out(),
        };
        column![
            group_title(&match count {
                0 => format!("No results for “{}”", self.query.trim()),
                1 => format!("1 result for “{}”", self.query.trim()),
                n => format!("{n} results for “{}”", self.query.trim()),
            }),
            self.feature_filters(),
            controls,
            body,
            self.more_button(count),
            self.unknown_note(count.saturating_sub(unknown.listed), unknown),
        ]
        .spacing(16)
        .into()
    }

    /// How many apps the query finds with the features pressed, how many of
    /// them the search filters keep, the first `limit` of those, and the apps
    /// no claim speaks of. Searches only when the query, the features or the
    /// index changed since the last frame.
    pub(super) fn found(&self, limit: usize) -> (usize, usize, Vec<(&App, Replaces)>, needs::Unknown) {
        let mut searched = self.searched.borrow_mut();
        let fresh = searched.as_ref().is_some_and(|s| {
            s.query == self.query
                && s.need == self.need
                && s.include_unknown == self.include_unknown
                && std::ptr::eq(s.index.as_ptr(), Arc::as_ptr(&self.index))
        });
        if !fresh {
            let found = search::find(&self.index, &self.list_query(&self.query, None, false));
            let unknown = self.unknowns(&found);
            let words_find = !found.hits.is_empty() || unknown.left_out > 0 || self.words_alone_find();
            let hits = found
                .hits
                .into_iter()
                .filter_map(|h| {
                    let at = self.index.apps.iter().position(|a| std::ptr::eq(a, h.app))?;
                    Some((at, h.replaces))
                })
                .collect();
            *searched = Some(Searched {
                query: self.query.clone(),
                need: self.need.clone(),
                include_unknown: self.include_unknown,
                index: Arc::downgrade(&self.index),
                hits,
                unknown,
                words_find,
            });
        }
        let searched = searched.as_ref().expect("searched just above");
        let hits = &searched.hits;
        // Keep the cache independent of filter toggles and newly resolved install plans.
        let mut matching = hits
            .iter()
            .filter(|(at, _)| self.matches_search_filters(&self.index.apps[*at]));
        let shown: Vec<_> = matching
            .by_ref()
            .take(limit)
            .map(|(at, replaces)| (&self.index.apps[*at], replaces.clone()))
            .collect();
        let count = if self.search_filters.desktop || self.search_filters.current_os {
            shown.len() + matching.count()
        } else {
            hits.len()
        };
        (hits.len(), count, shown, searched.unknown)
    }

    /// Whether the words of the search find any app, the features pressed
    /// aside.
    fn words_alone_find(&self) -> bool {
        let mut q = self.list_query(&self.query, None, false);
        q.need.clear();
        q.include_unknown = false;
        !search::find(&self.index, &q).hits.is_empty()
    }

    /// Whether the words of the search find any app, the features pressed
    /// aside, as the last search found.
    pub(super) fn words_find(&self) -> bool {
        self.found(0);
        self.searched.borrow().as_ref().is_none_or(|s| s.words_find)
    }

    /// The apps a category page lists, in order, and those no claim speaks
    /// of. With features pressed they come as search finds them, the apps
    /// known to have them all fully first; without, in the order picked.
    pub(super) fn browsed(&self) -> (Vec<&App>, needs::Unknown) {
        let mut browsed = self.browsed.borrow_mut();
        let fresh = browsed.as_ref().is_some_and(|b| {
            b.category == self.category
                && b.desktop_only == self.desktop_only
                && b.sort == self.sort
                && b.need == self.need
                && b.include_unknown == self.include_unknown
                && std::ptr::eq(b.index.as_ptr(), Arc::as_ptr(&self.index))
        });
        if !fresh {
            let (apps, unknown) = self.list_browsed();
            *browsed = Some(Browsed {
                index: Arc::downgrade(&self.index),
                category: self.category.clone(),
                desktop_only: self.desktop_only,
                sort: self.sort,
                need: self.need.clone(),
                include_unknown: self.include_unknown,
                apps,
                unknown,
            });
        }
        let browsed = browsed.as_ref().expect("listed just above");
        let apps = browsed.apps.iter().map(|at| &self.index.apps[*at]).collect();
        (apps, browsed.unknown)
    }

    /// What [`Self::browsed`] keeps: the apps as positions in the index.
    fn list_browsed(&self) -> (Vec<usize>, needs::Unknown) {
        let all = &self.index.apps;
        if !self.need.is_empty() {
            let q = self.list_query("", self.category.as_deref(), self.desktop_only);
            let found = search::find(&self.index, &q);
            let unknown = self.unknowns(&found);
            let position = |hit: &search::Hit| all.iter().position(|a| std::ptr::eq(a, hit.app));
            return (found.hits.iter().filter_map(position).collect(), unknown);
        }
        let mut apps: Vec<usize> = (0..all.len())
            .filter(|at| self.in_category(&all[*at]) && (!self.desktop_only || all[*at].manifest.gui))
            .collect();
        match self.sort {
            Sort::Popular => apps.sort_by_key(|at| std::cmp::Reverse(all[*at].meta.stars)),
            Sort::Recent => apps.sort_by_key(|at| std::cmp::Reverse(&all[*at].meta.released_at)),
            Sort::Name => apps.sort_by_cached_key(|at| all[*at].manifest.name.to_lowercase()),
        }
        (apps, needs::Unknown::default())
    }

    /// Every app, or a category's, in the order picked.
    pub(super) fn browse(&self) -> Element<'_, Message> {
        let (apps, unknown) = self.browsed();
        let count = apps.len();
        let title = self
            .category
            .as_deref()
            .map_or_else(|| "All apps".to_string(), capitalize);
        let segment = |label: &'static str, s: Sort| {
            button(text(label).size(13))
                .padding([5, 14])
                .style(style::segment(self.sort == s))
                .on_press(Message::Sort(s))
        };
        let sorts = container(
            row![
                segment("Popular", Sort::Popular),
                segment("Recently updated", Sort::Recent),
                segment("A–Z", Sort::Name)
            ]
            .spacing(2),
        )
        .padding(3)
        .style(style::segments);
        let desktop = filter_button(
            "Desktop apps only",
            self.desktop_only,
            Message::DesktopOnly(!self.desktop_only),
        );
        let head = column![
            row![
                text(title)
                    .size(30)
                    .font(style::SEMIBOLD)
                    .style(|t: &Theme| text::Style {
                        color: Some(style::heading(t)),
                    }),
                faint(match count {
                    1 => "1 app".to_string(),
                    n => format!("{n} apps"),
                })
                .size(16),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            row![
                match self.need.is_empty() {
                    true => Element::from(sorts),
                    false => faint("Apps known to have them fully come first").size(13).into(),
                },
                desktop,
                Space::new().width(FILL)
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            self.feature_filters(),
        ]
        .spacing(14);
        let (cols, width) = self.columns();
        let cards: Vec<Element<'_, Message>> = apps
            .into_iter()
            .take(self.shown)
            .map(|a| self.card(a, None, width))
            .collect();
        let body: Element<'_, Message> = if !cards.is_empty() {
            grid(cards, cols)
        } else if !self.need.is_empty() {
            muted(self.nothing_listed()).size(14).into()
        } else {
            muted("No desktop apps here yet. Turn off “Desktop apps only” to see the rest.")
                .size(14)
                .into()
        };
        column![
            head,
            body,
            self.more_button(count),
            self.unknown_note(count - unknown.listed, unknown),
        ]
        .spacing(22)
        .into()
    }

    fn back_label(&self) -> &'static str {
        match self.page {
            Page::Discover => "Discover",
            Page::Browse => "Categories",
            Page::Apps => "My apps",
            Page::Oxidize => self.oxidize_label(),
            Page::Settings => "Settings",
            Page::Port => "Oxidize your app",
        }
    }

    /// The steps an app's page offers, the main one first, in ink.
    fn detail_actions<'a>(&'a self, app: &'a App) -> Vec<Element<'a, Message>> {
        let id = app.id();
        let receipt = self.receipt(id);
        let mut out: Vec<Element<'a, Message>> = Vec::new();
        if let Some(state) = self.busy_label(id) {
            out.push(container(muted(state).size(13.5)).center_y(38).into());
        } else {
            let offer =
                app.manifest.kind == Kind::Application && app.supports(self.host.platform.os) && self.replaceable(app);
            let update = receipt.is_some() && self.updates().iter().any(|u| u.id == id);
            if offer {
                out.push(
                    wide(
                        match receipt {
                            None => format!("Install and use for {}", self.old_names(id).join(", ")),
                            Some(_) => format!("Use for {}", self.old_names(id).join(", ")),
                        },
                        style::primary,
                    )
                    .on_press(Message::Install(vec![id.into()], Intent::Replace))
                    .into(),
                );
                out.push(match (receipt, update) {
                    (None, _) => wide("Install alongside", style::secondary)
                        .on_press(Message::Install(vec![id.into()], Intent::Copy))
                        .into(),
                    (Some(_), true) => wide("Update", style::secondary)
                        .on_press(Message::Install(vec![id.into()], Intent::Update))
                        .into(),
                    (Some(_), false) => wide("Open", style::secondary)
                        .on_press(Message::Launch(id.into()))
                        .into(),
                });
            } else if app.manifest.kind != Kind::Application {
                out.push(
                    container(badge(app.manifest.kind.label(), Tone::Neutral))
                        .center_y(38)
                        .into(),
                );
            } else if receipt.is_some() {
                if update {
                    out.push(
                        wide("Update", style::primary)
                            .on_press(Message::Install(vec![id.into()], Intent::Update))
                            .into(),
                    );
                    out.push(
                        wide("Open", style::secondary)
                            .on_press(Message::Launch(id.into()))
                            .into(),
                    );
                } else {
                    out.push(wide("Open", style::primary).on_press(Message::Launch(id.into())).into());
                }
            } else if self.available_here(app) {
                out.push(
                    wide("Install", style::primary)
                        .on_press(Message::Install(vec![id.into()], Intent::Copy))
                        .into(),
                );
            } else {
                out.push(
                    container(faint(format!("Not for {}", self.host.platform.os.label())).size(13.5))
                        .center_y(38)
                        .into(),
                );
            }
            if receipt.is_some() {
                out.push(
                    wide("Uninstall", style::danger)
                        .on_press(Message::AskUninstall(id.into()))
                        .into(),
                );
            }
        }
        if let Some(h) = &app.meta.homepage {
            out.push(
                wide("Go to website", style::secondary)
                    .on_press(Message::Url(h.clone()))
                    .into(),
            );
        }
        out
    }

    /// An app's page, laid out as on the website: where it sits, its name
    /// and what it is, a panel of what to do with it, what it replaces and
    /// how it installs, with its details in a column on the right.
    pub(super) fn detail_view(&self, id: &str) -> Element<'_, Message> {
        let back = button(text(self.back_label()).size(14))
            .padding(0)
            .style(style::link)
            .on_press(Message::Back);
        let Some(app) = self.index.app(id) else {
            return column![back, muted("This application is no longer in the registry.")]
                .spacing(16)
                .into();
        };
        let receipt = self.receipt(id);

        let slash = || faint("/").size(14);
        let mut trail = row![back, slash()].spacing(8).align_y(Alignment::Center);
        if let Some(c) = &app.manifest.category {
            trail = trail
                .push(
                    button(text(capitalize(c)).size(14))
                        .padding(0)
                        .style(style::link)
                        .on_press(Message::Category(Some(c.clone()))),
                )
                .push(slash());
        }
        trail = trail.push(muted(app.manifest.name.clone()).size(14));

        let mut chips = row![].spacing(6).align_y(Alignment::Center);
        if app.manifest.kind != Kind::Application {
            chips = chips.push(chip(text(app.manifest.kind.label()).size(13)));
        }
        if let Some(c) = &app.manifest.category {
            chips = chips.push(chip(text(capitalize(c)).size(13)));
        }
        if app.meta.archived {
            chips = chips.push(pill("Archived", Tone::Warn));
        }
        if app.unofficial().is_some() {
            chips = chips.push(pill("Unofficial", Tone::Warn));
        }
        if app.partial_rust() {
            chips = chips.push(partly_rust(app));
        }
        if app.new_project() {
            chips = chips.push(pill("New project", Tone::Warn));
        }
        for mark in trust_marks(app, Place::Page) {
            chips = chips.push(mark);
        }
        let test_here = app.tested_on(self.host.platform);
        match test_here.map(|r| r.outcome) {
            Some(Outcome::Starts) => {
                chips = chips.push(pill(
                    format!("Installs and starts on {}", self.host.platform),
                    Tone::Patina,
                ))
            }
            Some(Outcome::Fails) => {
                chips = chips.push(pill(
                    format!("Failed our install check on {}", self.host.platform),
                    Tone::Warn,
                ))
            }
            None => {}
        }
        let mut about = column![
            text(app.manifest.name.clone())
                .size(40)
                .font(style::SEMIBOLD)
                .line_height(1.1)
                .style(|t: &Theme| text::Style {
                    color: Some(style::heading(t)),
                }),
            muted(app.description()).size(16),
            chips.wrap().vertical_spacing(6),
        ]
        .spacing(8)
        .width(FILL);
        let mut notices: Vec<Element<'_, Message>> = Vec::new();
        if let Some(note) = app.unofficial_note() {
            notices.push(notice(notice_text(note), Tone::Warn));
        }
        if let Some(note) = app.partial_rust_note() {
            notices.push(notice(notice_text(note), Tone::Rust));
        }
        if let Some(detail) = app.new_project_detail() {
            notices.push(notice(
                rich_text![
                    span::<(), _>("New project.").font(style::SEMIBOLD),
                    span(" "),
                    span(detail)
                ]
                .size(NOTICE_SIZE)
                .line_height(NOTICE_LINE),
                Tone::Warn,
            ));
        }
        for fix in app.fixes() {
            notices.push(notice(
                row![
                    notice_text(fix.note).width(FILL),
                    button(text("Open issue").size(13))
                        .padding([6, 14])
                        .style(style::secondary)
                        .on_press(Message::Url(fix.issue)),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                Tone::Warn,
            ));
        }
        if let Some(r) = test_here.filter(|r| r.outcome == Outcome::Fails) {
            notices.push(notice(notice_text(dates::in_text(&r.note())), Tone::Warn));
        }
        about = about.push(receipt.filter(|r| !r.replaces.is_empty()).map(|r| self.replaced(r)));
        let header = row![self.framed(app.id(), &app.manifest.name, 112.0), about]
            .spacing(20)
            .align_y(Alignment::Start);

        let mut steps = row![].spacing(8).align_y(Alignment::Center);
        for b in self.detail_actions(app) {
            steps = steps.push(b);
        }
        let actions = self.action_card(
            app,
            column![
                steps.wrap().vertical_spacing(8),
                soft_line(),
                row![
                    button(starred(star_label("Star on GitHub", app.meta.stars), 13.5, style::MEDIUM).height(FILL))
                        .height(34)
                        .padding([0, 14])
                        .style(style::secondary)
                        .on_press(Message::Url(app.manifest.repository.clone())),
                    faint("Like it? A star tells its developers it helped.").size(13),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
                .wrap()
                .vertical_spacing(6),
            ]
            .spacing(14),
        );

        let only_one = app.manifest.alternatives_to.len() == 1;
        let mut replaces = column![].spacing(0);
        if app.manifest.alternatives_to.is_empty() {
            replaces = replaces.push(container(muted("No mapping listed.").size(14)).padding([14, 18]));
        }
        for (i, alt) in app.manifest.alternatives_to.iter().enumerate() {
            if i > 0 {
                replaces = replaces.push(soft_line());
            }
            let mut c = column![
                row![
                    text(self.index.incumbent_name(alt.name()).to_string())
                        .size(16)
                        .font(style::SEMIBOLD)
                        .width(FILL),
                    fit(alt.relation())
                ]
                .spacing(10)
                .align_y(Alignment::Center)
            ]
            .spacing(4);
            if let Some(n) = alt.notes() {
                c = c.push(muted(n.to_string()).size(14));
            } else if only_one {
                c = c.push(muted(self.fit_in_words(alt)).size(14));
            }
            replaces = replaces.push(container(c).padding([14, 18]).width(FILL));
        }
        let replaces = column![
            group_title("Replaces"),
            container(replaces).width(FILL).style(style::card)
        ]
        .spacing(12);

        let tech_toggle = button(
            text(if self.show_tech {
                "Hide technical details"
            } else {
                "Show technical details"
            })
            .size(13.5)
            .font(style::SEMIBOLD),
        )
        .style(style::link)
        .padding(0)
        .on_press(Message::ToggleTech);
        let installs = column![
            group_title("How it installs on this computer"),
            self.technical(app, receipt),
            tech_toggle,
            faint("Rustyard checks where software comes from, not what it does. Being open source or written in Rust does not make software safe.")
                .size(13),
        ]
        .spacing(12);

        let (answer, replaces) = if only_one {
            (Some(replaces.into()), None)
        } else {
            (self.callout(app), Some(replaces))
        };
        let main = column![replaces, features(&self.index, app), installs]
            .spacing(28)
            .width(FILL);
        let stack_columns = self.page_width() < 760.0;
        let side = column![self.app_details(app, receipt), donate(app), self.found_here(app)]
            .spacing(16)
            .width(if stack_columns { FILL } else { Length::Fixed(300.0) });
        let body: Element<'_, Message> = if stack_columns {
            column![main, side].spacing(32).into()
        } else {
            row![main, side].spacing(32).align_y(Alignment::Start).into()
        };
        column![
            trail,
            header,
            actions,
            (!notices.is_empty()).then(|| Column::with_children(notices).spacing(10)),
            answer,
            self.stats(app),
            body,
            self.more_in_category(app)
        ]
        .spacing(24)
        .into()
    }

    /// How closely an app stands in for `alt`, where the registry has no notes
    /// on it.
    fn fit_in_words(&self, alt: &Alternative) -> String {
        match alt.relation() {
            Relation::Direct => "Same job, same way of working: what you know carries over.".into(),
            Relation::Partial => format!(
                "Covers much of what {} does, but works differently.",
                self.index.incumbent_name(alt.name())
            ),
        }
    }

    /// What the app is to the first of the programs it stands in for. Its
    /// mark and lead carry the relation's colour; the box stays neutral, as
    /// this is a comparison, not a warning. `None` for a single program, as
    /// the Replaces section says it all.
    fn callout<'a>(&self, app: &'a App) -> Option<Element<'a, Message>> {
        let [alt, _, ..] = app.manifest.alternatives_to.as_slice() else {
            return None;
        };
        let direct = alt.relation() == Relation::Direct;
        let name = self.index.incumbent_name(alt.name()).to_string();
        let lead = if direct {
            format!("Drop-in for {name}.")
        } else {
            format!("Similar to {name}.")
        };
        let rest = alt.notes().map_or_else(|| self.fit_in_words(alt), str::to_string);
        Some(
            container(
                row![
                    container(
                        container(Space::new())
                            .width(8)
                            .height(8)
                            .style(style::relation_dot(direct))
                    )
                    .center_y(CALLOUT_SIZE * CALLOUT_LINE),
                    rich_text![
                        span::<(), _>(lead)
                            .font(style::SEMIBOLD)
                            .color(style::relation(&self.theme(), direct)),
                        span(" "),
                        span(rest)
                    ]
                    .size(CALLOUT_SIZE)
                    .line_height(CALLOUT_LINE)
                    .width(FILL),
                ]
                .spacing(12)
                .align_y(Alignment::Start),
            )
            .padding([14, 18])
            .width(FILL)
            .style(style::card)
            .into(),
        )
    }

    /// Three more apps of the same category, the most starred first.
    fn more_in_category<'a>(&'a self, app: &'a App) -> Option<Element<'a, Message>> {
        let category = app.manifest.category.as_deref()?;
        let others: Vec<&App> = self
            .popular()
            .into_iter()
            .filter(|a| a.id() != app.id() && a.manifest.category.as_deref() == Some(category))
            .take(3)
            .collect();
        if others.is_empty() {
            return None;
        }
        let (cols, _) = self.columns();
        let cards = others.into_iter().take(cols).map(|a| self.shop_card(a)).collect();
        Some(
            column![
                row![
                    group_title(&format!("More in {}", capitalize(category))).width(FILL),
                    button(text("See all \u{2192}").size(14).font(style::SEMIBOLD))
                        .padding([0, 4])
                        .style(style::link)
                        .on_press(Message::Category(Some(category.to_string()))),
                ]
                .align_y(Alignment::End),
                grid(cards, cols)
            ]
            .spacing(14)
            .into(),
        )
    }

    fn action_card<'a>(&self, app: &App, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
        container(column![
            card_art(app),
            container(content).padding(iced::Padding {
                top: 6.0,
                right: 18.0,
                bottom: 16.0,
                left: 18.0,
            })
        ])
        .width(FILL)
        .style(style::card)
        .into()
    }

    fn stats<'a>(&self, app: &'a App) -> Element<'a, Message> {
        let words = |value: String| -> Element<'a, Message> {
            text(value)
                .size(20)
                .font(style::SEMIBOLD)
                .wrapping(text::Wrapping::None)
                .into()
        };
        let cell = |label: &str, value: Element<'a, Message>, sub: String| -> Element<'a, Message> {
            column![caps(label), value, faint(sub).size(12.5).wrapping(text::Wrapping::None),]
                .spacing(3)
                .width(FILL)
                .clip(true)
                .into()
        };
        let line = || container(Space::new()).width(1).height(48).style(style::rule);
        let systems: Vec<&str> = Os::ALL
            .into_iter()
            .filter(|os| app.supports(*os))
            .map(|os| os.label())
            .collect();
        let version = app.meta.latest_version.as_deref().map(version::display).unwrap_or("–");
        let released = app
            .meta
            .released_at
            .as_deref()
            .and_then(dates::day)
            .map(|d| format!("Released {d}"))
            .unwrap_or_default();
        let strip = row![
            cell(
                "Stars",
                starred(short_number(app.meta.stars), 20.0, style::SEMIBOLD).into(),
                "on GitHub".into()
            ),
            line(),
            cell("Version", words(version.to_string()), released),
            line(),
            cell(
                "Rust",
                words(format!("{}%", app.meta.rust_percent)),
                "of the code".into()
            ),
            line(),
            cell(
                "Works on",
                words(if app.supports(self.host.platform.os) {
                    "This computer".into()
                } else {
                    format!("Not {}", self.host.platform.os.label())
                }),
                if systems.is_empty() {
                    "–".into()
                } else {
                    systems.join(" · ")
                }
            ),
        ]
        .spacing(18)
        .padding([14, 4])
        .align_y(Alignment::Center);
        column![hairline(), strip, hairline()].into()
    }

    /// The website's "App details" panel: a fact a row, the value on the
    /// right.
    fn app_details<'a>(&'a self, app: &'a App, receipt: Option<&'a Receipt>) -> Element<'a, Message> {
        let fact = |k: &'static str, v: Element<'a, Message>| -> Element<'a, Message> {
            row![
                faint(k).size(13).width(Length::FillPortion(2)),
                container(v).width(Length::FillPortion(3)).align_x(Alignment::End)
            ]
            .spacing(10)
            .padding([7, 0])
            .align_y(Alignment::Center)
            .into()
        };
        let value = |s: String| -> Element<'a, Message> { text(s).size(13.5).align_x(Alignment::End).into() };
        let repo = app.manifest.repository.trim_start_matches("https://");
        let mut rows = column![
            text("App details").size(15).font(style::SEMIBOLD),
            fact(
                "Source code",
                button(text(repo.trim_start_matches("github.com/").to_string()).size(13.5))
                    .padding(0)
                    .style(style::link)
                    .on_press(Message::Url(app.manifest.repository.clone()))
                    .into()
            ),
            fact(
                "Latest version",
                value(
                    app.meta
                        .latest_version
                        .as_deref()
                        .map(version::display)
                        .unwrap_or("–")
                        .to_string()
                )
            ),
            fact(
                "Installed",
                value(
                    receipt
                        .map(|r| match &r.method {
                            Method::Package { manager, .. } => format!("With {}", manager.label()),
                            _ => version::display(&r.version).to_string(),
                        })
                        .unwrap_or_else(|| "No".into())
                )
            ),
            fact("GitHub stars", value(thousands(app.meta.stars))),
            fact("Rust", value(format!("{}% of the code", app.meta.rust_percent))),
            fact("License", value(app.meta.license.clone().unwrap_or_else(|| "–".into()))),
            fact(
                "Last activity",
                value(
                    app.meta
                        .pushed_at
                        .as_deref()
                        .and_then(dates::day)
                        .unwrap_or_else(|| "–".into())
                )
            ),
            fact(
                "Works on",
                value(
                    Os::ALL
                        .into_iter()
                        .filter(|os| app.supports(*os))
                        .map(|os| os.label())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            ),
        ]
        .spacing(2);
        let managers = app.manifest.managers();
        if !managers.is_empty() {
            let (here, other): (Vec<Manager>, Vec<Manager>) = managers.into_iter().partition(|m| self.host.has(*m));
            let names = |v: Vec<Manager>| v.iter().map(|m| m.label()).collect::<Vec<_>>().join(", ");
            let mut which = column![].spacing(4).align_x(Alignment::End);
            if !here.is_empty() {
                which = which.push(text(names(here)).size(13.5).align_x(Alignment::End));
                which = which.push(badge("On this computer", Tone::Patina));
            }
            if !other.is_empty() {
                which = which.push(muted(names(other)).size(13.5).align_x(Alignment::End));
            }
            rows = rows.push(fact("Package managers", which.into()));
        }
        container(rows).padding([16, 18]).width(FILL).style(style::card).into()
    }

    /// The website's nudge beside an app: who finds it here can help
    /// others find Rustyard.
    fn found_here<'a>(&self, app: &'a App) -> Element<'a, Message> {
        panel(
            column![
                text(format!("Found {} here?", app.manifest.name))
                    .size(15)
                    .font(style::SEMIBOLD),
                muted("A star on GitHub helps more people find Rustyard.").size(13.5),
                button(starred("Star Rustyard", 13.5, style::UI).height(FILL))
                    .height(34)
                    .padding([0, 14])
                    .style(style::secondary)
                    .on_press(Message::Url(REPO.to_string())),
            ]
            .spacing(10),
        )
    }

    pub(super) fn technical<'a>(&'a self, app: &'a App, receipt: Option<&'a Receipt>) -> Element<'a, Message> {
        let mono = |s: String| text(s).size(12.5).font(style::MONO).line_height(1.75);
        let mut c = column![mono(format!("platform:     {}", self.host.platform))];
        match self.plans.get(app.id()) {
            None => c = c.push(muted("Working out how to install on this computer…").size(12.5)),
            Some(Err(e)) => c = c.push(mono(format!("install:      {e}"))),
            Some(Ok(p)) => {
                c = c.push(mono(format!("method:       {}", p.method_label())));
                match &p.action {
                    Action::Download {
                        url, file_name, size, ..
                    } => {
                        c = c.push(mono(format!("asset:        {file_name} ({} bytes)", thousands(*size))));
                        c = c.push(mono(format!("source:       {url}")));
                    }
                    Action::Package { .. } => {
                        c = c.push(mono(format!("command:      {}", p.command().unwrap_or_default())));
                    }
                }
                c = c.push(mono(format!("verification: {}", p.verification.label())));
                for n in &p.notes {
                    c = c.push(mono(format!("note:         {}", dates::in_text(n))));
                }
            }
        }
        if self.show_tech {
            if let Some(cr) = &app.meta.crate_name {
                c = c.push(mono(format!("crate:        {cr}")));
            }
            if let Some(r) = receipt {
                c = c.push(mono(format!("installed as: {}", r.method.label())));
                c = c.push(mono(format!("verified:     {}", r.verification.label())));
                for f in r.files.iter().chain(&r.executables) {
                    c = c.push(mono(format!("owns:         {}", f.display())));
                }
            }
        }
        container(c).padding([14, 18]).width(FILL).style(style::code).into()
    }
}

/// What the project says the app has or lacks, in its own words, each with
/// a link to the page that says so. `None` when nothing is known: a feature
/// with no claim is unknown, so it is left out, never shown as missing.
fn features<'a>(index: &'a Index, app: &'a App) -> Option<Element<'a, Message>> {
    if app.meta.features.is_empty() {
        return None;
    }
    let rows = app.meta.features.iter().map(|c| feature_row(index, c)).collect();
    Some(column![group_title("Features"), list(rows, [12, 8])].spacing(12).into())
}

fn feature_row<'a>(index: &'a Index, claim: &'a Claim) -> Element<'a, Message> {
    let mut c = column![
        row![
            text(index.feature_name(&claim.feature).to_string())
                .size(16)
                .font(style::SEMIBOLD)
                .width(FILL),
            badge(claim.state.label(), state_tone(claim.state)),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
    ]
    .spacing(4);
    if let Some(systems) = claim.systems() {
        c = c.push(faint(systems).size(13));
    }
    if let Some(q) = &claim.quote {
        c = c.push(muted(format!("\u{201c}{q}\u{201d}")).size(14).line_height(1.45));
    }
    if let Some(n) = &claim.note {
        c = c.push(muted(n.clone()).size(13.5));
    }
    c.push(
        row![
            faint(dates::in_text(&claim.provenance())).size(12.5),
            button(text(page_name(&claim.evidence)).size(12.5))
                .padding(0)
                .style(style::link)
                .on_press(Message::Url(claim.evidence.clone())),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .wrap()
        .vertical_spacing(2),
    )
    .into()
}

/// Green for what the app has, amber for what it has with a catch, and
/// quiet for what it does not have yet.
fn state_tone(state: State) -> Tone {
    match state {
        State::Yes => Tone::Patina,
        State::Partial | State::Plugin => Tone::Warn,
        State::Planned | State::No => Tone::Neutral,
    }
}

/// A page's address as a link's words: without `https://` or a closing
/// slash, and cut short when long.
fn page_name(url: &str) -> String {
    let bare = url.strip_prefix("https://").unwrap_or(url);
    clip(bare.strip_suffix('/').unwrap_or(bare), 56)
}

/// Where to give money to the project, from its funding file: the first
/// link as a button, the others beside it. `None` when it lists none.
fn donate(app: &App) -> Option<Element<'_, Message>> {
    let mut links = app.funding();
    let first = links.next()?;
    let mut row = row![
        button(
            text(format!("Donate on {}", first.label))
                .size(13.5)
                .font(style::MEDIUM)
                .height(FILL)
                .align_y(Alignment::Center)
        )
        .height(34)
        .padding([0, 14])
        .style(style::secondary)
        .on_press(Message::Url(first.url.clone()))
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    let mut rest = links.peekable();
    if rest.peek().is_some() {
        row = row.push(faint("Also on").size(13));
        for l in rest {
            row = row.push(
                button(text(l.label.clone()).size(13.5))
                    .padding(0)
                    .style(style::link)
                    .on_press(Message::Url(l.url.clone())),
            );
        }
    }
    Some(panel(
        column![
            text(format!("Support {}", app.manifest.name))
                .size(15)
                .font(style::SEMIBOLD),
            muted("Donations go to the project, not to Rustyard.").size(13.5),
            row.wrap(),
        ]
        .spacing(10),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::advanced::{Layout, layout, renderer::Headless, widget};
    use iced::{Rectangle, Size};

    #[test]
    fn cached_search_filters_before_paging_and_clears_without_losing_hits() {
        let dir = std::env::temp_dir().join(format!("rustyard-search-page-{}", std::process::id()));
        let mut app = Rustyard::boot_in(Paths::under(dir)).0;
        let desktop = app.index.apps.iter().position(|a| a.manifest.gui).unwrap();
        let cli = app.index.apps.iter().position(|a| !a.manifest.gui).unwrap();
        app.query = "editor".into();
        *app.searched.borrow_mut() = Some(Searched {
            query: app.query.clone(),
            need: Vec::new(),
            include_unknown: false,
            index: Arc::downgrade(&app.index),
            hits: vec![(cli, None), (desktop, None)],
            unknown: needs::Unknown::default(),
            words_find: true,
        });
        app.search_filters.desktop = true;
        let (total, count, rows, _) = app.found(1);
        assert_eq!((total, count, rows.len()), (2, 1, 1));
        assert!(rows[0].0.manifest.gui);
        app.search_filters.desktop = false;
        let (_, count, rows, _) = app.found(1);
        assert_eq!(count, 2);
        assert!(!rows[0].0.manifest.gui);
    }

    /// Marks what is cached, so that a list still marked was not made again.
    fn listed_again(app: &Rustyard) -> bool {
        let mark = needs::Unknown {
            left_out: usize::MAX,
            listed: 0,
        };
        let again = app.browsed().1 != mark;
        app.browsed.borrow_mut().as_mut().unwrap().unknown = mark;
        again
    }

    #[test]
    fn a_category_page_is_listed_again_only_when_something_it_depends_on_changes() {
        let dir = std::env::temp_dir().join(format!("rustyard-browsed-test-{}", std::process::id()));
        let mut app = Rustyard::boot_in(Paths::under(dir)).0;
        app.index = Arc::new(crate::cli::tests::featured());
        assert!(listed_again(&app));
        assert!(!listed_again(&app), "kept between frames");
        app.shown += PAGE;
        app.query = "x".into();
        assert!(!listed_again(&app), "neither changes the list");

        app.sort = Sort::Name;
        assert!(listed_again(&app), "sort");
        app.category = Some("terminal".into());
        assert!(listed_again(&app), "category");
        app.desktop_only = !app.desktop_only;
        assert!(listed_again(&app), "desktop only");
        app.need.push("splits".into());
        assert!(listed_again(&app), "features");
        app.include_unknown = true;
        assert!(listed_again(&app), "unknown apps");
        assert!(!listed_again(&app));

        app.index = Arc::new((*app.index).clone());
        assert!(listed_again(&app), "another index");
        Arc::make_mut(&mut app.index).apps.clear();
        assert!(listed_again(&app), "the index changed in place");
        assert!(app.browsed().0.is_empty());
    }

    #[test]
    fn a_category_page_is_in_the_order_picked() {
        let dir = std::env::temp_dir().join(format!("rustyard-browsed-sort-{}", std::process::id()));
        let mut app = Rustyard::boot_in(Paths::under(dir)).0;
        app.sort = Sort::Popular;
        assert!(app.browsed().0.is_sorted_by_key(|a| std::cmp::Reverse(a.meta.stars)));
        app.sort = Sort::Recent;
        assert!(
            app.browsed()
                .0
                .is_sorted_by_key(|a| std::cmp::Reverse(&a.meta.released_at))
        );
        app.sort = Sort::Name;
        assert!(app.browsed().0.is_sorted_by_key(|a| a.manifest.name.to_lowercase()));
        assert_eq!(app.browsed().0.len(), app.index.apps.len());
    }

    #[test]
    fn star_counts_on_an_app_page_are_grouped_by_thousands() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(97_106), "97,106");
        assert_eq!(thousands(1_136_026), "1,136,026");
    }

    #[test]
    fn a_card_cuts_long_text_with_an_ellipsis() {
        assert_eq!(clip("ripgrep", 7), "ripgrep");
        assert_eq!(clip("for VS Code, Vim.", 10), "for VS Co…");
        assert_eq!(clip("for a b", 6), "for a…");
    }

    /// The app's own fonts, loaded as at its start.
    fn load_fonts() {
        let mut fonts = iced::advanced::graphics::text::font_system().write().unwrap();
        for font in style::FONTS {
            fonts.load_font(font.into());
        }
    }

    /// Checks that `s` is cut to the longest start that fits in `room`.
    fn assert_cut_to_fit(s: &str, room: f32) {
        let cut = fit_line(s, room);
        let start = cut.strip_suffix('…').expect("cut with an ellipsis");
        assert!(s.starts_with(start), "{cut}");
        assert!(heading_width(&cut) <= room, "{cut} is wider than {room}");
        let kept = start.chars().count();
        let longer = (kept + 2..).map(|n| clip(s, n)).find(|c| *c != cut).unwrap();
        assert!(heading_width(&longer) > room, "{longer} fits too");
    }

    /// A card's line at the size the window opens with.
    fn default_line() -> f32 {
        columns(page_width(chrome::settings().size.width)).1 - 44.0
    }

    /// Draws without a window, in the app's own fonts.
    fn software_renderer() -> iced::Renderer {
        load_fonts();
        let renderer = <iced::Renderer as Headless>::new(style::UI, 16.0.into(), Some("tiny-skia"));
        iced::futures::executor::block_on(renderer).expect("a software renderer")
    }

    /// Collects the texts of a widget and where each is drawn.
    struct Texts(Vec<(String, Rectangle)>);

    impl widget::Operation for Texts {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn widget::Operation)) {
            operate(self);
        }

        fn text(&mut self, _: Option<&widget::Id>, bounds: Rectangle, text: &str) {
            self.0.push((text.to_string(), bounds));
        }
    }

    /// Lays `element` out in at most `room`: its boxes and its texts.
    fn lay_out(
        mut element: Element<'_, Message>,
        room: Size,
        renderer: &iced::Renderer,
    ) -> (layout::Node, Vec<(String, Rectangle)>) {
        let mut tree = widget::Tree::new(&element);
        let limits = layout::Limits::new(Size::ZERO, room);
        let node = element.as_widget_mut().layout(&mut tree, renderer, &limits);
        let mut texts = Texts(Vec::new());
        element
            .as_widget_mut()
            .operate(&mut tree, Layout::new(&node), renderer, &mut texts);
        (node, texts.0)
    }

    #[test]
    fn a_result_row_shows_what_is_known_of_the_features_whole() {
        let dir = std::env::temp_dir().join(format!("rustyard-gui-row-test-{}", std::process::id()));
        let mut app = Rustyard::boot_in(Paths::under(dir)).0;
        app.index = Arc::new(crate::cli::tests::featured());
        let _ = app.update(Message::Query("terminal".into()));
        for f in ["splits", "vim-keybindings", "terminal-images"] {
            let _ = app.update(Message::Need(f.into()));
        }
        let rio = app.index.app("rio").unwrap();
        let note = app.coverage_note(rio).unwrap();
        assert!(note.ends_with("unknown"), "{note}");
        let renderer = software_renderer();
        let width = 560.0;
        let (_, texts) = lay_out(app.result_row(rio, None), Size::new(width, 400.0), &renderer);
        let (_, at) = texts.iter().find(|(t, _)| *t == note).expect("the note is drawn");
        let room = width - 8.0 - 96.0 - 14.0 - 64.0 - 14.0;
        assert!(
            at.x + at.width <= room,
            "the note ends at {}, past the {room} its column has",
            at.x + at.width
        );
        let needs = text_size(&note, 13.0, at.width);
        assert!(
            needs.width <= at.width + 0.5 && needs.height <= at.height + 0.5,
            "the note needs {needs:?} and has {at:?}"
        );
    }

    /// How much room `s` takes at `size`, wrapped at `width`.
    fn text_size(s: &str, size: f32, width: f32) -> Size {
        use iced::advanced::text::{Alignment, Paragraph, Renderer, Text};
        let p = <iced::Renderer as Renderer>::Paragraph::with_text(Text {
            content: s,
            bounds: Size::new(width, f32::INFINITY),
            size: size.into(),
            line_height: text::LineHeight::default(),
            font: style::UI,
            align_x: Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::default(),
            wrapping: text::Wrapping::Word,
        });
        Size::new(p.min_width(), p.min_bounds().height)
    }

    #[test]
    fn nearly_every_program_is_whole_on_its_card() {
        load_fonts();
        let line = default_line();
        let index = Index::parse(registry::bundled().as_bytes()).unwrap();
        let mut cut = Vec::new();
        let mut checked = 0;
        for app in &index.apps {
            let alts = &app.manifest.alternatives_to;
            let old: Vec<&str> = alts.iter().map(|a| index.incumbent_name(a.name())).collect();
            let Some(first) = old.first() else { continue };
            checked += 1;
            let shown = for_line(&old.join(", "), line);
            if !shown.starts_with(&format!("for {first}")) {
                cut.push(shown);
            }
        }
        assert!(checked > 100, "{checked}");
        assert!(
            cut.len() * 100 <= checked,
            "{} of {checked} are cut: {cut:#?}",
            cut.len()
        );
    }

    #[test]
    fn a_for_line_ends_in_a_full_stop_or_an_ellipsis() {
        load_fonts();
        let line = default_line();
        for whole in ["Vim", "pip, Poetry", "Quick Share", "Docker Desktop"] {
            assert_eq!(for_line(whole, line), format!("for {whole}."));
        }
        let shown = for_line("grep, The Silver Searcher, ack, GNU findutils", line);
        assert!(shown.starts_with("for grep, The") && shown.ends_with('…'), "{shown}");
    }

    /// Lays a card's lines out as they are drawn: nothing may leave the card,
    /// and every card's are as high.
    #[test]
    fn a_for_line_and_its_box_stay_on_the_card() {
        let renderer = software_renderer();
        let line = default_line();
        let index = Index::parse(registry::bundled().as_bytes()).unwrap();
        let mut heights = std::collections::BTreeSet::new();
        for name in index.incumbents.iter().map(|i| i.name.as_str()) {
            for rel in [Relation::Direct, Relation::Partial] {
                let (rows, texts) = lay_out(for_rows(name, rel, line), Size::new(1000.0, 100.0), &renderer);
                let (shown, size) = (&texts[0].0, rows.size());
                assert!(size.width <= line, "{shown} is {} wide on {line}", size.width);
                heights.insert(size.height.to_bits());
            }
        }
        assert_eq!(heights.len(), 1);
    }

    #[test]
    fn a_line_of_wide_letters_is_cut_to_its_room() {
        load_fonts();
        for room in [156.0, 191.0, 216.0] {
            assert_cut_to_fit("for Midnight Commander, WWWW MMMM.", room);
            assert_cut_to_fit("for WWWWWWWWWWWWWWWWWWWWWWWW.", room);
        }
    }

    #[test]
    fn a_name_with_letters_outside_ascii_is_cut_between_letters() {
        load_fonts();
        assert_cut_to_fit("for Überschriftenprüfgerät, Ærlig Østers.", 191.0);
    }

    #[test]
    fn a_line_with_almost_no_room_is_only_an_ellipsis() {
        load_fonts();
        for room in [-5.0, 0.0, 1.0] {
            assert_eq!(fit_line("for Vim.", room), "…");
        }
        assert_eq!(fit_line("", 0.0), "");
    }

    /// Descriptions of every kind: short, long, in other writing systems,
    /// with letters made of several characters, and not made of words.
    const DESCRIPTIONS: [&str; 10] = [
        "",
        "A fast grep.",
        "A fast, GPU-based terminal emulator with tabs, splits and images that follows the theme of your system, \
         keeps every session alive and lets you script each part of it.",
        "First line.\nSecond line.\r\n\r\n  The third one\tis long enough that it must be cut on a card, \
         wherever the lines before it end and however wide the window is.",
        "一个快速、可靠、跨平台的终端模拟器，支持标签页、分屏和图像显示，可以用脚本完全自定义您的工作流程，\
         让每一天的工作都更加轻松愉快，并且完全开源，欢迎大家参与改进。",
        "محاكي طرفية سريع وموثوق يعمل على جميع الأنظمة ويدعم علامات التبويب وتقسيم الشاشة وعرض الصور، \
         ويمكنك تخصيص كل جزء منه بالبرمجة النصية ليناسب طريقة عملك اليومية.",
        "एक तेज़ और भरोसेमंद टर्मिनल एमुलेटर जो सभी प्लेटफ़ॉर्म पर चलता है, टैब, विभाजन और चित्रों का समर्थन करता है \
         और जिसे आप स्क्रिप्ट से पूरी तरह अपने काम के अनुसार बदल सकते हैं।",
        "Re\u{301}sume\u{301}s a\u{300} la carte, pre\u{301}pare\u{301}s a\u{300} l'e\u{301}cran : cre\u{301}ez, \
         triez et pre\u{301}sentez vos donne\u{301}es pre\u{301}fe\u{301}re\u{301}es a\u{300} toute l'e\u{301}quipe \
         de\u{301}veloppement, me\u{302}me de\u{301}connecte\u{301}.",
        "👩‍👩‍👧‍👦👨🏽‍💻🏳️‍🌈🇳🇴👩‍👩‍👧‍👦👨🏽‍💻🏳️‍🌈🇳🇴👩‍👩‍👧‍👦👨🏽‍💻🏳️‍🌈🇳🇴👩‍👩‍👧‍👦👨🏽‍💻🏳️‍🌈🇳🇴👩‍👩‍👧‍👦👨🏽‍💻🏳️‍🌈🇳🇴\
         👩‍👩‍👧‍👦👨🏽‍💻🏳️‍🌈🇳🇴👩‍👩‍👧‍👦👨🏽‍💻🏳️‍🌈🇳🇴👩‍👩‍👧‍👦👨🏽‍💻🏳️‍🌈🇳🇴👩‍👩‍👧‍👦👨🏽‍💻🏳️‍🌈🇳🇴👩‍👩‍👧‍👦👨🏽‍💻🏳️‍🌈🇳🇴",
        "Pneumonoultramicroscopicsilicovolcanoconiosispneumonoultramicroscopicsilicovolcanoconiosis\
         pneumonoultramicroscopicsilicovolcanoconiosis",
    ];

    /// How many lines `s` takes when drawn `width` wide, and how wide the
    /// widest is.
    fn lines(s: &str, size: f32, line_height: text::LineHeight, width: f32) -> (f32, f32) {
        use iced::advanced::text::{Alignment, Paragraph, Renderer, Text};
        let drawn = <iced::Renderer as Renderer>::Paragraph::with_text(Text {
            content: s,
            bounds: Size::new(width, f32::INFINITY),
            size: size.into(),
            line_height,
            font: style::UI,
            align_x: Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::default(),
            wrapping: text::Wrapping::WordOrGlyph,
        });
        let all = drawn.min_bounds();
        ((all.height / line_height.to_absolute(size.into()).0).round(), all.width)
    }

    /// Whether `at` is between two letters of `s`, not inside one that is
    /// made of several characters.
    fn between_letters(s: &str, at: usize) -> bool {
        let (before, after) = s.split_at(at);
        let joins = |c: char| {
            matches!(c, '\u{300}'..='\u{36f}' | '\u{64b}'..='\u{65f}' | '\u{93a}'..='\u{93c}' | '\u{93e}'..='\u{94f}'
                | '\u{200d}' | '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}')
        };
        // Two of these make a flag.
        let flag = |c: &char| matches!(c, '\u{1f1e6}'..='\u{1f1ff}');
        let half_a_flag = before.chars().rev().take_while(flag).count() % 2 == 1;
        !after.starts_with(joins) && !before.ends_with('\u{200d}') && !half_a_flag
    }

    /// Checks that `shown` is all of `s` if `room` holds it, and otherwise a
    /// start of it and an ellipsis, on as many whole lines as there are.
    fn assert_whole_lines(s: &str, shown: &str, size: f32, line_height: text::LineHeight, room: Size) {
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        let fit = (room.height / line_height.to_absolute(size.into()).0 + 0.01).floor();
        if lines(&s, size, line_height, room.width).0 <= fit {
            assert_eq!(shown, s, "cut in {room:?}, which holds it");
            return;
        }
        if fit < 1.0 {
            assert_eq!(shown, "", "no line fits in {room:?}");
            return;
        }
        let (used, widest) = lines(shown, size, line_height, room.width);
        assert!(used <= fit, "{used} lines in {room:?}, which holds {fit}: {shown}");
        assert!(widest <= room.width, "{shown} is {widest} wide in {room:?}");
        let start = shown.strip_suffix('…');
        let start = start.unwrap_or_else(|| panic!("cut without an ellipsis in {room:?}: {shown}"));
        assert!(s.starts_with(start) && start.len() < s.len(), "{shown}");
        assert!(
            !start.ends_with(char::is_whitespace),
            "a space before the ellipsis: {shown}"
        );
        assert!(between_letters(&s, start.len()), "cut inside a letter: {shown}");
        assert_eq!(used, fit, "more fits in {room:?}: {shown}");
    }

    /// The registry's apps, and one with each of [`DESCRIPTIONS`].
    fn described() -> Index {
        let mut index = Index::parse(registry::bundled().as_bytes()).unwrap();
        for s in DESCRIPTIONS {
            let mut app = index.apps[0].clone();
            app.manifest.description = Some(s.to_string());
            index.apps.push(app);
        }
        index
    }

    /// A card's width in the smallest window, the one Rustyard opens and a
    /// wide one.
    fn card_widths() -> [f32; 3] {
        let window = chrome::settings();
        [window.min_size.unwrap().width, window.size.width, 1920.0].map(|w| columns(page_width(w)).1)
    }

    /// The rows of `app`'s card, with a blank logo and nothing in the last.
    fn body_of<'a>(index: &Index, app: &'a App, width: f32) -> Element<'a, Message> {
        let alts = &app.manifest.alternatives_to;
        let old: Vec<&str> = alts.iter().map(|a| index.incumbent_name(a.name())).collect();
        let logo = Space::new().width(46).height(46).into();
        let meta = row![Space::new().width(FILL)];
        card_body(
            app,
            &old.join(", "),
            app.manifest.overall_relation(),
            width,
            logo,
            meta,
            Vec::new(),
        )
    }

    #[test]
    fn a_card_shows_whole_lines_of_its_description() {
        let renderer = software_renderer();
        let index = described();
        let (size, line_height) = (14.5, text::LineHeight::default());
        for width in card_widths() {
            for app in &index.apps {
                let body = body_of(&index, app, width);
                let (card, texts) = lay_out(body, Size::new(width, CARD_HEIGHT), &renderer);
                let column = &card.children()[0];
                let [_, _, about, _, meta] = column.children() else {
                    panic!("a card has five rows");
                };
                let bottom = column.bounds().y + meta.bounds().y + meta.bounds().height;
                assert!((bottom - (CARD_HEIGHT - 18.0)).abs() < 0.01, "{}: {bottom}", app.id());
                assert_eq!(meta.size().height, 30.0);

                let room = Size::new(width - 44.0, about.size().height);
                let (shown, drawn) = texts.last().unwrap();
                let high = lines(shown, size, line_height, room.width).0 * 14.5 * 1.3;
                assert!(
                    drawn.height <= room.height && (drawn.height - high).abs() < 0.01,
                    "{}: {high} of text is drawn {} high in {}: {shown}",
                    app.id(),
                    drawn.height,
                    room.height
                );
                assert_whole_lines(app.description(), shown, size, line_height, room);
            }
        }
    }

    #[test]
    fn as_many_cards_as_fit_fill_the_page() {
        for window in 560..2000 {
            let page = page_width(window as f32);
            let (cols, width) = columns(page);
            let used = width * cols as f32 + GAP * (cols - 1) as f32;
            assert!((used - page).abs() < 0.01, "{cols} cards take {used} of {page}");
            assert!(cols == 1 || width >= CARD_MIN, "{cols} cards are {width} wide");
            let one_more = CARD_MIN * (cols + 1) as f32 + GAP * cols as f32;
            assert!(cols == 3 || one_more > page, "{} cards fit in {page}", cols + 1);
        }
    }

    #[test]
    fn a_card_names_the_first_program_whole_and_how_closely_it_replaces_it() {
        let renderer = software_renderer();
        let index = described();
        let width = columns(page_width(chrome::settings().size.width)).1;
        let mut checked = 0;
        for app in &index.apps {
            let alts = &app.manifest.alternatives_to;
            let Some(first) = alts.first().map(|a| index.incumbent_name(a.name())) else {
                continue;
            };
            let lead = format!("for {first}");
            let end = if alts.len() > 1 { "…" } else { "." };
            if heading_width(&format!("{lead}{end}")) * FOR_SIZE / HEADING_SIZE > width - 44.0 {
                continue;
            }
            checked += 1;
            let (_, texts) = lay_out(body_of(&index, app, width), Size::new(width, CARD_HEIGHT), &renderer);
            let says = |what: &dyn Fn(&str) -> bool| texts.iter().any(|(t, _)| what(t));
            assert!(says(&|t| t.starts_with(&lead)), "{first} is cut: {texts:?}");
            let fit = app.manifest.overall_relation().label();
            assert!(says(&|t| t == fit), "no {fit}: {texts:?}");
        }
        assert!(checked > 100, "{checked}");
    }

    #[test]
    fn a_name_on_a_compact_card_is_whole_or_ends_in_an_ellipsis() {
        let renderer = software_renderer();
        for width in card_widths() {
            let room = width - 32.0 - 56.0 - 14.0;
            for name in ["Clash Verge Rev", "Zed", "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWW"] {
                let (_, texts) = lay_out(shop_name(name), Size::new(room, 1000.0), &renderer);
                let (shown, drawn) = &texts[0];
                assert!(drawn.width <= room + 0.01, "{shown} is {} wide on {room}", drawn.width);
                assert!(shown == name || shown.ends_with('…'), "{shown}");
            }
        }
        let (_, texts) = lay_out(shop_name("Clash Verge Rev"), Size::new(181.0, 1000.0), &renderer);
        assert_eq!(texts[0].0, "Clash Verge Rev");
    }

    #[test]
    fn a_compact_card_shows_two_whole_lines_of_its_description() {
        let renderer = software_renderer();
        let index = described();
        let (size, line_height) = (13.0, text::LineHeight::Relative(1.35));
        for width in card_widths() {
            // Less its padding, the logo and the space after that.
            let room = Size::new(width - 32.0 - 56.0 - 14.0, 36.0);
            for app in &index.apps {
                let (about, texts) = lay_out(shop_about(app), Size::new(room.width, 1000.0), &renderer);
                assert_eq!(about.size().height, room.height);
                let (shown, drawn) = &texts[0];
                let high = lines(shown, size, line_height, room.width).0 * 13.0 * 1.35;
                assert!(
                    (drawn.height - high).abs() < 0.01,
                    "{}: {high} of text is drawn {} high: {shown}",
                    app.id(),
                    drawn.height
                );
                assert_whole_lines(app.description(), shown, size, line_height, room);
            }
        }
    }

    #[test]
    fn a_description_fills_a_box_of_any_height_with_whole_lines() {
        load_fonts();
        let line_height = text::LineHeight::default();
        for s in DESCRIPTIONS {
            for width in [120.0, 219.0, 271.0, 335.0] {
                for height in [0.0, 10.0, 18.8, 18.9, 37.6, 37.8, 43.8, 56.5, 70.0, 95.0] {
                    let room = Size::new(width, height);
                    assert_whole_lines(s, &fit_lines(s, 14.5, line_height, room), 14.5, line_height, room);
                }
            }
        }
    }

    #[test]
    fn a_description_that_just_fits_has_no_ellipsis() {
        load_fonts();
        let line_height = text::LineHeight::default();
        let line = 14.5 * 1.3;
        for s in ["A fast grep.", "Überschriften für alle."] {
            let (_, width) = lines(s, 14.5, line_height, f32::INFINITY);
            let fit = |width: f32, height: f32| fit_lines(s, 14.5, line_height, Size::new(width, height));
            assert_eq!(fit(width, line), s);
            assert!(fit(width - 1.0, line).ends_with('…'));
            assert_eq!(fit(width - 1.0, 2.0 * line), s);
            assert_eq!(fit(width, line - 1.0), "");
        }
    }

    #[test]
    fn a_description_is_cut_however_little_room_there_is() {
        load_fonts();
        let line_height = text::LineHeight::default();
        for s in DESCRIPTIONS {
            for width in [-5.0, 0.0, 1.0] {
                let shown = fit_lines(s, 14.5, line_height, Size::new(width, 40.0));
                assert!(lines(&shown, 14.5, line_height, width).0 <= 2.0, "{shown}");
                assert_eq!(shown.ends_with('…'), !s.is_empty(), "{shown}");
            }
            for height in [-5.0, 0.0, 1.0] {
                assert_eq!(fit_lines(s, 14.5, line_height, Size::new(271.0, height)), "");
            }
        }
    }

    #[test]
    fn a_click_on_the_description_presses_the_card() {
        use iced::advanced::{Shell, clipboard};
        use iced::mouse::{Button, Cursor, Event::*};
        let renderer = software_renderer();
        let index = described();
        let app = &index.apps[0];
        let width = card_widths()[1];
        let mut card: Element<'_, Message> = button(body_of(&index, app, width))
            .width(width)
            .height(CARD_HEIGHT)
            .padding(0)
            .on_press(Message::Dismiss)
            .into();
        let room = Size::new(width, CARD_HEIGHT);
        let (_, texts) = lay_out(
            container(body_of(&index, app, width)).height(CARD_HEIGHT).into(),
            room,
            &renderer,
        );
        let cursor = Cursor::Available(texts.last().unwrap().1.center());

        let mut tree = widget::Tree::new(&card);
        let limits = layout::Limits::new(Size::ZERO, room);
        let node = card.as_widget_mut().layout(&mut tree, &renderer, &limits);
        let mut messages = Vec::new();
        for event in [ButtonPressed(Button::Left), ButtonReleased(Button::Left)] {
            card.as_widget_mut().update(
                &mut tree,
                &iced::Event::Mouse(event),
                Layout::new(&node),
                cursor,
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut messages),
                &Rectangle::with_size(room),
            );
        }
        assert!(matches!(messages[..], [Message::Dismiss]), "{messages:?}");
    }

    fn opened(name: &str) -> Rustyard {
        let dir = std::env::temp_dir().join(format!("rustyard-gui-{name}-{}", std::process::id()));
        Rustyard::boot_in(Paths::under(dir)).0
    }

    /// The texts of `id`'s page, from the top.
    fn page_of(app: &Rustyard, id: &str, renderer: &iced::Renderer) -> Vec<(String, Rectangle)> {
        lay_out(app.detail_view(id), Size::new(1000.0, 10_000.0), renderer).1
    }

    fn top_of(texts: &[(String, Rectangle)], what: &str) -> f32 {
        let found = texts.iter().find(|(t, _)| t == what);
        found.unwrap_or_else(|| panic!("no {what}: {texts:?}")).1.y
    }

    /// ripgrep, with `alternatives` as what it replaces.
    fn replacing(app: &mut Rustyard, alternatives: Vec<Alternative>) {
        let index = Arc::make_mut(&mut app.index);
        let app = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        app.manifest.alternatives_to = alternatives;
    }

    fn alternative(name: &str, relation: Relation, notes: Option<&str>) -> Alternative {
        Alternative::Detailed {
            name: name.into(),
            relation,
            notes: notes.map(Into::into),
            compared_on: None,
            checked: None,
        }
    }

    #[test]
    fn a_page_for_one_program_says_how_close_it_is_once_above_the_statistics() {
        let renderer = software_renderer();
        let mut app = opened("one-program");
        for (relation, notes, says) in [
            (
                Relation::Direct,
                Some("Reads your grep habits."),
                "Reads your grep habits.",
            ),
            (
                Relation::Direct,
                None,
                "Same job, same way of working: what you know carries over.",
            ),
            (
                Relation::Partial,
                None,
                "Covers much of what Oldgrep does, but works differently.",
            ),
        ] {
            replacing(&mut app, vec![alternative("Oldgrep", relation, notes)]);
            assert!(app.callout(app.index.app("ripgrep").unwrap()).is_none());
            let texts = page_of(&app, "ripgrep", &renderer);
            for what in ["Oldgrep", relation.label(), says] {
                assert_eq!(texts.iter().filter(|(t, _)| t == what).count(), 1, "{what}: {texts:?}");
                assert!(top_of(&texts, what) < top_of(&texts, "on GitHub"), "{what} is too low");
            }
        }
    }

    #[test]
    fn a_page_for_several_programs_keeps_its_callout() {
        let renderer = software_renderer();
        let mut app = opened("several-programs");
        let two = ["Oldgrep", "Otherfind"].map(|n| alternative(n, Relation::Direct, None));
        replacing(&mut app, two.to_vec());
        assert!(app.callout(app.index.app("ripgrep").unwrap()).is_some());
        let texts = page_of(&app, "ripgrep", &renderer);
        assert!(top_of(&texts, "Replaces") > top_of(&texts, "on GitHub"));
    }

    #[test]
    fn a_new_project_is_marked_before_its_install_button() {
        let renderer = software_renderer();
        let mut app = opened("new-project");
        for new in [false, true] {
            let index = Arc::make_mut(&mut app.index);
            let ripgrep = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
            ripgrep.meta.new_project = new;
            let texts = page_of(&app, "ripgrep", &renderer);
            assert_eq!(texts.iter().any(|(t, _)| t == "New project"), new);
            if new {
                assert!(top_of(&texts, "New project") < top_of(&texts, "Install"));
            }
        }
    }

    #[test]
    fn vulnerable_dependencies_show_on_the_apps_page_and_not_on_its_card() {
        let renderer = software_renderer();
        let mut app = opened("advisories");
        let index = Arc::make_mut(&mut app.index);
        let ripgrep = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        ripgrep.meta.advisories = vec![registry::Advisory {
            id: "RUSTSEC-2023-0071".into(),
            krate: "rsa".into(),
            version: "0.9.10".into(),
        }];
        let mark = |texts: &[(String, Rectangle)]| texts.iter().any(|(t, _)| t == "Vulnerable dependencies");
        assert!(mark(&page_of(&app, "ripgrep", &renderer)));
        let ripgrep = app.index.app("ripgrep").unwrap();
        let (_, card) = lay_out(app.card(ripgrep, None, 315.0), Size::new(315.0, 1000.0), &renderer);
        assert!(card.iter().any(|(t, _)| t == "ripgrep"), "{card:?}");
        assert!(!mark(&card), "{card:?}");
    }

    #[test]
    fn a_card_shows_its_category_and_never_its_share_of_rust() {
        let mut app = Index::parse(registry::bundled().as_bytes()).unwrap().apps[0].clone();
        for (category, ink) in [
            (Some("data"), Ink::Rust),
            (Some("terminal"), Ink::Char),
            (Some("games"), Ink::Orange),
            (None, Ink::Orange),
        ] {
            app.manifest.category = category.map(Into::into);
            for percent in [3, 100] {
                app.meta.rust_percent = percent;
                assert_eq!(card_art(&app).look(), (ink, CARD_ART), "{category:?} at {percent}%");
            }
        }
    }

    #[test]
    fn an_app_gets_the_same_art_every_time() {
        assert_eq!(seed("ripgrep"), seed("ripgrep"));
        assert_ne!(seed("ripgrep"), seed("bat"));
    }

    fn claim(feature: &str, state: State) -> Claim {
        Claim {
            feature: feature.into(),
            state,
            source: rustyard_core::features::Source::Extracted,
            evidence: "https://github.com/owner/app/blob/main/README.md".into(),
            quote: Some("Open as many tabs as you like.".into()),
            checked: None,
            note: None,
            os: Vec::new(),
        }
    }

    #[test]
    fn an_app_page_lists_each_feature_in_the_projects_words() {
        let renderer = software_renderer();
        let mut index = Index::parse(registry::bundled().as_bytes()).unwrap();
        index.features.push(rustyard_core::features::Feature {
            id: "tabs".into(),
            name: "Tabs".into(),
            aliases: Vec::new(),
            applies_to: Vec::new(),
            description: None,
            renamed_from: Vec::new(),
        });
        let mut app = index.apps[0].clone();
        app.meta.features.clear();
        assert!(features(&index, &app).is_none(), "nothing known shows nothing");

        app.meta.features = vec![claim("tabs", State::Yes), claim("splits", State::Planned)];
        app.meta.features[1].os = vec![Os::Linux];
        let (_, texts) = lay_out(features(&index, &app).unwrap(), Size::new(640.0, 2000.0), &renderer);
        let texts: Vec<&str> = texts.iter().map(|(t, _)| t.as_str()).collect();
        let row = [
            "\u{201c}Open as many tabs as you like.\u{201d}",
            "From the project's pages, not checked",
            "github.com/owner/app/blob/main/README.md",
        ];
        assert_eq!(texts[..4], ["Features", "Tabs", "Yes", row[0]]);
        assert_eq!(texts[4..6], row[1..]);
        assert_eq!(texts[6..9], ["splits", "Planned", "Linux only"]);
        assert_eq!(texts[9..], row);
    }

    #[test]
    fn a_feature_has_a_colour_only_when_the_app_has_it() {
        assert!(matches!(state_tone(State::Yes), Tone::Patina));
        assert!(matches!(state_tone(State::Plugin), Tone::Warn));
        assert!(matches!(state_tone(State::No), Tone::Neutral));
    }

    #[test]
    fn an_evidence_link_reads_as_its_address() {
        assert_eq!(page_name("https://wezterm.org/"), "wezterm.org");
        assert_eq!(
            page_name("https://github.com/owner/app/blob/main/docs/a-very-long-page-name-about-features.md"),
            "github.com/owner/app/blob/main/docs/a-very-long-page-na…"
        );
    }
}
