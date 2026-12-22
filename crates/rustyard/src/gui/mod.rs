//! All work that touches the network or disk runs on a short-lived thread; the UI never blocks.

mod actions;
mod alternatives;
mod apps;
mod chrome;
mod dates;
mod dialog;
mod icons;
mod library;
mod needs;
mod onboard;
mod own;
mod pixels;
mod progress;
mod settings;
#[cfg(windows)]
pub mod setup;
mod sidebar;
mod smooth;
mod style;
mod takeover;

use iced::widget::{
    Column, Space, button, checkbox, column, container, image as img, mouse_area, opaque, rich_text, row, scrollable,
    span, stack, text, text_input, tooltip,
};
use iced::{Alignment, Element, Length, Task, Theme, mouse, theme::Mode};
use progress::{Run, Step};
use rustyard_core::config::{Config, ThemeChoice};
use rustyard_core::install::{self, Action, Host, Plan, Progress};
use rustyard_core::manifest::{Kind, Relation};
use rustyard_core::paths::Paths;
use rustyard_core::pkgmgr::{Manager, Task as Job};
use rustyard_core::platform::Os;
use rustyard_core::receipts::{self, Method, Receipt, Verification};
use rustyard_core::registry::{self, App, Index};
use rustyard_core::replace::{self, Mode as NameMode};
use rustyard_core::start_menu::{self, Own};
use rustyard_core::{oxidize, pathenv, search, self_install, self_update, version};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use style::Tone;
use takeover::{Choice, Choices};

const FILL: Length = Length::Fill;
const SIDEBAR: f32 = 224.0;
/// The website's widest column, 1200 px less its margins.
const PAGE_WIDTH: f32 = 1136.0;
const PAGE_MARGIN: f32 = 36.0;
const VERSION: &str = env!("CARGO_PKG_VERSION");
const SEARCH: &str = "search";
const PAGE_SCROLL: &str = "page";

/// How wide the content column is in a window `width` wide.
fn page_width(width: f32) -> f32 {
    (width - (SIDEBAR + 1.0) - 2.0 * PAGE_MARGIN).min(PAGE_WIDTH)
}

/// Back to the top of the page, as a new page opens.
fn to_top() -> Task<Message> {
    iced::widget::operation::snap_to(
        iced::widget::Id::new(PAGE_SCROLL),
        iced::widget::operation::RelativeOffset::START,
    )
}

fn shortcut(event: iced::keyboard::Event) -> Option<Message> {
    use iced::keyboard::{Event, Key};
    let Event::KeyPressed { key, modifiers, .. } = event else {
        return None;
    };
    match key.as_ref() {
        Key::Character("/") if !modifiers.command() => Some(Message::FocusSearch),
        Key::Character("f" | "k") if modifiers.command() => Some(Message::FocusSearch),
        _ => None,
    }
}

pub fn run() -> Result<(), String> {
    style::FONTS
        .into_iter()
        .fold(
            iced::application(Rustyard::boot, Rustyard::update, Rustyard::view),
            |app, font| app.font(font),
        )
        .title(|_: &Rustyard| "Rustyard".to_string())
        .default_font(style::UI)
        .theme(Rustyard::window_theme)
        .subscription(Rustyard::subscription)
        .window(chrome::settings())
        .run()
        .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Discover,
    /// Every app, or those of the category picked.
    Browse,
    Oxidize,
    /// What Rustyard installed, with the updates waiting on top.
    Apps,
    Settings,
    /// How to port your own tool to Rust and list it here.
    Port,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Intent {
    /// Next to whatever is already here.
    Copy,
    /// And let it take over the old program's name.
    Replace,
    Update,
}

#[derive(Debug, Clone)]
enum Dialog {
    Install {
        plans: Vec<Plan>,
        update: bool,
        /// Put Rustyard's program folder on PATH after installing.
        add_path: bool,
        /// What each app does with the old names; `None` leaves them alone.
        choices: Option<Choices>,
        /// What stops replaced names from working in some terminals.
        blocked: Option<String>,
    },
    /// An installed app takes over old names: one row.
    Replace {
        choices: Choices,
        blocked: Option<String>,
    },
    Uninstall(Box<Receipt>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnUpdate {
    Idle,
    Running,
    /// The new version is in place and opens at the next start.
    Done,
}

#[derive(Debug, Clone)]
struct Found {
    incumbent: String,
    path: String,
    commands: Vec<String>,
    alternatives: Vec<(String, Relation, Option<String>)>,
    /// Alternatives only partly written in Rust: named, never suggested.
    partial: Vec<String>,
}

/// Discover's results for `query` and the features asked for against
/// `index`, as positions in its app list, so a frame does not search again.
struct Searched {
    query: String,
    need: Vec<String>,
    include_unknown: bool,
    index: std::sync::Weak<Index>,
    hits: Vec<(usize, Replaces)>,
    unknown: needs::Unknown,
    /// Whether the words alone find any app, asked only when the features
    /// leave none.
    words_find: bool,
}

/// The features offered as filters for a category, or for all apps, kept
/// between frames.
struct Offered {
    text: String,
    category: Option<String>,
    index: std::sync::Weak<Index>,
    /// Each feature's id, with how many of the apps are known to have it.
    features: Vec<(String, usize)>,
}

/// The apps a category page lists, as positions in `index`'s app list, for
/// everything the list depends on, kept between frames.
struct Browsed {
    index: std::sync::Weak<Index>,
    category: Option<String>,
    desktop_only: bool,
    sort: Sort,
    need: Vec<String>,
    include_unknown: bool,
    apps: Vec<usize>,
    unknown: needs::Unknown,
}

/// The program a search hit replaces, and how closely.
type Replaces = Option<(String, Relation)>;

#[derive(Debug, Clone)]
enum Message {
    Onboard(onboard::Act),
    Sort(Sort),
    DesktopOnly(bool),
    FilterSearch(SearchFilters),
    ToggleCategories,
    /// Show the featured app at this place, or the next one when `None`.
    Feature(Option<usize>),
    More,
    Resized(f32),
    AutoUpdate(String, bool),
    AutoPlans(Vec<Result<Plan, String>>),
    Nav(Page),
    Query(String),
    FocusSearch,
    FilterInstalled(String),
    /// Show only one category on Discover, or all of them.
    Category(Option<String>),
    /// Require this feature, by id, in the list shown, or stop requiring it.
    Need(String),
    ClearNeeds,
    /// Also list apps no claim speaks of for a feature required.
    IncludeUnknown(bool),
    /// Open the Features menu, or close it.
    ToggleFeatures,
    /// The words typed to find a feature in the menu.
    FindFeature(String),
    Open(String),
    Back,
    ToggleTech,
    Planned(String, Result<Plan, String>),
    Install(Vec<String>, Intent),
    PlansReady(Vec<Result<Plan, String>>, Intent, Option<String>),
    ReplaceReady(String, Option<String>),
    /// What one app in the Replace dialog does with the old names.
    Choose(usize, Choice),
    Confirm,
    Cancel,
    /// How far one app of a run has got: the run, the app's place in it.
    Step(u64, usize, Step),
    /// A frame, for the bars that only say something is happening.
    Tick(std::time::Instant),
    /// Close the progress window; the work goes on.
    HideRun,
    /// Close the progress window once everything is done.
    CloseRun,
    /// A run has finished: whether it updated, each install, and what went
    /// wrong besides (the PATH, old names).
    Done {
        run: u64,
        update: bool,
        installs: Vec<(String, Result<Receipt, String>)>,
        notes: Vec<String>,
    },
    Restore(String),
    Renamed(String, Result<String, String>),
    Copy(String),
    SetAddPath(bool),
    AskUninstall(String),
    Uninstalled(String, Result<String, String>),
    Launch(String),
    Url(String),
    Sync,
    /// Sync now and again every hour for as long as the window is open.
    Recheck,
    Synced(Result<Option<Index>, String>),
    Scan,
    Scanned(Vec<Found>),
    Pick(String, bool),
    SetTheme(ThemeChoice),
    UsePackageManagers(bool),
    /// Install new apps with this manager, or download them directly.
    InstallWith(Option<Manager>),
    /// Put Rustyard in the Start menu, or take it out.
    StartMenu(bool),
    /// “Not now” to the offer on Discover.
    SkipStartMenu,
    StarRustyard,
    SkipStar,
    /// Install this copy for the user, in place of the Start menu offer.
    InstallSelf,
    SelfInstalled(Result<PathBuf, String>),
    UpdateSelf,
    /// What the update of Rustyard is doing; `None` as time passes.
    OwnProgress(Option<install::Progress>),
    SelfUpdated(Result<String, String>),
    /// What Homebrew can install now, for a copy it put here.
    HomebrewOffer(Option<self_update::Release>),
    ToggleOwnLog,
    Restart,
    StartMenuDone(Result<Own, String>),
    AddPath,
    PathAdded(Result<String, String>),
    SystemTheme(Mode),
    Dismiss,
    Window(chrome::Op),
    /// Logos by URL.
    Icons(Vec<(String, img::Handle)>),
    /// How far an install (or, for [`self_update::ID`], Rustyard's own
    /// update) has come.
    Progress(String, Progress),
}

impl From<chrome::Op> for Message {
    fn from(op: chrome::Op) -> Self {
        Message::Window(op)
    }
}

struct Rustyard {
    paths: Paths,
    config: Config,
    host: Host,
    /// Shared with the worker threads (logos, sync, scan) instead of copied.
    index: Arc<Index>,
    receipts: Vec<Receipt>,
    page: Page,
    detail: Option<String>,
    query: String,
    searched: std::cell::RefCell<Option<Searched>>,
    offered: std::cell::RefCell<Option<Offered>>,
    browsed: std::cell::RefCell<Option<Browsed>>,
    installed_query: String,
    /// The category Discover shows, or all.
    category: Option<String>,
    /// Whether the system is in dark mode, once it has said.
    system_dark: Option<bool>,
    /// Applications with an operation in flight, and what it is.
    busy: HashMap<String, &'static str>,
    /// The latest progress of the operations in `busy`.
    progress: HashMap<String, Progress>,
    plans: HashMap<String, Result<Plan, String>>,
    dialog: Option<Dialog>,
    show_tech: bool,
    notice: Option<(String, bool)>,
    syncing: bool,
    /// Automatic updates were started for the index in use. Until it changes
    /// or the user asks, an hourly check does not repeat them or what they say.
    auto_updated: bool,
    sync_status: String,
    found: Option<Vec<Found>>,
    picked: BTreeSet<String>,
    path_status: Option<String>,
    /// Rustyard's own Start menu entry; `None` where there is no Start menu.
    start_menu: Option<Own>,
    own_update: OwnUpdate,
    /// The latest update of Rustyard by itself, while it runs and after.
    own_run: Option<own::OwnRun>,
    exe: Option<PathBuf>,
    /// What updates this copy when something else put it here. Looked up
    /// once: it reads the disk.
    managed: Option<self_update::Managed>,
    /// [`Message::HomebrewOffer`]'s answer since the last registry check.
    homebrew_offer: Option<self_update::Release>,
    /// This copy runs from elsewhere (a download, Temp) on Windows and can
    /// install itself.
    installable: bool,
    /// Logos by URL, shared by the apps that use the same one. `None` while
    /// loading or when it could not be loaded, so neither asks again.
    icons: HashMap<String, Option<img::Handle>>,
    /// Updates available for installed apps, recomputed when the index or
    /// receipts change rather than on every frame.
    pending: Vec<install::Update>,
    /// How many Discover results are laid out; the rest wait behind “Show more”.
    shown: usize,
    /// Window width, so card grids drop columns instead of squashing.
    width: f32,
    /// The installs in progress, or just finished, that the user started.
    run: Option<Run>,
    /// Numbers runs, so a late message from an earlier one is not misread.
    runs: u64,
    /// The latest frame while a bar is moving.
    now: std::time::Instant,
    /// The first app Rustyard installed, while the ask to star Rustyard is open.
    star_offer: Option<String>,
    /// Frames counted until the second, which means the first was presented.
    frames: u8,
    /// The Oxidize walkthrough, while it is open.
    walk: Option<onboard::Walk>,
    sort: Sort,
    desktop_only: bool,
    /// Ids of the features every app listed must be known to have.
    need: Vec<String>,
    include_unknown: bool,
    features_open: bool,
    /// What was typed in the Features menu to find one.
    feature_find: String,
    search_filters: SearchFilters,
    categories_open: bool,
    featured: usize,
}

#[derive(Debug, Clone, Copy, Default)]
struct SearchFilters {
    desktop: bool,
    current_os: bool,
}

impl Rustyard {
    fn available_here(&self, app: &App) -> bool {
        app.supports(self.host.platform.os) || matches!(self.plans.get(app.id()), Some(Ok(_)))
    }

    fn matches_search_filters(&self, app: &App) -> bool {
        (!self.search_filters.desktop || app.manifest.gui)
            && (!self.search_filters.current_os || self.available_here(app))
    }
}

/// How a category page orders its apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Sort {
    #[default]
    Popular,
    Recent,
    Name,
}

/// A program found here that lists an app, how the app relates to it, and
/// the note on that, if any.
type Listed<'a> = (&'a Found, Relation, Option<&'a str>);

/// The programs of `listing` that the app stands in for, and how it relates
/// to them: those whose names it would take over or, when none has a
/// command, the direct ones if there are any, else the partial ones.
fn stands_in(mut listing: Vec<Listed<'_>>) -> (Relation, Vec<Listed<'_>>) {
    let named = replace::relation(listing.iter().map(|(f, r, _)| (*r, f.commands.as_slice())));
    let rel = named.unwrap_or_else(|| {
        if listing.iter().any(|(_, r, _)| *r == Relation::Direct) {
            Relation::Direct
        } else {
            Relation::Partial
        }
    });
    listing.retain(|(f, r, _)| *r == rel && (named.is_none() || !f.commands.is_empty()));
    (rel, listing)
}

/// How long a featured app stays before the next one.
const FEATURE_TIME: Duration = Duration::from_secs(6);

/// Frames for slow motion: about 30 a second.
const AMBIENT: std::time::Duration = std::time::Duration::from_millis(33);

/// A `Tick` every `AMBIENT`, from a thread of its own that ends once the
/// subscription is dropped.
fn ambient_ticks() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(1, async |mut tx: iced::futures::channel::mpsc::Sender<Message>| {
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(AMBIENT);
                match tx.try_send(Message::Tick(std::time::Instant::now())) {
                    Err(e) if e.is_disconnected() => break,
                    // The last one is not handled yet: skip this one.
                    _ => {}
                }
            }
        });
        iced::futures::future::pending::<()>().await;
    })
}

fn rotate() -> Task<Message> {
    work(|| std::thread::sleep(FEATURE_TIME), |()| Message::Feature(None))
}

const RECHECK: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Discover results laid out at first. Keeps every frame (typing, scrolling,
/// resizing, restoring the window) cheap however large the registry grows.
const PAGE: usize = 24;

fn work<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
    to: impl Fn(T) -> Message + Send + 'static,
) -> Task<Message> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    Task::perform(async move { rx.await.ok() }, move |r| {
        r.map(&to).unwrap_or(Message::Dismiss)
    })
}

/// Passes progress of `id` on as messages: a new phase at once, download
/// bytes at most ten times a second, so a fast download does not redraw the
/// window for every chunk. The last bytes always count, as a finished download
/// can wait for other apps.
fn throttled(id: &str, send: impl Fn(Message)) -> impl FnMut(Progress) {
    let id = id.to_string();
    let mut last: Option<Instant> = None;
    move |p| {
        let bytes = matches!(p, Progress::Download { done, total } if done != total);
        if bytes && last.is_some_and(|t| t.elapsed() < Duration::from_millis(100)) {
            return;
        }
        last = bytes.then(Instant::now);
        send(Message::Progress(id.clone(), p));
    }
}

/// What the user sees for an operation in flight: `busy`, or how far it is.
fn progress_label(busy: &str, progress: Option<&Progress>) -> String {
    let mb = |b: u64| b as f64 / 1e6;
    match progress {
        Some(Progress::Download { done, total }) if *total > 0 && done == total => "Downloaded".into(),
        Some(Progress::Download { done, total }) if *total > 0 => {
            format!("Downloading {:.1} / {:.1} MB", mb(*done), mb(*total))
        }
        Some(Progress::Download { done, .. }) => format!("Downloading {:.1} MB", mb(*done)),
        Some(Progress::Verify) => "Verifying…".into(),
        Some(Progress::Extract) => "Unpacking…".into(),
        Some(Progress::Install) => "Installing…".into(),
        Some(Progress::Failed(_)) => "Failed".into(),
        Some(Progress::Run(_) | Progress::Output(_)) | None => busy.into(),
    }
}

/// Like [`work`], for work that reports as it goes: `f` gets a function to
/// report with, and each report arrives as a message before the result.
/// While it runs, `None` arrives every [`own::TICK`], so the window can show
/// time passing.
fn watch<P: Send + 'static, T: Send + 'static>(
    f: impl FnOnce(&mut dyn FnMut(P)) -> T + Send + 'static,
    report: impl Fn(Option<P>) -> Message + Send + 'static,
    done: impl Fn(T) -> Message + Send + 'static,
) -> Task<Message> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    enum Event<P, T> {
        Report(Option<P>),
        Done(T),
    }
    let (tx, rx) = iced::futures::channel::mpsc::unbounded();
    let running = Arc::new(AtomicBool::new(true));
    let (ticks, ticking) = (tx.clone(), running.clone());
    std::thread::spawn(move || {
        while ticking.load(Ordering::Relaxed) && ticks.unbounded_send(Event::Report(None)).is_ok() {
            std::thread::sleep(own::TICK);
        }
    });
    std::thread::spawn(move || {
        let reports = tx.clone();
        let out = f(&mut |p| {
            let _ = reports.unbounded_send(Event::Report(Some(p)));
        });
        running.store(false, Ordering::Relaxed);
        let _ = tx.unbounded_send(Event::Done(out));
    });
    Task::run(rx, move |e| match e {
        Event::Report(p) => report(p),
        Event::Done(t) => done(t),
    })
}

/// Open an https link in the default browser. False when the system could
/// not hand it to one (no browser registered for links, for instance).
fn open_url(url: &str) -> bool {
    if !url.starts_with("https://") {
        return false;
    }
    #[cfg(windows)]
    {
        // ShellExecuteW reports a missing or broken association (> 32 is
        // success), which `rundll32 url.dll` silently swallows.
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: *mut std::ffi::c_void,
                op: *const u16,
                file: *const u16,
                params: *const u16,
                dir: *const u16,
                show: i32,
            ) -> isize;
        }
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (op, file) = (wide("open"), wide(url));
        // SAFETY: both strings are NUL-terminated UTF-16 that outlive the call.
        let r = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        r > 32
    }
    #[cfg(not(windows))]
    {
        // xdg-open can run the browser itself and last as long as it does, so
        // the window must not wait for it. A thread reaps it; a failure it
        // reports later is lost, but a missing opener is still caught here.
        let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        match std::process::Command::new(program).arg(url).spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
                true
            }
            Err(_) => false,
        }
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// "Star · 71k": how many have starred it already. Without a count, the
/// label alone.
fn star_label(label: &str, stars: u64) -> String {
    if stars == 0 {
        label.to_string()
    } else {
        format!("{label} · {}", short_number(stars))
    }
}

/// The words of a button that opens GitHub to star a repository, after the
/// orange star.
fn starred<'a>(label: impl text::IntoFragment<'a>, size: f32, font: iced::Font) -> iced::widget::Row<'a, Message> {
    row![
        text("★").size(size).color(style::ORANGE),
        text(label).size(size).font(font)
    ]
    .spacing(6)
    .align_y(Alignment::Center)
}

/// Whatever is taller than its place, with the app's own scrollbar.
fn scrolled<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> scrollable::Scrollable<'a, M> {
    let bar = scrollable::Scrollbar::new()
        .width(style::SCROLLBAR_WIDTH)
        .scroller_width(style::SCROLLBAR_WIDTH)
        .margin(2);
    scrollable(content)
        .direction(scrollable::Direction::Vertical(bar))
        .style(style::scrollbar)
}

fn short_number(n: u64) -> String {
    if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0).replace(".0k", "k")
    } else {
        n.to_string()
    }
}

fn muted<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).style(|t: &Theme| text::Style {
        color: Some(style::muted(t)),
    })
}

fn faint<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).style(|t: &Theme| text::Style {
        color: Some(style::faint(t)),
    })
}

/// A label that must not be missed beside a name, as "Unofficial" or
/// "Partly Rust": its colour, with an outline around it.
fn pill<'a>(label: impl text::IntoFragment<'a>, tone: Tone) -> Element<'a, Message> {
    container(text(label).size(11).font(style::SEMIBOLD))
        .padding([1, 7])
        .style(style::pill(tone))
        .into()
}

/// "Unofficial", with what it means on hover: the app page says it in
/// full, but lists only have room for the word.
fn unofficial<'a>(app: &App) -> Element<'a, Message> {
    let tag = pill("Unofficial", Tone::Warn);
    match app.unofficial_note() {
        Some(note) => tooltip(
            tag,
            container(text(note).size(12)).padding([7, 10]).style(style::hint),
            tooltip::Position::Bottom,
        )
        .gap(6)
        .into(),
        None => tag,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Card,
    Page,
}

/// How the app was built and Vulnerable dependencies, each with what it
/// means on hover. A card shows only Verified build: the app's page explains
/// the others.
fn trust_marks<'a>(app: &App, place: Place) -> [Option<Element<'a, Message>>; 2] {
    let unproven = || {
        app.unverified_build_note()
            .map(|note| ("Unverified build", Tone::Warn, note))
            .or_else(|| app.large_repo_note().map(|note| ("Large repo", Tone::Neutral, note)))
    };
    let build = match (app.verified_build_note(), place) {
        (Some(note), _) => Some(("Verified build", Tone::Patina, note)),
        (None, Place::Page) => unproven(),
        (None, Place::Card) => None,
    };
    let advisories = app
        .advisories_note()
        .filter(|_| place == Place::Page)
        .map(|note| ("Vulnerable dependencies", Tone::Warn, note));
    [build, advisories].map(|mark| {
        mark.map(|(label, tone, note)| {
            tooltip(
                pill(label, tone),
                container(text(note).size(12)).padding([7, 10]).style(style::hint),
                tooltip::Position::Bottom,
            )
            .gap(6)
            .into()
        })
    })
}

/// "Partly Rust" and how much of the code is Rust.
fn partly_rust<'a>(app: &App) -> Element<'a, Message> {
    pill(format!("Partly Rust · {}%", app.meta.rust_percent), Tone::Rust)
}

/// A status word in its colour, without a pill around it.
fn badge<'a>(label: impl text::IntoFragment<'a>, tone: Tone) -> Element<'a, Message> {
    text(label)
        .size(12)
        .font(style::SEMIBOLD)
        .style(move |t: &Theme| text::Style {
            color: Some(style::tone(t, tone)),
        })
        .into()
}

fn verification_tone(v: Verification) -> Tone {
    match v {
        Verification::PackageManager => Tone::Neutral,
        v if v.is_verified() => Tone::Patina,
        _ => Tone::Warn,
    }
}

/// How closely an app replaces a program, in the website's words.
fn fit<'a>(rel: Relation) -> Element<'a, Message> {
    let direct = rel == Relation::Direct;
    let meaning = if direct {
        "Same job, same way of working"
    } else {
        "Covers much of the same, but works its own way"
    };
    let tag = row![
        container(Space::new())
            .width(7)
            .height(7)
            .style(style::relation_dot(direct)),
        text(rel.label())
            .size(12.5)
            .font(style::MEDIUM)
            .style(move |t: &Theme| text::Style {
                color: Some(style::relation(t, direct)),
            }),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    tooltip(
        tag,
        container(text(meaning).size(12)).padding([7, 10]).style(style::hint),
        // Beside the tag, not below it: below sits the note it explains.
        tooltip::Position::Right,
    )
    .gap(6)
    .into()
}

fn monogram<'a>(name: &str, size: f32) -> Element<'a, Message> {
    let letter: String = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    container(text(letter).size(size * 0.46).font(style::SEMIBOLD))
        .width(size)
        .height(size)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(style::tile)
        .into()
}

/// The title of a section of a page.
fn group_title<'a>(s: &str) -> text::Text<'a> {
    text(s.to_string())
        .size(22)
        .font(style::SEMIBOLD)
        .line_height(1.2)
        .style(|t: &Theme| text::Style {
            color: Some(style::heading(t)),
        })
}

/// A small label in capitals over a block of facts.
fn caps<'a>(s: &str) -> text::Text<'a> {
    faint(s.to_uppercase()).size(12.5).font(style::SEMIBOLD)
}

/// The hairline between sections and above a list.
fn hairline<'a>() -> Element<'a, Message> {
    container(Space::new())
        .width(FILL)
        .height(1)
        .style(style::divider)
        .into()
}

/// The quieter line between the rows of a list.
fn soft_line<'a>() -> Element<'a, Message> {
    container(Space::new()).width(FILL).height(1).style(style::rule).into()
}

/// Rows in a card with quieter lines between them, as the website's lists.
fn list<'a>(rows: Vec<Element<'a, Message>>, pad: impl Into<iced::Padding> + Copy) -> Element<'a, Message> {
    let mut col = column![];
    for (i, r) in rows.into_iter().enumerate() {
        if i > 0 {
            col = col.push(soft_line());
        }
        col = col.push(container(r).padding(pad).width(FILL));
    }
    container(col).padding([2, 10]).width(FILL).style(style::card).into()
}

fn decode(png: &[u8]) -> img::Handle {
    let rgba = image::load_from_memory(png).map(|i| i.to_rgba8()).unwrap_or_default();
    let (w, h) = rgba.dimensions();
    img::Handle::from_rgba(w, h, rgba.into_raw())
}

/// The Rustyard mark (pixel gear over a container), decoded once.
static LOGO: std::sync::LazyLock<img::Handle> =
    std::sync::LazyLock::new(|| decode(include_bytes!("../../assets/logo-256.png")));

/// The Rust logo from rust-lang/rust-artwork (CC-BY 4.0), filled with the
/// accent colour: its shape and alpha are kept, every pixel takes the tint.
fn rust_logo(tint: iced::Color) -> img::Handle {
    let mut rgba = image::load_from_memory(include_bytes!("../../assets/rust-logo.png"))
        .map(|i| i.to_rgba8())
        .unwrap_or_default();
    let [r, g, b, _] = tint.into_rgba8();
    for px in rgba.pixels_mut() {
        px.0 = [r, g, b, px.0[3]];
    }
    let (w, h) = rgba.dimensions();
    img::Handle::from_rgba(w, h, rgba.into_raw())
}

/// In the logo orange in both themes: it is a mark, not text, and the
/// darker text shade turns it brown on white. The asset is rendered at
/// 128 px from the official SVG, about its 3x size on screen, so it stays
/// sharp instead of being shrunk from a large image.
static RUST_LOGO: std::sync::LazyLock<img::Handle> = std::sync::LazyLock::new(|| rust_logo(style::ORANGE));

fn logo<'a, M>(size: f32) -> Element<'a, M> {
    img::Image::new(LOGO.clone()).width(size).height(size).into()
}

const RUST_ANYTHING: &str = "https://github.com/erkamyaman/rust-anything";
const CONTRIBUTING: &str = "https://github.com/rustyardorg/rustyard/blob/main/CONTRIBUTING.md";
/// Rustyard's own repository, where people star it.
const REPO: &str = "https://github.com/rustyardorg/rustyard";
/// Forwards to the current invite, so the app never holds one that expired.
const DISCORD: &str = "https://rustyard.store/discord/";

/// Opens a repository on GitHub, where the visitor stars it. Rustyard has no
/// GitHub sign-in, so the click on Star happens on GitHub.
fn star<'a>(label: impl text::IntoFragment<'a>, repository: &str) -> iced::widget::Button<'a, Message> {
    button(starred(label, 13.0, style::UI))
        .padding([6, 14])
        .style(style::secondary)
        .on_press(Message::Url(repository.to_string()))
}

/// Featured swaps on Discover, by incumbent id. Each shows only if the
/// registry still lists an alternative for it.
const FEATURED: [&str; 4] = rustyard_core::registry::FEATURED;

type ButtonStyle = fn(&Theme, button::Status) -> button::Style;

/// A button of a list row: 30 px tall and as wide as its label, which stays
/// centred when a caller sets a wider width.
fn small<'a>(label: impl text::IntoFragment<'a>, style: ButtonStyle) -> iced::widget::Button<'a, Message> {
    button(
        text(label)
            .size(13)
            .font(style::MEDIUM)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .height(30)
    .padding([0, 12])
    .style(style)
}

/// A filled block around a group of facts or settings.
fn panel<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .padding([16, 18])
        .width(FILL)
        .style(style::card)
        .into()
}

/// A page with nothing to show yet, as the website's empty state: a panel
/// with what will be here and, if there is one, the way to get it.
fn empty<'a>(title: &'a str, body: &'a str, action: Option<(&'a str, Message)>) -> Element<'a, Message> {
    let mut c = column![
        text(title)
            .size(17)
            .font(style::SEMIBOLD)
            .style(|t: &Theme| text::Style {
                color: Some(style::heading(t)),
            }),
        muted(body).size(14.5).align_x(Alignment::Center),
    ]
    .spacing(6)
    .max_width(460)
    .align_x(Alignment::Center);
    if let Some((label, msg)) = action {
        c = c.push(Space::new().height(12)).push(
            button(
                text(label)
                    .size(14)
                    .font(style::MEDIUM)
                    .height(FILL)
                    .align_y(Alignment::Center),
            )
            .height(38)
            .padding([0, 18])
            .style(style::primary)
            .on_press(msg),
        );
    }
    container(c)
        .width(FILL)
        .padding([48, 24])
        .center_x(FILL)
        .style(style::card)
        .into()
}

/// Rows in a card, split by quieter lines, as in a settings list.
fn group<'a>(rows: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    list(rows, [14, 8])
}

fn title<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).size(36).font(style::SEMIBOLD).line_height(1.1)
}

fn heading<'a>(title_: impl text::IntoFragment<'a>, subtitle: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    column![title(title_), muted(subtitle).size(14.5)].spacing(6).into()
}

impl Rustyard {
    fn boot() -> (Self, Task<Message>) {
        Self::boot_in(Paths::detect().unwrap_or_else(|_| Paths::under(std::env::temp_dir().join("rustyard"))))
    }

    fn boot_in(paths: Paths) -> (Self, Task<Message>) {
        let (config, notice) = Config::load_noting(&paths);
        let host = Host::detect().unwrap_or_else(|| {
            let platform = rustyard_core::platform::Platform {
                os: Os::Linux,
                arch: rustyard_core::platform::Arch::X86_64,
            };
            Host::with_managers(platform, Vec::new())
        });
        // Look for package managers before a page or a plan asks, on another
        // thread so the window does not wait. Clones share what it finds.
        let managers = host.clone();
        std::thread::spawn(move || {
            managers.managers();
        });
        let index = Arc::new(registry::load(&paths, &config.registry_url));
        let receipts = receipts::load_all(&paths);
        let pending = install::updates(&index, &receipts);
        let own = cfg!(windows).then(|| start_menu::own_state(&paths));
        // The copy it opened is gone, so it can only mean this one now.
        let own = match own {
            Some(Own::Broken) if start_menu::add_own(&paths).is_ok() => Some(Own::Here),
            o => o,
        };
        let exe = self_update::this_program();
        if let Some(exe) = &exe {
            self_update::clean_up(exe);
        }
        let managed = exe.as_deref().and_then(self_update::managed_elsewhere);
        let installable = cfg!(windows)
            && exe
                .as_deref()
                .is_some_and(|e| !self_install::is_installed_copy(&paths, e))
            && managed.is_none();
        let mut state = Rustyard {
            installable,
            start_menu: own,
            own_update: OwnUpdate::Idle,
            own_run: None,
            exe,
            managed,
            homebrew_offer: None,
            paths,
            config,
            host,
            index,
            receipts,
            page: Page::Discover,
            detail: None,
            query: String::new(),
            searched: std::cell::RefCell::new(None),
            offered: std::cell::RefCell::new(None),
            browsed: std::cell::RefCell::new(None),
            installed_query: String::new(),
            category: None,
            system_dark: None,
            busy: HashMap::new(),
            progress: HashMap::new(),
            plans: HashMap::new(),
            dialog: None,
            show_tech: false,
            notice: notice.map(|n| (n, true)),
            syncing: false,
            auto_updated: false,
            sync_status: "cached".into(),
            found: None,
            picked: BTreeSet::new(),
            path_status: None,
            icons: HashMap::new(),
            pending,
            shown: PAGE,
            width: 1180.0,
            run: None,
            runs: 0,
            now: std::time::Instant::now(),
            star_offer: None,
            frames: 0,
            walk: None,
            sort: Sort::Popular,
            desktop_only: false,
            need: Vec::new(),
            include_unknown: false,
            features_open: false,
            feature_find: String::new(),
            search_filters: SearchFilters::default(),
            categories_open: false,
            featured: 0,
        };
        if !state.config.oxidize_seen {
            state.walk = Some(onboard::Walk::new());
        }
        // One conditional request on start, and one an hour after that, keeps
        // the registry (and so update information) fresh; nothing else
        // touches the network until the user acts.
        let replaced = state.receipts.iter().any(|r| !r.replaces.is_empty());
        let paths = state.paths.clone();
        let tasks = Task::batch([
            // A shell may have been set up, or allowed, since last time, or
            // an uninstall may have left a name behind.
            if replaced || replace::behind(&state.paths) {
                // Discarded: its Dismiss would hide the notice about settings.
                work(move || drop(replace::sync(&paths)), |()| Message::Dismiss).discard()
            } else {
                Task::none()
            },
            iced::system::theme().map(Message::SystemTheme),
            Task::done(Message::Recheck),
            Task::done(Message::Scan),
            state.load_icons(),
            rotate(),
        ]);
        (state, tasks)
    }

    fn subscription(&self) -> iced::Subscription<Message> {
        // Frames run while a bar moves, and for the first two frames, which
        // tell the renderer the window was presented.
        let moving = self.run.as_ref().is_some_and(|r| !r.hidden && r.moving())
            || self.frames < 2
            || self.walk.as_ref().is_some_and(|w| !w.settled());
        // A walkthrough waiting for a click only drifts: every screen refresh
        // (120 a second on many laptops) would redraw it for nothing.
        let ambient = !moving && self.walk.is_some();
        iced::Subscription::batch([
            iced::system::theme_changes().map(Message::SystemTheme),
            iced::window::resize_events().map(|(_, size)| Message::Resized(size.width)),
            iced::keyboard::listen().filter_map(shortcut),
            if moving {
                iced::window::frames().map(Message::Tick)
            } else if ambient {
                iced::Subscription::run(ambient_ticks)
            } else {
                iced::Subscription::none()
            },
        ])
    }

    fn dark(&self) -> Option<bool> {
        match self.config.theme {
            ThemeChoice::System => self.system_dark,
            ThemeChoice::Dark => Some(true),
            ThemeChoice::Light => Some(false),
        }
    }

    fn theme(&self) -> Theme {
        style::theme(self.dark().unwrap_or(false))
    }

    /// `None` until the system reports light or dark, which comes a few frames
    /// after the window opens, so iced draws those frames in its own theme of
    /// the system's mode instead of a guess.
    fn window_theme(&self) -> Option<Theme> {
        self.dark().map(style::theme)
    }

    /// Load the index's logos that are not loaded or loading yet, the most
    /// popular apps' first, as Discover lists them.
    fn load_icons(&mut self) -> Task<Message> {
        let mut apps: Vec<&App> = self.index.apps.iter().collect();
        apps.sort_by_key(|a| std::cmp::Reverse(a.meta.stars));
        let mut urls = Vec::new();
        for url in apps.into_iter().filter_map(|a| a.meta.icon.as_ref()) {
            if !self.icons.contains_key(url) {
                self.icons.insert(url.clone(), None);
                urls.push(url.clone());
            }
        }
        if urls.is_empty() {
            return Task::none();
        }
        let paths = self.paths.clone();
        let (tx, rx) = iced::futures::channel::mpsc::unbounded();
        std::thread::spawn(move || {
            icons::load(&paths, &urls, |batch| {
                let _ = tx.unbounded_send(batch);
            });
        });
        Task::run(rx, Message::Icons)
    }

    /// Clean the logo cache after a new index, which must be a downloaded one.
    fn remove_unused_icons(&self) -> Task<Message> {
        let urls: Vec<String> = self.index.apps.iter().filter_map(|a| a.meta.icon.clone()).collect();
        let paths = self.paths.clone();
        work(move || icons::remove_unused(&paths, &urls), |()| Message::Dismiss).discard()
    }

    /// An app's logo on paper with a hairline around it, as in lists.
    fn framed<'a>(&self, id: &str, name: &str, size: f32) -> Element<'a, Message> {
        let radius = (size * 0.25).round();
        container(self.tile(id, name, size - 2.0))
            .padding(1)
            .style(style::frame(radius))
            .into()
    }

    fn tile<'a>(&self, id: &str, name: &str, size: f32) -> Element<'a, Message> {
        let logo = self.index.app(id).and_then(|a| a.meta.icon.as_ref());
        match logo.and_then(|url| self.icons.get(url)?.as_ref()) {
            Some(h) => img(h.clone())
                .width(size)
                .height(size)
                .border_radius(size * 0.18)
                .into(),
            None => monogram(name, size),
        }
    }

    /// How wide the content column is in this window.
    fn page_width(&self) -> f32 {
        page_width(self.width)
    }

    fn receipt(&self, id: &str) -> Option<&Receipt> {
        self.receipts.iter().find(|r| r.id == id)
    }

    /// What is happening to `id` right now, if anything.
    fn busy_label(&self, id: &str) -> Option<String> {
        let busy = self.busy.get(id)?;
        Some(progress_label(busy, self.progress.get(id)))
    }

    fn updates(&self) -> &[install::Update] {
        &self.pending
    }

    fn refresh_updates(&mut self) {
        self.pending = install::updates(&self.index, &self.receipts);
    }

    /// Names of programs on this computer that `id` can take over.
    fn old_names(&self, id: &str) -> Vec<String> {
        let found = self.found.iter().flatten().filter_map(|f| {
            let (_, rel, _) = f.alternatives.iter().find(|(a, ..)| a == id)?;
            Some((*rel, f.commands.as_slice()))
        });
        replace::names(found)
    }

    /// How `id` relates to the programs found here that it stands in for,
    /// and the note on them, if any.
    fn standing(&self, id: &str) -> (Relation, Option<String>) {
        let listing = self.found.iter().flatten().filter_map(|f| {
            let (_, rel, note) = f.alternatives.iter().find(|(a, ..)| a == id)?;
            Some((f, *rel, note.as_deref()))
        });
        let (rel, old) = stands_in(listing.collect());
        (rel, old.iter().find_map(|(.., note)| note.map(str::to_string)))
    }

    /// The Replace dialog's row for `id`.
    fn takeover_row(&self, id: &str, name: &str, installed: bool) -> takeover::Row {
        let (rel, note) = self.standing(id);
        takeover::Row::new(id, name, self.old_names(id), rel, note, installed)
    }

    fn oxidize_label(&self) -> &'static str {
        match self.host.platform.os {
            Os::Macos => "Oxidize this Mac",
            Os::Windows => "Oxidize this PC",
            _ => "Oxidize this computer",
        }
    }

    fn replaceable(&self, app: &App) -> bool {
        !self.old_names(app.id()).is_empty()
            && self
                .receipt(app.id())
                .is_none_or(|r| r.replaces.is_empty() && replace::can_take_over(r, app))
    }

    /// The newer Rustyard, until it is in place.
    fn own_release(&self) -> Option<&self_update::Release> {
        let latest = self_update::available(&self.index, VERSION).filter(|_| self.own_update != OwnUpdate::Done)?;
        if self.by_homebrew() {
            self.homebrew_offer.as_ref()
        } else {
            Some(latest)
        }
    }

    fn by_homebrew(&self) -> bool {
        self.own_managed()
            .and_then(self_update::Managed::homebrew_package)
            .is_some()
    }

    fn own_managed(&self) -> Option<&self_update::Managed> {
        self.managed.as_ref()
    }

    fn star_ask(&self) -> Option<Element<'_, Message>> {
        let name = self.star_offer.as_deref()?;
        Some(panel(
            row![
                muted(format!(
                    "Rustyard just installed {name}. If it saved you time, a star on GitHub helps more people find Rustyard."
                ))
                .size(13)
                .width(FILL),
                button(text("Not now").size(13))
                    .padding([6, 14])
                    .style(style::secondary)
                    .on_press(Message::SkipStar),
                button(starred("Star Rustyard", 13.0, style::SEMIBOLD))
                    .padding([6, 14])
                    .style(style::primary)
                    .on_press(Message::StarRustyard),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ))
    }

    /// The sidebar and the page, and whether the Oxidize bar is under it.
    fn body(&self) -> (Element<'_, Message>, bool) {
        let content = match &self.detail {
            Some(id) => self.detail_view(id),
            None => match self.page {
                Page::Discover => self.discover(),
                Page::Browse => self.browse(),
                Page::Apps => self.installed(),
                Page::Oxidize => self.oxidize_view(),
                Page::Settings => self.settings(),
                Page::Port => self.port_view(),
            },
        };
        let content = match self.star_ask() {
            Some(ask) => column![ask, content].spacing(16).into(),
            None => content,
        };
        let bar = self.oxidize_bar();
        let bar_shown = bar.is_some();
        let page = container(container(content).width(FILL).max_width(PAGE_WIDTH))
            .padding(iced::Padding {
                top: 12.0,
                right: PAGE_MARGIN,
                bottom: 64.0,
                left: PAGE_MARGIN,
            })
            .center_x(FILL);
        let main = smooth::smooth(scrolled(page).id(iced::widget::Id::new(PAGE_SCROLL)).height(FILL));
        let divider = container(Space::new()).width(1).height(FILL).style(style::divider);
        let strip = container(chrome::strip(true));
        (
            row![self.sidebar(), divider, column![strip, main, bar]].into(),
            bar_shown,
        )
    }

    fn view(&self) -> Element<'_, Message> {
        // The walkthrough covers the whole window, so the page under it is
        // neither built nor drawn: it would cost every one of its frames.
        let (base, bar_shown) = match &self.walk {
            Some(walk) => (opaque(self.walk_view(walk)), false),
            None => self.body(),
        };
        let mut layers = stack![base].width(FILL).height(FILL);
        if let Some((msg, error)) = &self.notice {
            let toast = container(
                row![
                    text(msg.as_str()).size(13.5).width(FILL),
                    button(
                        text("\u{d7}")
                            .size(16)
                            .line_height(1.0)
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center)
                            .width(FILL)
                            .height(FILL)
                    )
                    .width(26)
                    .height(26)
                    .padding(0)
                    .style(style::toast_button)
                    .on_press(Message::Dismiss)
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding(iced::Padding {
                top: 12.0,
                right: 14.0,
                bottom: 12.0,
                left: 16.0,
            })
            .max_width(420)
            .style(style::toast(*error));
            let toast = container(opaque(toast))
                .width(FILL)
                .height(FILL)
                .align_x(Alignment::End)
                .align_y(Alignment::End)
                .padding(iced::Padding {
                    top: 24.0,
                    right: 28.0,
                    bottom: if bar_shown { 88.0 } else { 24.0 },
                    left: 24.0,
                });
            layers = layers.push(toast);
        }
        let modal = match (&self.dialog, &self.run) {
            (Some(d), _) => Some(self.dialog_view(d)),
            (None, Some(r)) if !r.hidden => Some(self.run_view(r)),
            _ => None,
        };
        if let Some(modal) = modal {
            let dialog = container(modal).padding(24).max_width(580).style(style::panel);
            layers = layers.push(opaque(
                container(dialog)
                    .width(FILL)
                    .height(FILL)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(style::backdrop),
            ));
        }
        chrome::frame(layers.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing installed; its start tasks do not run.
    fn opened() -> Rustyard {
        let dir = std::env::temp_dir().join(format!("rustyard-gui-test-{}", std::process::id()));
        Rustyard::boot_in(Paths::under(dir)).0
    }

    #[test]
    fn oxidize_opens_on_first_start_and_stays_closed_once_skipped() {
        let dir = std::env::temp_dir().join(format!("rustyard-gui-oxidize-test-{}", std::process::id()));
        let mut app = Rustyard::boot_in(Paths::under(dir)).0;
        app.config.oxidize_seen = false;
        let _ = app.update(Message::Onboard(onboard::Act::Open));
        assert!(app.walk.is_some());
        let _ = app.update(Message::Onboard(onboard::Act::Start));
        assert_eq!(app.walk.as_ref().map(|w| w.stage), Some(onboard::Stage::Scan));
        let _ = app.view();
        let _ = app.update(Message::Onboard(onboard::Act::Skip));
        assert!(app.walk.is_none());
        assert!(app.config.oxidize_seen);
        assert!(
            Config::load(&app.paths).oxidize_seen,
            "saved, so it does not open again"
        );
    }

    #[test]
    fn a_category_opens_its_page_and_browse_shows_them_all() {
        let mut app = opened();
        app.query = "grep".into();
        let _ = app.update(Message::Category(Some("terminal".into())));
        assert_eq!(app.page, Page::Browse);
        assert!(app.query.is_empty(), "a category page is not a search");
        assert_eq!(app.category.as_deref(), Some("terminal"));
        let _ = app.update(Message::Nav(Page::Browse));
        assert!(app.category.is_none());
    }

    #[test]
    fn the_featured_app_moves_on_and_wraps_around() {
        let mut app = opened();
        let n = app.featured_apps().len();
        if n == 0 {
            return;
        }
        for _ in 0..n {
            let _ = app.update(Message::Feature(None));
        }
        assert_eq!(app.featured, 0);
        let _ = app.update(Message::Feature(Some(n + 1)));
        assert_eq!(app.featured, 1 % n);
    }

    #[test]
    fn star_buttons_show_how_many_starred_already() {
        assert_eq!(star_label("Star", 71_234), "Star · 71.2k");
        assert_eq!(star_label("Star", 136_000), "Star · 136k");
        assert_eq!(star_label("Star", 512), "Star · 512");
        assert_eq!(star_label("Star", 0), "Star");
    }

    #[test]
    fn looks_for_updates_again_while_open() {
        let mut app = opened();
        let task = app.update(Message::Recheck);
        assert!(app.syncing);
        assert_eq!(task.units(), 2, "this check and the wait for the next one");
        // A check still under way must not end the series.
        let task = app.update(Message::Recheck);
        assert_eq!(task.units(), 1, "only the wait for the next one");
    }

    #[test]
    fn an_hourly_check_without_news_does_not_repeat_automatic_updates() {
        let mut app = opened();
        let _ = app.update(Message::Synced(Ok(None)));
        assert!(app.auto_updated);
        let _ = app.update(Message::Recheck);
        assert!(app.auto_updated);
        let _ = app.update(Message::Synced(Ok(None)));
        // Asking for a check does try them again, such as after a failure.
        let _ = app.update(Message::Sync);
        assert!(!app.auto_updated);
    }

    #[test]
    fn a_homebrew_copy_is_offered_only_what_homebrew_has() {
        let mut app = opened();
        app.managed = self_update::managed_elsewhere(std::path::Path::new("/home/a/.cargo/bin/rustyard"));
        app.managed.as_mut().unwrap().package = Some((Manager::HomebrewCask, "rustyardorg/tap/rustyard"));
        let release = |v: &str| self_update::Release {
            version: v.into(),
            assets: Vec::new(),
        };
        Arc::make_mut(&mut app.index).rustyard = Some(release("v999.0.2"));
        assert!(app.own_release().is_none(), "nothing until Homebrew is asked");
        let _ = app.update(Message::HomebrewOffer(Some(release("999.0.1"))));
        assert_eq!(app.own_release().unwrap().version, "999.0.1");
        let _ = app.update(Message::HomebrewOffer(None));
        assert!(app.own_release().is_none());
    }

    #[test]
    fn a_release_published_while_open_is_offered() {
        let mut app = opened();
        Arc::make_mut(&mut app.index).rustyard = None;
        assert!(app.own_release().is_none());
        let mut index = (*app.index).clone();
        index.rustyard = Some(self_update::Release {
            version: "v999.0.0".into(),
            assets: Vec::new(),
        });
        let _ = app.update(Message::Synced(Ok(Some(index))));
        assert_eq!(app.own_release().unwrap().version, "v999.0.0");
    }

    fn receipt(id: &str) -> Receipt {
        Receipt {
            id: id.into(),
            name: id.into(),
            version: "1".into(),
            method: Method::Managed {
                format: rustyard_core::assets::Format::Zip,
            },
            source: String::new(),
            verification: Verification::Unverified,
            installed_at: 0,
            files: Vec::new(),
            executables: Vec::new(),
            launch: None,
            gui: false,
            replaces: Vec::new(),
            copies: Default::default(),
            sha256: None,
        }
    }

    fn installed(id: &str) -> Message {
        Message::Done {
            run: 0,
            update: false,
            installs: vec![(id.into(), Ok(receipt(id)))],
            notes: Vec::new(),
        }
    }

    #[test]
    fn asks_for_a_star_once_after_the_first_new_app() {
        let mut app = opened();
        app.config.star_asked = false;
        app.receipts = vec![receipt("bat")];
        let _ = app.update(installed("bat"));
        assert!(app.star_offer.is_none(), "an update is not a first install");

        let _ = app.update(installed("ripgrep"));
        assert_eq!(app.star_offer.as_deref(), Some("ripgrep"));
        let _ = app.update(Message::SkipStar);
        assert!(app.star_offer.is_none() && app.config.star_asked);
        assert!(Config::load(&app.paths).star_asked);

        let _ = app.update(installed("fd"));
        assert!(app.star_offer.is_none());
    }

    #[test]
    fn a_new_index_keeps_an_open_app_page_filled_in() {
        let mut app = opened();
        let id = app.index.apps[0].id().to_string();
        let _ = app.update(Message::Open(id.clone()));
        let _ = app.update(Message::Planned(id, Err("old".into())));
        // As if no logo had been asked for, before and after counting.
        app.icons.clear();
        let before = app.load_icons().units();
        app.icons.clear();
        let index = (*app.index).clone();
        let task = app.update(Message::Synced(Ok(Some(index))));
        assert_eq!(
            task.units(),
            before + 2,
            "logos, their cleanup and a new plan for the open page"
        );
    }

    fn press(c: &str, modifiers: iced::keyboard::Modifiers) -> iced::keyboard::Event {
        use iced::keyboard::{Event, Key, Location, key::Code, key::Physical};
        Event::KeyPressed {
            key: Key::Character(c.into()),
            modified_key: Key::Character(c.into()),
            physical_key: Physical::Code(Code::Slash),
            location: Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }
    }

    #[test]
    fn slash_and_command_f_go_to_the_search_field() {
        use iced::keyboard::Modifiers;
        assert!(matches!(
            shortcut(press("/", Modifiers::empty())),
            Some(Message::FocusSearch)
        ));
        assert!(matches!(
            shortcut(press("f", Modifiers::COMMAND)),
            Some(Message::FocusSearch)
        ));
        assert!(matches!(
            shortcut(press("k", Modifiers::COMMAND)),
            Some(Message::FocusSearch)
        ));
        assert!(shortcut(press("f", Modifiers::empty())).is_none());
    }

    #[test]
    fn search_filters_combine_and_clear_without_losing_the_query() {
        let mut app = opened();
        let mut candidate = app.index.apps[0].clone();
        let os = app.host.platform.os;
        candidate.meta.platforms.clear();
        candidate.manifest.gui = false;
        let _ = app.update(Message::Query("editor".into()));
        assert!(app.matches_search_filters(&candidate));
        let _ = app.update(Message::More);
        let _ = app.update(Message::FilterSearch(SearchFilters {
            desktop: true,
            current_os: true,
        }));
        assert_eq!(app.shown, PAGE);
        candidate.manifest.gui = true;
        assert!(!app.matches_search_filters(&candidate));
        let id = candidate.id().to_owned();
        app.plans.insert(id.clone(), Err("no package".into()));
        assert!(!app.matches_search_filters(&candidate));
        let plan = Plan {
            id: id.clone(),
            name: candidate.manifest.name.clone(),
            version: "1".into(),
            action: Action::Package {
                manager: Manager::Cargo,
                package: id.clone(),
                job: install::PackageJob::Install,
            },
            verification: Verification::PackageManager,
            notes: vec![],
            elevated: false,
        };
        app.plans.insert(id.clone(), Ok(plan));
        assert!(app.matches_search_filters(&candidate));
        app.plans.remove(&id);
        candidate.meta.platforms.push(os);
        assert!(app.matches_search_filters(&candidate));
        candidate.manifest.gui = false;
        assert!(!app.matches_search_filters(&candidate));
        let _ = app.update(Message::FilterSearch(SearchFilters::default()));
        assert!(app.matches_search_filters(&candidate));
        assert_eq!(app.query, "editor");
    }

    #[test]
    fn installed_narrows_to_the_names_typed() {
        let mut app = opened();
        app.receipts = vec![receipt("zed"), receipt("ripgrep"), receipt("bat")];
        let names = |app: &Rustyard| app.installed_shown().iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        assert_eq!(names(&app), ["bat", "ripgrep", "zed"]);
        let _ = app.update(Message::FilterInstalled("RIP".into()));
        assert_eq!(names(&app), ["ripgrep"]);
    }

    #[test]
    fn discover_lists_one_category_when_one_is_picked() {
        let mut app = opened();
        let index = app.index.clone();
        let Some(category) = index.apps.iter().find_map(|a| a.manifest.category.clone()) else {
            return;
        };
        let _ = app.update(Message::More);
        let _ = app.update(Message::Category(Some(category.clone())));
        assert_eq!(app.shown, PAGE, "a new list starts at its first page");
        let listed: Vec<&App> = index.apps.iter().filter(|a| app.in_category(a)).collect();
        assert!(!listed.is_empty());
        assert!(
            listed
                .iter()
                .all(|a| a.manifest.category.as_deref() == Some(category.as_str()))
        );
        let _ = app.update(Message::Category(None));
        assert!(index.apps.iter().all(|a| app.in_category(a)));
    }

    #[test]
    fn a_card_shows_the_last_bytes_of_a_download_that_waits() {
        let sent = std::cell::RefCell::new(Vec::new());
        let mut card = throttled("eza", |m| {
            if let Message::Progress(id, p) = m {
                sent.borrow_mut().push((id, progress_label("Updating…", Some(&p))));
            }
        });
        for done in [1_000_000, 1_500_000, 2_000_000] {
            card(Progress::Download { done, total: 2_000_000 });
        }
        let labels: Vec<_> = sent.borrow().iter().map(|(_, l)| l.clone()).collect();
        assert_eq!(labels, ["Downloading 1.0 / 2.0 MB", "Downloaded"]);
        assert!(sent.borrow().iter().all(|(id, _)| id == "eza"));
    }

    #[test]
    fn every_page_can_be_drawn() {
        let mut app = opened();
        let first = app.index.apps[0].id().to_string();
        app.found = Some(vec![Found {
            incumbent: "grep".into(),
            path: "/usr/bin/grep".into(),
            commands: vec!["grep".into()],
            alternatives: vec![(first.clone(), Relation::Direct, Some("A note.".into()))],
            partial: Vec::new(),
        }]);
        app.picked.insert(first);
        app.width = 640.0;
        for page in [
            Page::Discover,
            Page::Browse,
            Page::Apps,
            Page::Oxidize,
            Page::Settings,
            Page::Port,
        ] {
            let _ = app.update(Message::Nav(page));
            let _ = app.view();
        }
        assert!(app.oxidize_bar().is_none(), "the bar belongs to Oxidize");
        let _ = app.update(Message::Nav(Page::Oxidize));
        assert!(app.oxidize_bar().is_some());
        let id = app.index.apps[0].id().to_string();
        let _ = app.update(Message::Open(id));
        let _ = app.view();
        app.notice = Some(("Installed.".into(), false));
        let _ = app.view();
    }

    /// An app that runs here, and two programs it replaces: one directly and
    /// one partly, each with a note. `menu` is what the direct one is typed as.
    fn replacing_two(menu: &[&str]) -> (Rustyard, String) {
        let mut app = opened();
        let os = app.host.platform.os;
        let runs = |a: &&App| a.manifest.kind == Kind::Application && a.supports(os);
        let id = app.index.apps.iter().find(runs).unwrap().id().to_string();
        let found = |name: &str, commands: &[&str], rel, note: Option<&str>| Found {
            incumbent: name.into(),
            path: format!("/usr/bin/{name}"),
            commands: commands.iter().map(|c| c.to_string()).collect(),
            alternatives: vec![(id.clone(), rel, note.map(str::to_string))],
            partial: Vec::new(),
        };
        app.found = Some(vec![
            found("UniGetUI", menu, Relation::Direct, None),
            found("winget", &["winget"], Relation::Partial, Some("Only installs.")),
        ]);
        (app, id)
    }

    #[test]
    fn a_program_without_a_command_does_not_make_the_label_direct() {
        let (app, id) = replacing_two(&[]);
        assert_eq!(app.old_names(&id), ["winget"]);
        assert_eq!(app.standing(&id), (Relation::Partial, Some("Only installs.".into())));
        assert_eq!(app.takeover_row(&id, "x", false).recommended, Choice::Alongside);
        let rows = app.swap_rows();
        assert_eq!(rows.len(), 1);
        let (old, _, rel, caveat) = &rows[0];
        assert_eq!((old.as_str(), *rel, *caveat), ("winget", Relation::Partial, true));
        assert!(app.replace_all(&rows).is_empty());
    }

    #[test]
    fn direct_programs_with_commands_decide_the_label() {
        let (app, id) = replacing_two(&["unigetui"]);
        assert_eq!(app.old_names(&id), ["unigetui"]);
        assert_eq!(app.standing(&id), (Relation::Direct, None));
        assert_eq!(app.takeover_row(&id, "x", false).recommended, Choice::Redirect);
        let rows = app.swap_rows();
        let (old, _, rel, caveat) = &rows[0];
        assert_eq!((old.as_str(), *rel, *caveat), ("UniGetUI", Relation::Direct, false));
        assert_eq!(app.replace_all(&rows), [id]);
    }

    #[test]
    fn programs_without_commands_are_still_named_direct_first() {
        let (mut app, id) = replacing_two(&[]);
        app.found.as_mut().unwrap()[1].commands.clear();
        assert!(app.old_names(&id).is_empty());
        let rows = app.swap_rows();
        let (old, _, rel, caveat) = &rows[0];
        assert_eq!((old.as_str(), *rel, *caveat), ("UniGetUI", Relation::Direct, false));
        assert!(app.replace_all(&rows).is_empty(), "there is no name to take over");
        app.found.as_mut().unwrap().remove(0);
        assert_eq!(app.swap_rows()[0].2, Relation::Partial);
    }

    #[test]
    fn a_row_covers_only_the_programs_its_app_was_suggested_for() {
        let mut app = opened();
        let os = app.host.platform.os;
        let runs = |a: &&App| a.manifest.kind == Kind::Application && a.supports(os);
        let mut ids = app.index.apps.iter().filter(runs).map(|a| a.id().to_string());
        let (first, second) = (ids.next().unwrap(), ids.next().unwrap());
        drop(ids);
        let found = |name: &str, alternatives: &[(&String, Relation)]| Found {
            incumbent: name.into(),
            path: format!("/usr/bin/{name}"),
            commands: vec![name.into()],
            alternatives: alternatives
                .iter()
                .map(|(id, rel)| (id.to_string(), *rel, None))
                .collect(),
            partial: Vec::new(),
        };
        // The second app also replaces grep, but the first is suggested there.
        app.found = Some(vec![
            found("grep", &[(&first, Relation::Direct), (&second, Relation::Direct)]),
            found("winget", &[(&second, Relation::Partial)]),
        ]);
        let rows = app.swap_rows();
        let seen: Vec<_> = rows
            .iter()
            .map(|(old, a, rel, _)| (old.as_str(), a.id(), *rel))
            .collect();
        assert_eq!(
            seen,
            [
                ("grep", first.as_str(), Relation::Direct),
                ("winget", second.as_str(), Relation::Partial),
            ]
        );
        assert_eq!(app.replace_all(&rows), [first]);
    }

    #[test]
    fn replace_all_does_not_take_over_a_program_it_only_partly_replaces() {
        let mut app = opened();
        let os = app.host.platform.os;
        let runs = |a: &&App| a.manifest.kind == Kind::Application && a.supports(os);
        let mut ids = app.index.apps.iter().filter(runs).map(|a| a.id().to_string());
        let (first, second) = (ids.next().unwrap(), ids.next().unwrap());
        drop(ids);
        let found = |name: &str, commands: &[&str], alternatives: &[(&String, Relation)]| Found {
            incumbent: name.into(),
            path: format!("/usr/bin/{name}"),
            commands: commands.iter().map(|c| c.to_string()).collect(),
            alternatives: alternatives
                .iter()
                .map(|(id, rel)| (id.to_string(), *rel, None))
                .collect(),
            partial: Vec::new(),
        };
        // The second app is suggested only for UniGetUI, which has no command,
        // but the name it would take over is winget's.
        app.found = Some(vec![
            found("UniGetUI", &[], &[(&second, Relation::Direct)]),
            found(
                "winget",
                &["winget"],
                &[(&first, Relation::Direct), (&second, Relation::Partial)],
            ),
        ]);
        let rows = app.swap_rows();
        let (old, a, rel, _) = &rows[0];
        assert_eq!(
            (old.as_str(), a.id(), *rel),
            ("UniGetUI", second.as_str(), Relation::Direct)
        );
        assert_eq!(app.old_names(&second), ["winget"]);
        assert_eq!(app.replace_all(&rows), [first]);
    }

    #[test]
    fn logos_are_loaded_once_per_url() {
        let mut app = opened();
        let urls: std::collections::HashSet<_> = app.index.apps.iter().filter_map(|a| a.meta.icon.clone()).collect();
        // Starting asked for every logo, once each.
        assert_eq!(app.icons.len(), urls.len());
        app.icons.clear();
        assert_eq!(app.load_icons().units(), 1);
        assert_eq!(app.icons.len(), urls.len(), "one entry for each distinct logo");
        // A new index naming the same logos does not load them again.
        assert_eq!(app.load_icons().units(), 0);
    }

    /// An automatic update that could not be planned is not dropped silently.
    #[test]
    fn a_failed_automatic_update_plan_is_shown() {
        let mut app = opened();
        let _ = app.update(Message::AutoPlans(vec![Err("Foo: the release was pulled".into())]));
        let (msg, error) = app.notice.clone().expect("a notice about the failed update");
        assert!(msg.contains("Foo: the release was pulled"), "{msg}");
        assert!(error);
    }

    #[test]
    fn a_pulled_app_is_refused_with_its_date_as_the_window_writes_it() {
        let mut app = opened();
        let id = app.index.apps[0].id().to_string();
        Arc::make_mut(&mut app.index)
            .blocked
            .push(rustyard_core::policy::Block {
                app: id.clone(),
                versions: Vec::new(),
                sha256: Vec::new(),
                reason: "Compromised.".into(),
                date: "2026-12-17".into(),
            });
        let error = app.planner()(app.index.app(&id).unwrap()).unwrap_err();
        assert!(
            error.ends_with("was pulled from Rustyard on Dec 17, 2026: Compromised."),
            "{error}"
        );
    }

    /// Plan errors end with a period; the notice must not read "..".
    #[test]
    fn a_failed_plan_notice_has_no_double_period() {
        let msg =
            auto_update_notice(&["Foo: Foo was installed with Homebrew, which is not available on this computer."]);
        assert!(!msg.contains(".."), "{msg}");
    }

    #[test]
    fn no_plans_no_notice() {
        let mut app = opened();
        let _ = app.update(Message::AutoPlans(vec![]));
        assert!(app.notice.is_none());
    }

    fn auto_update_notice(errs: &[&str]) -> String {
        let mut app = opened();
        let _ = app.update(Message::AutoPlans(errs.iter().map(|e| Err(e.to_string())).collect()));
        app.notice.clone().expect("notice").0
    }

    /// Pulled-release reasons are free text: they may end in "!", "?" or a newline.
    #[test]
    fn a_pulled_reason_keeps_its_own_ending() {
        for reason in [
            "Compromised.\n",
            "Do not install this!",
            "Is this malware? Yes.",
            "Why was this listed?",
        ] {
            let e = format!("Foo: Foo v1.4.0 was pulled from Rustyard on 2026-12-17: {reason}");
            let msg = auto_update_notice(&[&e]);
            assert!(
                !msg.contains('\n') && !msg.contains("!.") && !msg.contains("?.") && !msg.ends_with(".."),
                "{msg:?}"
            );
            assert!(msg.ends_with(['.', '!', '?']), "{msg:?}");
        }
    }

    /// Text inside an error is never cut.
    #[test]
    fn dots_inside_an_error_are_kept() {
        let msg = auto_update_notice(&["Foo: Foo 1.2.3 failed: see https://example.com/a.b."]);
        assert!(msg.contains("Foo 1.2.3 failed: see https://example.com/a.b"), "{msg}");
    }
}

#[cfg(test)]
mod notice_tests;
