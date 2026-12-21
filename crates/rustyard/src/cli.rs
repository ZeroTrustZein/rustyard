use clap::{Parser, Subcommand};
use rustyard_core::config::Config;
use rustyard_core::features::{CATEGORIES, Feature, Source};
use rustyard_core::install::{self, Action, Host, Installed, Plan, Progress};
use rustyard_core::manifest::{Kind, Relation};
use rustyard_core::paths::Paths;
use rustyard_core::pkgmgr::{Manager, Task};
use rustyard_core::platform::Os;
use rustyard_core::receipts::{self, Method};
use rustyard_core::registry::{self, Index};
use rustyard_core::search::LicenseFamily;
use rustyard_core::wording::{self, and_list};
use rustyard_core::{Result, api, bail, oxidize, pathenv, replace, search, self_install, self_update, version};
use std::collections::BTreeSet;
use std::io::{IsTerminal, Write};
use std::sync::Mutex;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "https://github.com/rustyardorg/rustyard";

/// Features one search may need, or leave out.
pub(crate) const MOST_NEEDED: usize = 10;
pub(crate) const MOST_COMPARED_APPS: usize = 8;
pub(crate) const MOST_COMPARED_FEATURES: usize = 30;
const EDITION: self_update::Edition = if cfg!(feature = "gui") {
    self_update::Edition::App
} else {
    self_update::Edition::Cli
};

#[derive(Parser)]
#[command(name = "rustyard", version, about = "There's a Rust alternative for that.")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Search applications, or what they replace ("vscode", "grep").
    Search {
        query: Vec<String>,
        /// Print the results as JSON, for scripts and AI agents.
        #[arg(long)]
        json: bool,
        /// Only desktop apps with a window.
        #[arg(long, conflicts_with = "no_gui")]
        gui: bool,
        /// Only apps without a window: terminal tools, services and libraries.
        #[arg(long)]
        no_gui: bool,
        /// Only apps Rustyard can install on this computer.
        #[arg(long)]
        os_only: bool,
        /// Only this kind of project: application, library or framework.
        #[arg(long, value_parser = parse_kind)]
        kind: Option<Kind>,
        /// Only apps under this family of license: permissive (MIT, Apache-2.0, BSD...) or copyleft (GPL, AGPL, MPL...).
        #[arg(long, value_parser = parse_license)]
        license: Option<LicenseFamily>,
        /// Only apps known to have this feature ("splits", "vi mode"). Repeat it or separate with commas.
        #[arg(long, value_delimiter = ',')]
        need: Vec<String>,
        /// Leave out apps known to have this feature. Apps no claim speaks of stay.
        #[arg(long, value_delimiter = ',')]
        without: Vec<String>,
        /// With --need, also list apps no claim speaks of for it, after the rest.
        #[arg(long)]
        include_unknown: bool,
    },
    /// Show how search reads words as features ("terminal with gpu and splits").
    Resolve {
        words: Vec<String>,
        /// Print the reading as JSON, for scripts and AI agents.
        #[arg(long)]
        json: bool,
    },
    /// List the features apps can be searched and compared by.
    Features {
        /// Only features for this category, such as terminal.
        #[arg(long)]
        category: Option<String>,
        /// Print the features as JSON, for scripts and AI agents.
        #[arg(long)]
        json: bool,
    },
    /// Compare 2 to 8 applications feature by feature.
    Compare {
        #[arg(required = true)]
        apps: Vec<String>,
        /// Only this feature. Repeat it or separate with commas.
        #[arg(long, alias = "features", value_delimiter = ',')]
        feature: Vec<String>,
        /// Print the comparison as JSON, for scripts and AI agents.
        #[arg(long)]
        json: bool,
    },
    /// Show details about an application.
    Info {
        app: String,
        /// Print the details as JSON, for scripts and AI agents.
        #[arg(long)]
        json: bool,
    },
    /// Install an application next to what you already have.
    Install {
        app: String,
        /// Do not ask for confirmation.
        #[arg(short, long)]
        yes: bool,
    },
    /// Install an application and let it take over the old program's name in
    /// your terminals ("rustyard replace eza" makes `ls` open eza).
    Replace {
        app: String,
        /// Make the old name stop working instead of opening the new app.
        #[arg(long)]
        retire: bool,
        /// Do not ask for confirmation.
        #[arg(short, long)]
        yes: bool,
    },
    /// Undo `replace`: the old name opens the original program again.
    Restore { app: String },
    /// Update installed applications, or Rustyard itself ("rustyard update
    /// rustyard").
    Update {
        app: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(short, long)]
        yes: bool,
        /// Only apps with auto-update on, and only updates that can run
        /// unattended (verified, portable, no admin rights). For schedulers.
        #[arg(long)]
        auto: bool,
    },
    /// Turn automatic updates on or off for an application, or list them.
    AutoUpdate {
        app: Option<String>,
        /// Turn it off instead.
        #[arg(long)]
        off: bool,
    },
    /// Choose how applications are installed: `direct`, or a package manager
    /// on this computer such as `winget`. Without a choice, show it.
    InstallWith { choice: Option<String> },
    /// Remove an application Rustyard installed.
    Uninstall {
        app: String,
        #[arg(short, long)]
        yes: bool,
    },
    /// List installed applications.
    List {
        /// Print the list as JSON, for scripts and AI agents.
        #[arg(long)]
        json: bool,
    },
    /// Find software on this computer that has a Rust alternative.
    Oxidize,
    /// Download the latest registry.
    Sync,
    /// Show where programs are installed and whether that is on PATH.
    Path {
        /// Add the directory to your PATH.
        #[arg(long)]
        add: bool,
    },
    /// Serve the Model Context Protocol on stdin and stdout, so AI agents
    /// (Claude Code, Codex, Cursor) can search and install through Rustyard.
    Mcp,
    /// Install or remove Rustyard itself.
    #[command(name = "self", subcommand)]
    SelfCmd(SelfCommand),
    /// Open the graphical interface (the default with no command).
    Gui,
}

#[derive(Subcommand)]
pub enum SelfCommand {
    /// Install this copy of Rustyard for your user on Windows: a fixed folder,
    /// the Start menu, Installed apps and PATH.
    Install,
    /// Remove Rustyard installed with `self install`. The apps it installed
    /// stay unless you pass --apps.
    Uninstall {
        /// Also uninstall the apps Rustyard installed, except those that came
        /// with an installer of their own: remove these under Installed apps.
        /// Invalid receipts stop removal before it starts.
        #[arg(long)]
        apps: bool,
    },
}

/// `rustyard self install`, also run by the setup program: what was done.
pub(crate) fn install_self(paths: &Paths) -> Result<self_install::Installed> {
    let Some(exe) = self_update::this_program() else {
        bail!("cannot find where Rustyard is installed");
    };
    self_install::install(paths, VERSION, &exe)
}

fn uninstall_receipts(paths: &Paths) -> Result<Vec<receipts::Receipt>> {
    let (apps, bad) = receipts::scan(paths);
    if !bad.is_empty() {
        if bad.contains(&paths.receipts) {
            bail!(
                "Nothing was removed. Check access to the receipts folder {} and retry.",
                paths.receipts.display()
            );
        }
        let files = bad
            .iter()
            .map(|p| match receipts::misfiled_hint(p) {
                Some(hint) => format!("{} ({hint})", p.display()),
                None => p.display().to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n  ");
        bail!(
            "Nothing was removed. Check these installation receipts before retrying:\n  {files}\nFor a damaged receipt, reinstall the app to keep a .toml.bad backup, or move the file outside the receipts folder. Rustyard cannot uninstall an app without its receipt.\nTo remove only Rustyard and keep all apps, omit --apps."
        );
    }
    Ok(apps)
}

/// Needs neither the registry nor the network.
fn run_self(cmd: SelfCommand) -> Result<()> {
    let paths = Paths::detect()?;
    match cmd {
        SelfCommand::Install => {
            let done = install_self(&paths)?;
            for s in done.steps {
                println!("{s}");
            }
            println!("Open Rustyard from the Start menu, or run `rustyard` in a new terminal.");
        }
        SelfCommand::Uninstall { apps } => {
            // `println!` ends Rustyard when the output is closed, which must not
            // be before everything is gone.
            let say = |line: String| drop(writeln!(std::io::stdout(), "{line}"));
            let mut failed = 0;
            let mut names_left = false;
            if apps {
                let (mut notes, mut again, mut first) = (Vec::new(), Vec::new(), Vec::new());
                for r in uninstall_receipts(&paths)? {
                    match install::remove(&r, &paths, true) {
                        Ok(out) => {
                            let had_names = replace::has_names(&paths, &r);
                            if let (_, Some(note)) = install::give_back_names(&r, &paths, false) {
                                again.push((r.clone(), had_names));
                                first.push(note);
                            }
                            say(format!("{} uninstalled ({} items removed).", r.name, out.removed.len()));
                            for k in out.kept {
                                let k = k.display();
                                say(format!("  left in place, because it is not Rustyard's: {k}"));
                            }
                            if let Some(m) = out.message {
                                say(format!("  {m}"));
                            }
                        }
                        Err(e) => {
                            failed += 1;
                            let _ = writeln!(std::io::stderr(), "{}: {e}", r.name);
                        }
                    }
                }
                // Once more, as no later start of Rustyard repairs what is left,
                // and a later app may have made the first note untrue.
                let mut told = false;
                for (r, had_names) in again {
                    let (left, note) = install::give_back_names(&r, &paths, false);
                    names_left |= left;
                    let given_back = replace::uninstall_note(&paths, &r.name);
                    // With no name left, what still fails is the same for every
                    // app by now.
                    if !left && note.is_some() && note != given_back && std::mem::replace(&mut told, true) {
                        continue;
                    }
                    // The first try may have taken out all it could.
                    notes.extend(note.or(given_back.filter(|_| had_names)));
                }
                notes.extend(replace::clear_lines(&paths, &first, &notes));
                for (i, note) in notes.iter().enumerate() {
                    if !notes[..i].contains(note) {
                        say(note.clone());
                    }
                }
            }
            for s in self_install::uninstall(&paths)? {
                say(s);
            }
            let apps = (failed > 0).then(|| format!("{failed} app(s) could not be uninstalled"));
            let names = names_left.then(|| "some old names may be left".to_string());
            if let Some(why) = [apps, names]
                .into_iter()
                .flatten()
                .reduce(|a, b| format!("{a}, and {b}"))
            {
                bail!("{why}; see above.");
            }
        }
    }
    Ok(())
}

pub(crate) struct Ctx {
    pub(crate) paths: Paths,
    pub(crate) config: Config,
    pub(crate) host: Host,
    pub(crate) index: Index,
    /// What to tell the user once: the settings could not be read.
    pub(crate) notice: Option<String>,
}

impl Ctx {
    fn new() -> Result<Ctx> {
        Ctx::with_paths(Paths::detect()?)
    }

    pub(crate) fn with_paths(paths: Paths) -> Result<Ctx> {
        let (config, notice) = Config::load_noting(&paths);
        let host = Host::detect().ok_or_else(|| rustyard_core::Error::new("unsupported operating system"))?;
        let index = registry::load(&paths, &config.registry_url);
        Ok(Ctx {
            paths,
            config,
            host,
            index,
            notice,
        })
    }

    /// Refresh the registry before operations that install software.
    /// Offline is fine: the cached registry is used.
    pub(crate) fn sync(&mut self, quiet: bool) {
        match registry::sync(&self.paths, &self.config.registry_url, &self.index) {
            Ok(registry::SyncOutcome::Updated(i)) => {
                if !quiet {
                    println!("Registry updated ({} applications).", i.apps.len());
                }
                self.index = i;
            }
            Ok(registry::SyncOutcome::Unchanged) => {
                if !quiet {
                    println!("Registry is up to date.");
                }
            }
            Err(e) => eprintln!("note: using the cached registry ({e})"),
        }
        self.warn_pulled();
    }

    fn warn_pulled(&self) {
        let installed = receipts::load_all(&self.paths);
        for (r, b) in self.index.blocked_installs(&installed) {
            eprintln!(
                "warning: {} {} was pulled from Rustyard on {}: {} Remove it with `rustyard uninstall {}`.",
                r.name,
                version::display(&r.version),
                b.date,
                b.reason,
                r.id
            );
        }
    }

    pub(crate) fn app(&self, name: &str) -> Result<&registry::App> {
        resolve(&self.index, name, self.host.platform.os)
    }

    /// The id an installed app's receipt is stored under. Accepts the same
    /// names as `install` (display name, binary).
    pub(crate) fn installed_id(&self, name: &str) -> String {
        installed_id(&self.paths, &self.index, name, self.host.platform.os)
    }
}

fn resolve<'a>(index: &'a Index, name: &str, os: Os) -> Result<&'a registry::App> {
    if let Some(a) = index.app(name) {
        return Ok(a);
    }
    let norm = registry::normalize(name);
    if let Some(a) = index
        .apps
        .iter()
        .find(|a| registry::normalize(&a.manifest.name) == norm || a.manifest.binaries.iter().any(|b| b == name))
    {
        return Ok(a);
    }
    match search::search(index, name, Some(os)).first() {
        Some(h) => bail!("no application called `{name}`. Did you mean `{}`?", h.app.id()),
        None => bail!("no application called `{name}`"),
    }
}

fn installed_id(paths: &Paths, index: &Index, name: &str, os: Os) -> String {
    // An installed app's own id comes first: it may have left the registry,
    // and its id may be the name of another app's program.
    if receipts::load(paths, name).is_some() {
        return name.to_string();
    }
    resolve(index, name, os).map_or_else(|_| name.to_string(), |a| a.id().to_string())
}

/// The user's answer. Fails when nobody can give one, as a script would take
/// "no" for done.
fn confirm(question: &str, yes: bool) -> Result<bool> {
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        bail!("{question} Refusing without confirmation; pass --yes.");
    }
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    Ok(std::io::stdin().read_line(&mut s).is_ok() && matches!(s.trim().to_lowercase().as_str(), "y" | "yes"))
}

/// Counts the updates that failed, after saying why, so that the rest still run.
#[derive(Default)]
struct Failed(usize);

impl Failed {
    fn add(&mut self, name: &str, why: &rustyard_core::Error) {
        self.0 += 1;
        // `eprintln!` would end Rustyard when nobody reads its errors.
        let _ = writeln!(std::io::stderr(), "{name}: {why}");
    }

    fn check(self) -> Result<()> {
        if self.0 > 0 {
            bail!("{} app(s) could not be updated; see above.", self.0);
        }
        Ok(())
    }
}

fn progress(p: Progress) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    match p {
        Progress::Download { done, total } => {
            let last = LAST.load(Ordering::Relaxed);
            if done < last {
                LAST.store(0, Ordering::Relaxed);
            } else if done - last < 512 * 1024 && done != total {
                return;
            }
            LAST.store(done, Ordering::Relaxed);
            if total > 0 {
                eprint!(
                    "\r  downloading {:>5.1} / {:.1} MB",
                    done as f64 / 1e6,
                    total as f64 / 1e6
                );
            } else {
                eprint!("\r  downloading {:>5.1} MB", done as f64 / 1e6);
            }
        }
        Progress::Verify => eprintln!("\n  verifying checksum"),
        Progress::Extract => eprintln!("  extracting"),
        Progress::Install => eprintln!("  installing"),
        Progress::Run(cmd) => eprintln!("  running: {cmd}"),
        // The command shares the terminal and prints there itself.
        Progress::Output(_) | Progress::Failed(_) => {}
    }
}

/// One line of progress for downloads that run at the same time. Silent while
/// an app is put in place, so that the two never mix in the terminal.
struct Meter {
    done: Vec<u64>,
    /// 0 when a size is not known.
    total: u64,
    drawn: Option<u64>,
    held: bool,
}

impl Meter {
    fn new(plans: &[&Plan]) -> Meter {
        let sizes: Option<Vec<u64>> = plans
            .iter()
            .filter_map(|p| match p.action {
                Action::Download { size, .. } => Some((size > 0).then_some(size)),
                Action::Package { .. } => None,
            })
            .collect();
        Meter {
            done: vec![0; plans.len()],
            total: sizes.map_or(0, |s| s.iter().sum()),
            drawn: None,
            held: false,
        }
    }

    fn moved(&mut self, i: usize, done: u64, out: &mut dyn Write) {
        self.done[i] = done;
        let sum: u64 = self.done.iter().sum();
        let small = |drawn: u64| sum == drawn || (sum.abs_diff(drawn) < 512 * 1024 && sum != self.total);
        if self.held || self.drawn.is_some_and(small) {
            return;
        }
        self.drawn = Some(sum);
        let mb = sum as f64 / 1e6;
        let _ = match self.total {
            0 => write!(out, "\r  downloading {mb:>5.1} MB"),
            total => write!(out, "\r  downloading {mb:>5.1} / {:.1} MB", total as f64 / 1e6),
        };
    }

    fn hold(&mut self, out: &mut dyn Write) {
        self.held = true;
        if self.drawn.take().is_some() {
            let _ = writeln!(out);
        }
    }
}

/// Downloads the approved updates together and installs them one by one.
fn update_each(ctx: &Ctx, jobs: &[(Plan, &registry::App)], failed: &mut Failed) {
    let plans: Vec<&Plan> = jobs.iter().map(|(p, _)| p).collect();
    let meter = Mutex::new(Meter::new(&plans));
    let meter = || meter.lock().unwrap_or_else(|e| e.into_inner());
    let report = |i| {
        move |p| {
            if let Progress::Download { done, .. } = p {
                meter().moved(i, done, &mut std::io::stderr());
            }
        }
    };
    install::fetch_ahead(&plans, &ctx.paths, report, |i, download| {
        let (plan, app) = &jobs[i];
        meter().hold(&mut std::io::stderr());
        let done = download.and_then(|d| {
            if jobs.len() > 1 {
                println!("{}", version::titled(&plan.name, &plan.version));
            }
            install::complete(plan, app, &ctx.host, &ctx.paths, d, true, &mut |p| match p {
                Progress::Verify => eprintln!("  verifying checksum"),
                p => progress(p),
            })
        });
        match done {
            Ok(done) => say_installed(ctx, plan, done, false, "Update"),
            Err(e) => failed.add(&plan.name, &e),
        }
        meter().held = false;
    });
}

/// The newer Rustyard this copy can get now.
fn own_offer(ctx: &Ctx) -> Option<self_update::Release> {
    let managed = self_update::this_program().and_then(|exe| self_update::managed_elsewhere(&exe));
    self_update::offered(&ctx.index, VERSION, managed.as_ref())
}

fn update_self(ctx: &Ctx, yes: bool, auto: bool) -> Result<()> {
    let exe = self_update::this_program();
    let managed = exe.as_deref().and_then(self_update::managed_elsewhere);
    let Some(release) = self_update::offered(&ctx.index, VERSION, managed.as_ref()) else {
        if self_update::available(&ctx.index, VERSION).is_some() {
            println!("Rustyard {VERSION} is the newest version Homebrew has.");
        } else {
            println!("Rustyard {VERSION} is the newest version.");
        }
        return Ok(());
    };
    let new = version::display(&release.version);
    if let Some(m) = managed.filter(|m| m.package.is_none()) {
        if auto {
            println!("Rustyard {VERSION} → {new}. {}", m.sentence());
            return Ok(());
        }
        bail!("Rustyard {VERSION} → {new}. {}", m.sentence());
    }
    println!("Rustyard {VERSION} → {new}");
    if !confirm("Update Rustyard?", yes)? {
        return Ok(());
    }
    let Some(exe) = exe else {
        bail!("cannot find where Rustyard is installed");
    };
    let now = self_update::update(
        &release,
        EDITION,
        ctx.host.platform,
        &exe,
        &ctx.paths,
        true,
        &mut progress,
    )?;
    println!("Rustyard updated to {now}.");
    Ok(())
}

fn install_one(ctx: &Ctx, id: &str, yes: bool, verb: &str) -> Result<bool> {
    let app = ctx.app(id)?;
    let installed = receipts::load(&ctx.paths, app.id());
    let plan = install::plan_for(app, &ctx.host, &ctx.config, installed.as_ref(), &ctx.index.blocked)?;
    if !approve(app, &plan, yes, verb)? {
        return Ok(false);
    }
    let done = install::execute(&plan, app, &ctx.host, &ctx.paths, true, &mut progress)?;
    say_installed(ctx, &plan, done, installed.is_none(), verb);
    Ok(true)
}

/// Says what `plan` does and asks whether to go on.
fn approve(app: &registry::App, plan: &Plan, yes: bool, verb: &str) -> Result<bool> {
    println!("{}", version::titled(&app.manifest.name, &plan.version));
    println!("  {}", plan.summary());
    if let Some(cmd) = plan.command() {
        println!("  Command: {cmd}");
        println!("  {}", plan.verification.explain());
    } else {
        println!("  {}", plan.verification.label());
    }
    if let Some(n) = app.unofficial_note() {
        println!("  {n}");
    }
    if let Some(n) = app.partial_rust_note() {
        println!("  {n}");
    }
    for n in plan.new_project_warning(app) {
        println!("  {n}");
    }
    for n in &plan.notes {
        println!("  note: {n}");
    }
    if plan.elevated {
        println!("  The system will ask for an administrator password.");
    }
    let question = if plan.adopts() {
        format!("Let Rustyard manage {}?", app.manifest.name)
    } else {
        format!("{verb} {}?", app.manifest.name)
    };
    confirm(&question, yes)
}

fn say_installed(ctx: &Ctx, plan: &Plan, done: Installed, new: bool, verb: &str) {
    let Installed { receipt: r, note } = done;
    warn_of(note);
    let first = new && !matches!(r.method, Method::Assisted { .. });
    if let Method::Package { manager, .. } = &r.method {
        if plan.adopts() {
            println!(
                "Rustyard now manages {} {}, through {}.",
                r.name,
                version::display(&r.version),
                manager.label()
            );
        } else {
            println!("{} is installed and up to date in {}.", r.name, manager.label());
        }
        if first {
            ask_for_a_star(ctx);
        }
        return;
    }
    println!(
        "{} {} {}.",
        r.name,
        version::display(&r.version),
        if verb == "Update" { "updated" } else { "installed" }
    );
    if let Some(behind) = install::behind(&r, &plan.version) {
        println!("  {behind}");
    }
    println!("  {}", r.verification.label());
    if !r.verification.is_verified() {
        println!("  {}", r.verification.explain());
    }
    if !r.executables.is_empty() {
        let names: Vec<String> = r
            .executables
            .iter()
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        println!("  Run it with: {}", names.join(", "));
        if !pathenv::bin_on_path(&ctx.paths) {
            println!(
                "  {} is not on your PATH yet; run `rustyard path --add`.",
                ctx.paths.bin.display()
            );
        }
    }
    if let Method::Assisted { .. } = r.method {
        println!("  Finish the installation in the installer window that opened.");
    }
    if first {
        ask_for_a_star(ctx);
    }
}

/// Prints an install's note. The install worked; only the old names are behind.
fn warn_of(note: Option<String>) {
    if let Some(n) = note {
        eprintln!("warning: {n}");
    }
}

fn ask_for_a_star(ctx: &Ctx) {
    if !std::io::stdout().is_terminal() {
        return;
    }
    let mut config = Config::load(&ctx.paths);
    if config.star_asked {
        return;
    }
    config.star_asked = true;
    if config.save(&ctx.paths).is_ok() {
        println!("\nIf Rustyard saved you time, a star on GitHub helps more people find it: {REPO}");
    }
}

pub fn run(cmd: Command) -> Result<()> {
    let cmd = match cmd {
        Command::SelfCmd(s) => return run_self(s),
        cmd => cmd,
    };
    let mut ctx = Ctx::new()?;
    // The MCP server tells the agent in its first answer instead.
    if let Some(notice) = ctx.notice.as_ref().filter(|_| !matches!(cmd, Command::Mcp)) {
        eprintln!("warning: {notice}");
    }
    // Best effort and silent: it is not what the user asked for, and stdout
    // carries the protocol for `mcp`.
    if replace::behind(&ctx.paths) {
        let _ = replace::sync(&ctx.paths);
    }
    match cmd {
        Command::Gui | Command::SelfCmd(_) => unreachable!(),
        Command::Mcp => return crate::mcp::serve(ctx),
        Command::Search {
            query,
            json,
            gui,
            no_gui,
            os_only,
            kind,
            license,
            need,
            without,
            include_unknown,
        } => {
            let index = &ctx.index;
            for (flag, names) in [("--need", &need), ("--without", &without)] {
                if names.len() > search::MOST_FEATURES {
                    bail!("{flag} takes at most {} features", search::MOST_FEATURES);
                }
            }
            let (need, without) = search::needs(index, &need, &without)
                .map_err(|e| rustyard_core::Error::new(with_hint(e, "`rustyard features` lists them all.")))?;
            let query = search::Query {
                text: query.join(" "),
                os: Some(ctx.host.platform.os),
                filter: search::Filter {
                    os: os_only.then_some(ctx.host.platform.os),
                    gui: (gui || no_gui).then_some(gui),
                    kind,
                    license,
                },
                category: None,
                need,
                without,
                include_unknown,
            };
            let found = search::find(index, &query);
            if json {
                let items = found
                    .hits
                    .iter()
                    .map(|h| api::found_result(index, h, &found, &query))
                    .collect();
                let mut v = serde_json::json!(api::List::new(index, items));
                v["features"] = serde_json::json!(api::features_asked(index, &found, &query));
                return print_json(&v);
            }
            let installed = receipts::load_all(&ctx.paths);
            for line in ranking_lines(&found, &query) {
                println!("{line}");
            }
            if found.hits.is_empty() {
                println!("{}", nothing_found(index, &query));
            }
            for h in found.hits.iter().take(20) {
                let a = h.app;
                let mut tags = Vec::new();
                if let Some(c) = api::found_result(index, h, &found, &query).coverage {
                    tags.push(coverage_tag(index, &c));
                }
                if let Some((name, rel)) = &h.replaces {
                    tags.push(format!("{} for {name}", rel.label().to_lowercase()));
                }
                if !a.supports(ctx.host.platform.os) && a.manifest.kind == rustyard_core::manifest::Kind::Application {
                    tags.push(format!("not available for {}", ctx.host.platform.os.label()));
                }
                if a.manifest.kind != rustyard_core::manifest::Kind::Application {
                    tags.push(a.manifest.kind.label().to_lowercase());
                }
                if a.unofficial().is_some() {
                    tags.push("unofficial".into());
                }
                if a.partial_rust() {
                    tags.push("partly Rust".into());
                }
                if installed.iter().any(|r| r.id == a.id()) {
                    tags.push("installed".into());
                }
                println!(
                    "{:<14} {:<55} {:>7}★  {}",
                    a.id(),
                    truncate(a.description(), 55),
                    a.meta.stars,
                    tags.join(", ")
                );
            }
            if let Some(line) = unknown_line(index, &found, &query) {
                println!("{line}");
            }
        }
        Command::Resolve { words, json } => {
            let resolution = api::resolve(&ctx.index, &words.join(" "));
            if json {
                return print_json(&resolution);
            }
            for line in resolution_lines(&resolution) {
                println!("{line}");
            }
        }
        Command::Features { category, json } => {
            let category = category
                .as_deref()
                .filter(|c| !c.trim().is_empty())
                .map(category_named)
                .transpose()
                .map_err(rustyard_core::Error::new)?;
            let features = api::features_for(&ctx.index, category);
            if json {
                return print_json(&api::List::new(&ctx.index, features));
            }
            for line in feature_table(&features) {
                println!("{line}");
            }
        }
        Command::Compare { apps, feature, json } => {
            let apps = compared_apps(&ctx, &apps)?;
            let ids = features_named(&ctx.index, &feature, "--feature", MOST_COMPARED_FEATURES)?;
            let features: Vec<_> = ids.iter().filter_map(|id| ctx.index.feature(id)).collect();
            let comparison = api::compare(&ctx.index, &apps, &features);
            if json {
                return print_json(&comparison);
            }
            for line in comparison_table(&comparison) {
                println!("{line}");
            }
        }
        Command::Info { app, json } => {
            let a = ctx.app(&app)?;
            if json {
                return print_json(&local_detail(&ctx, a));
            }
            println!("{} ({})", a.manifest.name, a.manifest.kind.label());
            println!("  {}", a.description());
            if let Some(n) = a.unofficial_note() {
                println!("  {n}");
            }
            if let Some(n) = a.partial_rust_note() {
                println!("  {n}");
            }
            for n in [
                a.verified_build_note(),
                a.unverified_build_note(),
                a.large_repo_note(),
                a.advisories_note(),
            ]
            .into_iter()
            .flatten()
            {
                println!("  {n}");
            }
            println!("  Repository: {}", a.manifest.repository);
            if let Some(v) = &a.meta.latest_version {
                println!("  Latest:     {}", version::display(v));
            }
            if let Some(l) = &a.meta.license {
                println!("  License:    {l}");
            }
            println!(
                "  Stars:      {}   Rust: {}% of code",
                a.meta.stars, a.meta.rust_percent
            );
            let p: Vec<_> = a.meta.platforms.iter().map(|o| o.label()).collect();
            println!("  Platforms:  {}", if p.is_empty() { "–".into() } else { p.join(", ") });
            if let Some(tested) = a.tested_summary() {
                println!("  Checked:    {tested}");
            }
            for alt in &a.manifest.alternatives_to {
                println!(
                    "  Replaces:   {} ({}){}",
                    ctx.index.incumbent_name(alt.name()),
                    alt.relation().label().to_lowercase(),
                    alt.notes_with_check().map(|n| format!(" – {n}")).unwrap_or_default()
                );
            }
            let managers: Vec<String> = a
                .manifest
                .managers()
                .into_iter()
                .map(|m| {
                    let here = if ctx.host.has(m) { " (on this computer)" } else { "" };
                    format!("{}{here}", m.label())
                })
                .collect();
            if !managers.is_empty() {
                println!("  Also from:  {}", managers.join(", "));
            }
            let installed = receipts::load(&ctx.paths, a.id());
            let step = if installed.is_some() { "Update: " } else { "Install:" };
            match install::plan_for(a, &ctx.host, &ctx.config, installed.as_ref(), &ctx.index.blocked) {
                Ok(p) => {
                    println!("  {step}    {} ({})", p.summary(), p.verification.label());
                    for n in &p.notes {
                        println!("              {n}");
                    }
                }
                Err(e) => println!("  {step}    {e}"),
            }
            for line in feature_lines(&ctx.index, a) {
                println!("{line}");
            }
        }
        Command::Install { app, yes } => {
            ctx.sync(true);
            let id = ctx.app(&app)?.id().to_string();
            if let Some(r) = receipts::load(&ctx.paths, &id) {
                println!(
                    "{} is already installed. Use `rustyard update {id}`.",
                    version::titled(&r.name, &r.version)
                );
                return Ok(());
            }
            install_one(&ctx, &id, yes, "Install")?;
        }
        Command::Replace { app, retire, yes } => {
            ctx.sync(true);
            let app = ctx.app(&app)?;
            let found = oxidize::scan(&ctx.index);
            let matches: Vec<_> = found
                .iter()
                .filter_map(|f| {
                    let (_, rel, note) = f.alternatives.iter().find(|(a, ..)| a.id() == app.id())?;
                    Some((f, *rel, *note))
                })
                .collect();
            let names = replace::names(matches.iter().map(|(f, rel, _)| (*rel, f.commands.as_slice())));
            if names.is_empty() {
                bail!(
                    "nothing {} replaces was found on this computer. Use `rustyard install {}`.",
                    app.manifest.name,
                    app.id()
                );
            }
            let old = names.join(", ");
            if receipts::load(&ctx.paths, app.id()).is_none() {
                // The app's own receipt is written anew by the install.
                let own = ctx.paths.receipts.join(format!("{}.toml", app.id()));
                if receipts::unreadable(&ctx.paths).iter().any(|f| *f != own) {
                    replace::refuse_while_unreadable(&ctx.paths)?;
                }
                if !install_one(&ctx, app.id(), yes, "Install")? {
                    return Ok(());
                }
            }
            for (f, rel, note) in &matches {
                if f.commands.iter().any(|c| names.contains(c)) && (*rel == Relation::Partial || note.is_some()) {
                    println!(
                        "  {}: {}",
                        f.incumbent.name,
                        note.unwrap_or("it covers only part of what the old program does.")
                    );
                }
            }
            let (mode, question) = if retire {
                (
                    replace::Mode::Retire,
                    format!("Make {old} stop working in your terminals?"),
                )
            } else {
                (
                    replace::Mode::Redirect,
                    format!("Make {old} open {} in your terminals?", app.manifest.name),
                )
            };
            println!(
                "  The old program stays installed. Undo with `rustyard restore {}`.",
                app.id()
            );
            if confirm(&question, yes)? {
                println!("{}", replace::apply(&ctx.paths, app, &names, mode)?);
            }
        }
        Command::Restore { app } => {
            println!("{}", replace::restore(&ctx.paths, &ctx.installed_id(&app))?);
        }
        Command::InstallWith { choice: None } => {
            println!(
                "Apps are installed with: {}",
                ctx.config.install_with.map_or("direct download", Manager::label)
            );
            let keys: Vec<&str> = Manager::tools(ctx.host.managers()).iter().map(|m| m.key()).collect();
            println!(
                "You can choose: direct{}",
                keys.iter().map(|k| format!(", {k}")).collect::<String>()
            );
        }
        Command::InstallWith { choice: Some(choice) } => {
            let install_with = match choice.as_str() {
                "direct" => None,
                key => match Manager::from_key(key).filter(|m| ctx.host.has(*m)) {
                    Some(m) => Some(m),
                    None => bail!("`{key}` is not a package manager on this computer. See `rustyard install-with`."),
                },
            };
            let config = Config {
                install_with,
                ..ctx.config.clone()
            };
            config.save(&ctx.paths)?;
            match install_with {
                None => println!("New apps are downloaded directly."),
                Some(m) => println!(
                    "New apps are installed with {0}. If {0} does not have an app, it is downloaded directly; Rustyard tells you first.",
                    m.label()
                ),
            }
            println!("Apps you already have stay as they are.");
        }
        Command::AutoUpdate { app: None, .. } => {
            if ctx.config.auto_update.is_empty() {
                println!("Auto-update is off for every application. Turn it on with `rustyard auto-update <app>`.");
            }
            for id in &ctx.config.auto_update {
                println!("{id}");
            }
        }
        Command::AutoUpdate { app: Some(a), off } => {
            let id = if a == self_update::ID {
                a
            } else {
                ctx.app(&a)?.id().to_string()
            };
            let mut config = ctx.config.clone();
            if off {
                config.auto_update.remove(&id);
            } else {
                config.auto_update.insert(id.clone());
            }
            config.save(&ctx.paths)?;
            println!(
                "Auto-update is {} for {id}.{}",
                if off { "off" } else { "on" },
                if off {
                    ""
                } else {
                    " Verified portable updates install on their own; others still ask."
                }
            );
        }
        Command::Update { auto: true, .. } => {
            ctx.sync(true);
            let installed = receipts::load_all(&ctx.paths);
            let mut failed = Failed::default();
            let mut ready = Vec::new();
            for u in install::updates(&ctx.index, &installed) {
                if !ctx.config.auto_update.contains(&u.id) {
                    continue;
                }
                let Some(app) = ctx.index.app(&u.id) else { continue };
                let receipt = installed.iter().find(|r| r.id == u.id);
                match install::plan_for(app, &ctx.host, &ctx.config, receipt, &ctx.index.blocked) {
                    Ok(plan) if install::unattended(&plan) => ready.push((plan, app)),
                    Ok(_) => println!(
                        "{} {} needs your approval: run `rustyard update {}`.",
                        u.name,
                        version::display(&u.latest),
                        u.id
                    ),
                    Err(e) => failed.add(&u.name, &e),
                }
            }
            let plans: Vec<&Plan> = ready.iter().map(|(p, _)| p).collect();
            install::fetch_ahead(
                &plans,
                &ctx.paths,
                |_| |_| {},
                |i, download| {
                    let (plan, app) = &ready[i];
                    let done = download
                        .and_then(|d| install::complete(plan, app, &ctx.host, &ctx.paths, d, false, &mut |_| {}));
                    match done {
                        Ok(Installed { receipt: r, note }) => {
                            println!("{} updated to {}.", r.name, version::display(&r.version));
                            warn_of(note);
                        }
                        Err(e) => failed.add(&plan.name, &e),
                    }
                },
            );
            if ctx.config.auto_update.contains(self_update::ID) && self_update::available(&ctx.index, VERSION).is_some()
            {
                update_self(&ctx, true, true)?;
            }
            failed.check()?;
        }
        Command::Update { app, all, yes, .. } => {
            ctx.sync(true);
            if app.as_deref() == Some(self_update::ID) {
                return update_self(&ctx, yes, false);
            }
            let installed = receipts::load_all(&ctx.paths);
            let updates = install::updates(&ctx.index, &installed);
            let packaged = installed.iter().any(|r| matches!(r.method, Method::Package { .. }));
            if app.is_none() && packaged {
                println!(
                    "Apps installed with a package manager are not checked here. Use `rustyard update <app>` or the package manager."
                );
            }
            let selected: Vec<_> = match (&app, all) {
                (Some(a), _) => {
                    let id = ctx.app(a)?.id().to_string();
                    let receipt = installed.iter().find(|r| r.id == id);
                    if receipt.is_some_and(|r| matches!(r.method, Method::Package { .. })) {
                        return install_one(&ctx, &id, yes, "Update").map(|_| ());
                    }
                    updates.into_iter().filter(|u| u.id == id).collect()
                }
                (None, true) => updates,
                (None, false) => {
                    let own = own_offer(&ctx).map(|r| version::display(&r.version).to_string());
                    if let Some(new) = &own {
                        let how = self_update::how_to_update(self_update::this_program().as_deref());
                        println!("Rustyard {VERSION} → {new}. {how}");
                    }
                    if updates.is_empty() && own.is_none() {
                        println!("Everything is up to date.");
                    }
                    for u in &updates {
                        println!(
                            "{:<14} {} → {}",
                            u.id,
                            version::display(&u.installed),
                            version::display(&u.latest)
                        );
                    }
                    if !updates.is_empty() {
                        println!("Run `rustyard update --all` or `rustyard update <app>`.");
                    }
                    return Ok(());
                }
            };
            if selected.is_empty() {
                println!("Nothing to update.");
            }
            let mut failed = Failed::default();
            let mut approved = Vec::new();
            for u in &selected {
                let app = ctx.app(&u.id)?;
                let receipt = installed.iter().find(|r| r.id == u.id);
                let plan = install::plan_for(app, &ctx.host, &ctx.config, receipt, &ctx.index.blocked);
                match plan.and_then(|p| Ok(approve(app, &p, yes, "Update")?.then_some(p))) {
                    Ok(Some(plan)) => approved.push((plan, app)),
                    Ok(None) => {}
                    Err(e) => failed.add(&u.name, &e),
                }
            }
            update_each(&ctx, &approved, &mut failed);
            failed.check()?;
        }
        Command::Uninstall { app, yes } => {
            let id = ctx.installed_id(&app);
            let Some(r) = receipts::load(&ctx.paths, &id) else {
                bail!("`{id}` was not installed by Rustyard, so Rustyard will not remove it.");
            };
            if let Method::Package { manager, package } = &r.method {
                println!("  Command: {}", manager.command(Task::Remove, package)?.display());
            }
            if !confirm(&format!("Uninstall {}?", version::titled(&r.name, &r.version)), yes)? {
                return Ok(());
            }
            let out = install::uninstall(&r, &ctx.paths, true)?;
            println!("{} uninstalled ({} items removed).", r.name, out.removed.len());
            for k in out.kept {
                println!("  left in place, because it is not Rustyard's: {}", k.display());
            }
            if let Some(m) = out.message {
                println!("  {m}");
            }
        }
        Command::List { json } => {
            let installed = receipts::load_all(&ctx.paths);
            if json {
                return print_json(&api::List::new(&ctx.index, api::installed(&ctx.index, &installed)));
            }
            ctx.warn_pulled();
            if installed.is_empty() {
                println!("Nothing installed yet. Try `rustyard search grep`.");
            }
            let updates = install::updates(&ctx.index, &installed);
            for r in installed {
                let up = updates
                    .iter()
                    .find(|u| u.id == r.id)
                    .map(|u| format!("  (update: {})", version::display(&u.latest)))
                    .unwrap_or_default();
                println!(
                    "{:<14} {:<12} {}{up}",
                    r.id,
                    version::display(&r.version),
                    r.method.label()
                );
            }
        }
        Command::Oxidize => {
            let found = oxidize::scan(&ctx.index);
            if found.is_empty() {
                println!("No software with a listed Rust alternative was found.");
            }
            let installed = receipts::load_all(&ctx.paths);
            for f in found {
                println!("{} ({})", f.incumbent.name, f.found_at.display());
                for (app, rel, notes) in f.alternatives {
                    let state = if installed.iter().any(|r| r.id == app.id()) {
                        "installed"
                    } else if app.supports(ctx.host.platform.os) {
                        "available"
                    } else {
                        "not available here"
                    };
                    println!("  → {:<12} {:<22} {state}", app.id(), rel.label());
                    if let Some(n) = notes {
                        println!("      {n}");
                    }
                }
                if !f.partial_rust.is_empty() {
                    let ids: Vec<&str> = f.partial_rust.iter().map(|a| a.id()).collect();
                    println!("  Also partly written in Rust: {}", ids.join(", "));
                }
            }
            println!(
                "\n`rustyard replace <app>` makes the old name open the new app; `rustyard install <app>` installs a copy next to it.\nThe old program is never removed."
            );
        }
        Command::Sync => ctx.sync(false),
        Command::Path { add } => {
            println!("Programs are installed to {}", ctx.paths.bin.display());
            if pathenv::bin_on_path(&ctx.paths) {
                println!("It is on your PATH.");
            } else if add {
                println!("{}", pathenv::add_bin_to_path(&ctx.paths)?);
            } else {
                println!("It is not on your PATH. Run `rustyard path --add` to add it.");
            }
        }
    }
    Ok(())
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

pub(crate) fn local_detail(ctx: &Ctx, a: &registry::App) -> api::LocalDetail {
    let installed = receipts::load(&ctx.paths, a.id());
    let plan = install::plan_for(a, &ctx.host, &ctx.config, installed.as_ref(), &ctx.index.blocked);
    api::LocalDetail {
        app: api::detail(&ctx.index, a),
        this_computer: api::OnThisComputer {
            installed: installed.map(|r| r.version),
            unavailable: plan.as_ref().err().map(|e| e.to_string()),
            plan: plan.ok().map(|p| api::plan(&p)),
        },
    }
}

/// The "Features" part of `rustyard info`: a feature a line with where the
/// claim comes from, then the project's words and the page that says so.
/// Empty when nothing is known.
fn feature_lines(index: &Index, a: &registry::App) -> Vec<String> {
    if a.meta.features.is_empty() {
        return Vec::new();
    }
    let mut lines = vec!["  Features:".to_string()];
    let plain = |text: &str| rustyard_core::api::clean(text, rustyard_core::features::TEXT_MAX);
    for c in &a.meta.features {
        let on = c.systems().map(|s| format!(", {s}")).unwrap_or_default();
        lines.push(format!(
            "    {}: {}{on} ({})",
            plain(index.feature_name(&c.feature)),
            c.state.label(),
            c.provenance()
        ));
        if let Some(n) = &c.note {
            lines.push(format!("      {}", plain(n)));
        }
        lines.push(match &c.quote {
            Some(q) => format!("      \"{}\" {}", plain(q), plain(&c.evidence)),
            None => format!("      {}", plain(&c.evidence)),
        });
    }
    lines
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n - 1).collect();
        t.push('…');
        t
    }
}

/// Feature ids for what was typed after `flag`: ids, names or aliases.
fn features_named(index: &Index, names: &[String], flag: &str, most: usize) -> Result<Vec<String>> {
    if names.len() > most {
        bail!("{flag} takes at most {most} features");
    }
    search::feature_ids(index, names)
        .map_err(|e| rustyard_core::Error::new(format!("{e}. `rustyard features` lists them all.")))
}

/// One of [`CATEGORIES`], however it was capitalized.
pub(crate) fn category_named(name: &str) -> std::result::Result<&'static str, String> {
    let name = name.trim().to_lowercase();
    CATEGORIES
        .iter()
        .find(|c| **c == name)
        .copied()
        .ok_or_else(|| format!("unknown category `{name}`: choose one of {}", CATEGORIES.join(", ")))
}

/// The applications to compare, each once.
pub(crate) fn compared_apps<'a>(ctx: &'a Ctx, names: &[String]) -> Result<Vec<&'a registry::App>> {
    let wrong = || format!("compare needs 2 to {MOST_COMPARED_APPS} different applications");
    if names.len() > MOST_COMPARED_APPS {
        bail!("{}", wrong());
    }
    let mut apps: Vec<&registry::App> = Vec::new();
    for name in names {
        let app = ctx.app(name)?;
        if !apps.iter().any(|a| a.id() == app.id()) {
            apps.push(app);
        }
    }
    if apps.len() < 2 {
        bail!("{}", wrong());
    }
    Ok(apps)
}

/// Says which features the words named, as they only rank and never filter.
/// An error about features, with `hint` added when a name was unknown.
pub(crate) fn with_hint(error: String, hint: &str) -> String {
    match error.contains("unknown feature") {
        true => format!("{error}. {hint}"),
        false => error,
    }
}

fn coverage_tag(index: &Index, c: &api::Coverage) -> String {
    wording::coverage_note(index, c, true)
}

fn nothing_found(index: &Index, q: &search::Query) -> String {
    if q.need.is_empty() {
        return format!("Nothing found for \"{}\".", q.text.trim());
    }
    let narrowed = !q.text.trim().is_empty() || !q.without.is_empty() || q.filter != search::Filter::default();
    wording::nothing_known(index, &q.need, narrowed)
}

fn unknown_line(index: &Index, found: &search::Found, q: &search::Query) -> Option<String> {
    let them = if found.unknown_left_out == 1 { "it" } else { "them" };
    wording::unknown_line(index, &q.need, found.unknown_left_out, found.hits.len(), false)
        .map(|line| format!("{line} Add --include-unknown to list {them}."))
}

/// What the words of a search were read as, when that ranks apps.
fn ranking_lines(found: &search::Found, q: &search::Query) -> Vec<String> {
    let names = |features: &[&Feature], skip: &[String]| -> Vec<String> {
        features
            .iter()
            .filter(|f| !q.need.contains(&f.id) && !q.without.contains(&f.id) && !skip.contains(&f.id))
            .map(|f| f.name.clone())
            .collect()
    };
    let it = |n: usize| if n == 1 { "it" } else { "them" };
    let mut lines = Vec::new();
    let ranked = names(&found.read, &[]);
    if !ranked.is_empty() {
        lines.push(format!(
            "Ranking by features: {}. Use --need to require {}.",
            ranked.join(", "),
            it(ranked.len())
        ));
    }
    let lower = names(&found.read_without, &[]);
    if !lower.is_empty() {
        lines.push(format!(
            "Ranking lower: {}. Use --without to leave {} out.",
            lower.join(", "),
            it(lower.len())
        ));
    }
    lines
}

fn resolution_lines(r: &api::Resolution) -> Vec<String> {
    let features = |list: &[api::ResolvedFeature]| -> String {
        let named: Vec<String> = list.iter().map(|f| format!("{} (\"{}\")", f.name, f.words)).collect();
        named.join(", ")
    };
    let mut lines = Vec::new();
    if !r.features.is_empty() {
        lines.push(format!("Features: {}", features(&r.features)));
    }
    if !r.without.is_empty() {
        lines.push(format!("Left out: {}", features(&r.without)));
    }
    if !r.other_words.is_empty() {
        lines.push(format!("Other words: {}", r.other_words.join(", ")));
    }
    if lines.is_empty() {
        lines.push("No features or other words found.".into());
    }
    lines
}

fn feature_table(features: &[api::FeatureRecord]) -> Vec<String> {
    if features.is_empty() {
        return vec!["No features are listed yet. `rustyard sync` gets the newest registry.".into()];
    }
    let name_width = features.iter().map(|f| f.name.chars().count()).max().unwrap_or(0);
    let id_width = features.iter().map(|f| f.id.chars().count()).max().unwrap_or(0);
    let mut lines: Vec<String> = features
        .iter()
        .map(|f| {
            let apps = match f.apps {
                1 => "1 app".to_string(),
                n => format!("{n} apps"),
            };
            let aliases = truncate(&f.aliases.join(", "), 60);
            let line = format!("{:<name_width$}  {:<id_width$}  {apps:>8}  {aliases}", f.name, f.id);
            line.trim_end().to_string()
        })
        .collect();
    lines.push(String::new());
    lines.push("Counts are apps known to have the feature. Use one with `rustyard search --need <id>`.".into());
    lines
}

fn comparison_table(c: &api::Comparison) -> Vec<String> {
    if c.features.is_empty() {
        return vec!["No claims about features of these apps yet: all unknown.".into()];
    }
    let rows: Vec<(&str, Vec<String>)> = c
        .features
        .iter()
        .map(|f| (f.name.as_str(), f.cells.iter().map(cell_text).collect()))
        .collect();
    let first = rows.iter().map(|(name, _)| name.chars().count()).max().unwrap_or(0);
    let widths: Vec<usize> = c
        .apps
        .iter()
        .enumerate()
        .map(|(i, a)| {
            rows.iter()
                .map(|(_, cells)| cells[i].chars().count())
                .chain([a.name.chars().count()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |label: &str, cells: Vec<&str>| {
        let mut s = format!("{label:<first$}");
        for (cell, width) in cells.iter().zip(&widths) {
            s.push_str(&format!("  {cell:<width$}"));
        }
        s.trim_end().to_string()
    };
    let mut lines = vec![line("", c.apps.iter().map(|a| a.name.as_str()).collect())];
    for (name, cells) in &rows {
        lines.push(line(name, cells.iter().map(String::as_str).collect()));
    }
    lines.push(String::new());
    lines.extend(comparison_notes(c));
    lines
}

fn cell_text(cell: &api::Cell) -> String {
    let Some(state) = cell.state else {
        return "–".into();
    };
    match cell.os.as_slice() {
        [] => state.label().into(),
        os => format!("{} ({})", state.label(), and_list(os.iter().map(|o| o.label()))),
    }
}

/// What an empty cell means and where the claims come from.
fn comparison_notes(c: &api::Comparison) -> Vec<String> {
    let cells = || c.features.iter().flat_map(|f| &f.cells);
    let mut notes = Vec::new();
    if cells().any(|cell| cell.state.is_none()) {
        notes.push("– means unknown: no claim yet, not that the app lacks it.".to_string());
    }
    let unchecked: BTreeSet<Source> = cells()
        .filter_map(|cell| cell.evidence.as_ref())
        .filter(|e| e.checked.is_none())
        .map(|e| e.source)
        .collect();
    if !unchecked.is_empty() {
        let from: Vec<String> = unchecked.iter().map(|s| lowercase_first(s.label())).collect();
        notes.push(format!(
            "Claims {} are not checked by a person yet.",
            and_list(from.iter().map(String::as_str))
        ));
    }
    notes.push("`rustyard info <app>` shows the project's own words and a link for each.".into());
    notes
}

fn lowercase_first(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map(|c| c.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

fn parse_kind(s: &str) -> std::result::Result<Kind, String> {
    serde_json::from_value(serde_json::json!(s.to_lowercase()))
        .map_err(|_| "expected application, library or framework".to_string())
}

fn parse_license(s: &str) -> std::result::Result<LicenseFamily, String> {
    serde_json::from_value(serde_json::json!(s.to_lowercase()))
        .map_err(|_| "expected permissive or copyleft".to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rustyard_core::registry::bundled;

    #[test]
    fn downloads_that_run_together_share_one_line_that_ends_before_an_install() {
        let plan = |size| Plan {
            id: "tool".into(),
            name: "Tool".into(),
            version: "v1".into(),
            action: Action::Download {
                url: String::new(),
                file_name: String::new(),
                size,
                format: rustyard_core::assets::Format::Zip,
                check: install::Check::default(),
            },
            verification: receipts::Verification::GithubDigest,
            notes: Vec::new(),
            elevated: false,
        };
        let (a, b) = (plan(2_000_000), plan(1_000_000));
        let mut m = Meter::new(&[&a, &b]);
        let mut out = Vec::new();
        m.moved(0, 0, &mut out);
        m.moved(0, 1000, &mut out);
        m.moved(1, 1_000_000, &mut out);
        m.hold(&mut out);
        m.moved(0, 1_900_000, &mut out);
        m.hold(&mut out);
        m.held = false;
        m.moved(0, 2_000_000, &mut out);
        m.moved(0, 2_000_000, &mut out);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\r  downloading   0.0 / 3.0 MB\r  downloading   1.0 / 3.0 MB\n\r  downloading   3.0 / 3.0 MB"
        );
        assert_eq!(Meter::new(&[&a, &plan(0)]).total, 0);
    }

    /// `install::remove` runs no uninstaller for `Method::Assisted`.
    #[test]
    fn the_help_says_which_apps_self_uninstall_leaves() {
        use clap::CommandFactory;
        let cli = Cli::command();
        let uninstall = cli
            .find_subcommand("self")
            .and_then(|s| s.find_subcommand("uninstall"))
            .unwrap();
        let apps = uninstall.get_arguments().find(|a| a.get_id() == "apps").unwrap();
        let help = apps.get_help().unwrap().to_string();
        assert!(
            help.contains("except those that came with an installer of their own"),
            "{help}"
        );
    }

    #[test]
    fn bulk_uninstall_reports_all_bad_receipts_before_removing_anything() {
        let dir = std::env::temp_dir().join(format!("rustyard-test-bulk-{}", std::process::id()));
        let paths = Paths::under(dir.clone());
        assert!(uninstall_receipts(&paths).unwrap().is_empty());
        std::fs::create_dir_all(&paths.receipts).unwrap();
        for name in ["one.toml", "two.toml"] {
            std::fs::write(paths.receipts.join(name), "broken = [").unwrap();
        }
        let result = uninstall_receipts(&paths);
        std::fs::remove_dir_all(dir).unwrap();
        let message = result.unwrap_err().to_string();
        assert!(
            message.contains("one.toml") && message.contains("two.toml"),
            "{message}"
        );
    }

    #[test]
    fn installed_id_accepts_what_install_accepts() {
        let dir = std::env::temp_dir().join(format!("rustyard-test-installed-id-{}", std::process::id()));
        let paths = Paths::under(dir.clone());
        let index = Index::parse(bundled().as_bytes()).unwrap();
        let id = |name| installed_id(&paths, &index, name, Os::Linux);
        // `rustyard install rg` installs ripgrep, so `uninstall rg` must find it.
        assert_eq!(id("rg"), "ripgrep");
        assert_eq!(id("ripgrep"), "ripgrep");
        assert_eq!(id("gone-from-registry"), "gone-from-registry");

        // An installed app called `rg` is not ripgrep.
        let r = receipts::Receipt {
            id: "rg".into(),
            name: "rg".into(),
            version: "1".into(),
            method: Method::Managed {
                format: rustyard_core::assets::Format::Zip,
            },
            source: String::new(),
            verification: receipts::Verification::Unverified,
            installed_at: 0,
            files: Vec::new(),
            executables: Vec::new(),
            launch: None,
            gui: false,
            replaces: Vec::new(),
            copies: Default::default(),
            sha256: None,
        };
        receipts::save(&paths, &r).unwrap();
        assert_eq!(id("rg"), "rg");
        std::fs::remove_dir_all(dir).ok();
    }

    /// The bundled registry with "Tabs" known and ripgrep claiming two features.
    fn claimed() -> Index {
        use rustyard_core::features::{Claim, Feature, Source, State};
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        index.features = vec![Feature {
            id: "tabs".into(),
            name: "Tabs".into(),
            aliases: Vec::new(),
            applies_to: Vec::new(),
            description: None,
            renamed_from: Vec::new(),
        }];
        let rg = index.apps.iter_mut().find(|a| a.id() == "ripgrep").unwrap();
        rg.meta.features = vec![
            Claim {
                feature: "tabs".into(),
                state: State::Partial,
                source: Source::Extracted,
                evidence: "https://github.com/BurntSushi/ripgrep/blob/master/README.md".into(),
                quote: Some("Searches in tabs.".into()),
                checked: None,
                note: None,
                os: vec![Os::Linux, Os::Macos],
            },
            Claim {
                feature: "splits".into(),
                state: State::Yes,
                source: Source::Maintainer,
                evidence: "https://github.com/BurntSushi/ripgrep".into(),
                quote: None,
                checked: Some("2026-12-19".into()),
                note: Some("Only in the terminal.".into()),
                os: Vec::new(),
            },
        ];
        index
    }

    #[test]
    fn info_lists_features_with_the_projects_words_and_where_it_says_so() {
        let index = claimed();
        let rg = index.app("ripgrep").unwrap();
        assert_eq!(
            feature_lines(&index, rg),
            [
                "  Features:",
                "    Tabs: Partly, macOS and Linux only (From the project's pages, not checked)",
                "      \"Searches in tabs.\" https://github.com/BurntSushi/ripgrep/blob/master/README.md",
                "    splits: Yes (From Rustyard's maintainers, checked 2026-12-19)",
                "      Only in the terminal.",
                "      https://github.com/BurntSushi/ripgrep",
            ]
        );
        assert!(feature_lines(&index, index.app("bat").unwrap()).is_empty());
    }

    #[test]
    fn info_json_carries_features_and_their_evidence() {
        let index = claimed();
        let v = serde_json::to_value(api::detail(&index, index.app("ripgrep").unwrap())).unwrap();
        assert_eq!(v["features"][0]["id"], "tabs");
        assert_eq!(v["features"][0]["name"], "Tabs");
        assert_eq!(v["features"][0]["state"], "partial");
        assert_eq!(v["features"][1]["state"], "yes");
        assert_eq!(v["feature_evidence"][0]["source"], "extracted");
        assert_eq!(v["feature_evidence"][0]["quote"], "Searches in tabs.");
        assert_eq!(v["feature_evidence"][1]["checked"], "2026-12-19");
    }

    const FEATURES: &str = r#"
[[feature]]
id = "gpu-rendering"
name = "GPU rendering"
aliases = ["gpu", "gpu accelerated"]

[[feature]]
id = "splits"
name = "Split panes"
aliases = ["panes"]
applies_to = ["terminal", "development"]

[[feature]]
id = "vim-keybindings"
name = "Vim keybindings"
aliases = ["vi mode", "vim mode"]
applies_to = ["development"]

[[feature]]
id = "terminal-images"
name = "Images in the terminal"
aliases = ["sixel"]
applies_to = ["terminal"]
"#;

    fn claim(feature: &str, state: rustyard_core::features::State) -> rustyard_core::features::Claim {
        rustyard_core::features::Claim {
            feature: feature.into(),
            state,
            source: Source::Extracted,
            evidence: "https://github.com/example/example/blob/main/README.md".into(),
            quote: Some("It does.".into()),
            checked: None,
            note: None,
            os: Vec::new(),
        }
    }

    /// The bundled registry with four features and claims for a few
    /// terminals and editors. Nobody has checked any other app.
    pub(crate) fn featured() -> Index {
        use rustyard_core::features::{State, parse_features};
        let mut index = Index::parse(bundled().as_bytes()).unwrap();
        index.features = parse_features(FEATURES, &index.incumbents).unwrap();
        let images_on_two = rustyard_core::features::Claim {
            os: vec![Os::Linux, Os::Macos],
            ..claim("terminal-images", State::Yes)
        };
        let checked_vim = rustyard_core::features::Claim {
            source: Source::Maintainer,
            checked: Some("2026-12-19".into()),
            ..claim("vim-keybindings", State::Yes)
        };
        let claims = [
            (
                "alacritty",
                vec![claim("gpu-rendering", State::Yes), claim("splits", State::No)],
            ),
            (
                "wezterm",
                vec![
                    claim("gpu-rendering", State::Yes),
                    claim("splits", State::Yes),
                    images_on_two,
                ],
            ),
            (
                "rio",
                vec![claim("gpu-rendering", State::Yes), claim("splits", State::Partial)],
            ),
            ("zed", vec![checked_vim]),
            ("helix", vec![claim("vim-keybindings", State::Partial)]),
        ];
        for (id, list) in claims {
            index.apps.iter_mut().find(|a| a.id() == id).unwrap().meta.features = list;
        }
        index
    }

    fn query(index: &Index, text: &str, need: &[&str], include_unknown: bool) -> search::Query {
        search::Query {
            text: text.into(),
            need: search::feature_ids(index, need).unwrap(),
            include_unknown,
            ..Default::default()
        }
    }

    #[test]
    fn search_flags_take_repeats_and_commas() {
        let cli = Cli::try_parse_from([
            "rustyard",
            "search",
            "terminal",
            "--need",
            "gpu,vi mode",
            "--need",
            "splits",
            "--without",
            "sixel",
            "--include-unknown",
        ])
        .unwrap();
        let Some(Command::Search {
            query,
            need,
            without,
            include_unknown,
            ..
        }) = cli.command
        else {
            panic!("not a search");
        };
        assert_eq!(query, ["terminal"]);
        assert_eq!(need, ["gpu", "vi mode", "splits"]);
        assert_eq!(without, ["sixel"]);
        assert!(include_unknown);
        assert!(Cli::try_parse_from(["rustyard", "search", "--need", "splits"]).is_ok());
    }

    #[test]
    fn features_are_named_by_id_name_or_alias_and_a_wrong_one_is_refused() {
        let index = featured();
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            features_named(
                &index,
                &names(&["vi mode", "Split panes", "gpu-rendering", "vim mode"]),
                "--need",
                10
            )
            .unwrap(),
            ["vim-keybindings", "splits", "gpu-rendering"]
        );
        let e = features_named(&index, &names(&["vim mod"]), "--need", 10)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("unknown feature `vim mod`") && e.contains("vim-keybindings"),
            "{e}"
        );
        let e = features_named(&index, &names(&["gpu"; 11]), "--need", 10)
            .unwrap_err()
            .to_string();
        assert_eq!(e, "--need takes at most 10 features");
    }

    #[test]
    fn rows_say_how_much_of_what_was_asked_each_app_has() {
        let index = featured();
        let q = query(&index, "terminal gpu sixel", &["splits"], true);
        let found = search::find(&index, &q);
        let tag = |id: &str| {
            let hit = found.hits.iter().find(|h| h.app.id() == id).unwrap();
            coverage_tag(&index, &api::found_result(&index, hit, &found, &q).coverage.unwrap())
        };
        assert_eq!(tag("wezterm"), "3 of 3 features");
        assert_eq!(
            tag("rio"),
            "2 of 3 features, Split panes partly, Images in the terminal unknown"
        );
        assert_eq!(
            tag("ripgrep"),
            "Split panes, GPU rendering and Images in the terminal unknown"
        );
        assert!(found.hits.iter().all(|h| h.app.id() != "alacritty"), "it lacks splits");

        let lacking = api::Coverage {
            has: vec!["gpu-rendering".into()],
            lacks: vec!["splits".into()],
            planned: vec!["vim-keybindings".into()],
            ..Default::default()
        };
        assert_eq!(
            coverage_tag(&index, &lacking),
            "1 of 3 features, lacks Split panes, Vim keybindings planned"
        );
    }

    #[test]
    fn features_read_from_the_words_rank_and_need_requires() {
        let index = featured();
        let q = query(&index, "terminal with gpu and panes", &["splits"], false);
        let found = search::find(&index, &q);
        assert_eq!(
            ranking_lines(&found, &q),
            ["Ranking by features: GPU rendering. Use --need to require it."]
        );
        let q = query(&index, "terminal without gpu", &[], false);
        assert_eq!(
            ranking_lines(&search::find(&index, &q), &q),
            ["Ranking lower: GPU rendering. Use --without to leave it out."]
        );
        let q = query(&index, "terminal", &[], false);
        assert!(ranking_lines(&search::find(&index, &q), &q).is_empty());
    }

    #[test]
    fn apps_nobody_checked_are_counted_and_never_called_missing() {
        let index = featured();
        let q = query(&index, "", &["splits"], false);
        let found = search::find(&index, &q);
        let ids: Vec<&str> = found.hits.iter().map(|h| h.app.id()).collect();
        assert_eq!(ids, ["wezterm", "rio"]);
        let n = index.apps.len() - 3;
        assert_eq!(
            unknown_line(&index, &found, &q).unwrap(),
            format!(
                "{n} more apps have no claim yet for Split panes: unknown, not missing. Add --include-unknown to list them."
            )
        );

        let q = query(&index, "ripgrep", &["splits", "vi mode"], false);
        let found = search::find(&index, &q);
        assert!(found.hits.is_empty());
        assert_eq!(
            nothing_found(&index, &q),
            "No app known to have Split panes and Vim keybindings matches this search."
        );
        assert_eq!(
            unknown_line(&index, &found, &q).unwrap(),
            format!(
                "{} apps have no claim yet for Split panes or Vim keybindings: unknown, not missing. Add --include-unknown to list them.",
                found.unknown_left_out
            )
        );
        let one = search::Found {
            hits: Vec::new(),
            read: Vec::new(),
            read_without: Vec::new(),
            unknown_left_out: 1,
        };
        assert_eq!(
            unknown_line(&index, &one, &q).unwrap(),
            "1 app has no claim yet for Split panes or Vim keybindings: unknown, not missing. Add --include-unknown to list it."
        );
        let q = query(&index, " ", &["vi mode"], false);
        assert_eq!(nothing_found(&index, &q), "No app is known to have Vim keybindings.");
        let filtered = search::Query {
            filter: search::Filter {
                kind: Some(Kind::Library),
                ..search::Filter::default()
            },
            ..q.clone()
        };
        assert_eq!(
            nothing_found(&index, &filtered),
            "No app known to have Vim keybindings matches this search."
        );
        assert!(unknown_line(&index, &search::find(&index, &query(&index, "", &[], false)), &q).is_none());
    }

    #[test]
    fn features_list_by_category() {
        let index = featured();
        assert_eq!(category_named(" Terminal "), Ok("terminal"));
        assert!(category_named("terminals").unwrap_err().contains("development"));
        let lines = feature_table(&api::features_for(&index, Some("terminal")));
        assert_eq!(lines.len(), 5, "{lines:#?}");
        assert_eq!(
            lines[0],
            "GPU rendering           gpu-rendering      3 apps  gpu, gpu accelerated"
        );
        assert_eq!(lines[1], "Split panes             splits             2 apps  panes");
        assert_eq!(lines[2], "Images in the terminal  terminal-images     1 app  sixel");
        assert!(lines[4].contains("rustyard search --need <id>"));
        assert!(feature_table(&[])[0].starts_with("No features"));
    }

    #[test]
    fn compare_shows_unknown_as_a_dash_and_says_where_claims_come_from() {
        let index = featured();
        let apps: Vec<_> = ["alacritty", "wezterm", "zed"]
            .iter()
            .map(|id| index.app(id).unwrap())
            .collect();
        assert_eq!(
            comparison_table(&api::compare(&index, &apps, &[])),
            [
                "                        Alacritty  WezTerm                Zed",
                "GPU rendering           Yes        Yes                    –",
                "Split panes             No         Yes                    –",
                "Vim keybindings         –          –                      Yes",
                "Images in the terminal  –          Yes (Linux and macOS)  –",
                "",
                "– means unknown: no claim yet, not that the app lacks it.",
                "Claims from the project's pages are not checked by a person yet.",
                "`rustyard info <app>` shows the project's own words and a link for each.",
            ]
        );
        let bat = index.app("bat").unwrap();
        let none = api::compare(&index, &[bat, bat], &[]);
        assert_eq!(
            comparison_table(&none),
            ["No claims about features of these apps yet: all unknown."]
        );
    }

    #[test]
    fn compare_takes_two_to_eight_different_apps() {
        let dir = std::env::temp_dir().join(format!("rustyard-test-compare-{}", std::process::id()));
        let mut ctx = Ctx::with_paths(Paths::under(dir.clone())).unwrap();
        ctx.index = featured();
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let ids = |n: &[&str]| -> Vec<String> {
            compared_apps(&ctx, &names(n))
                .unwrap()
                .iter()
                .map(|a| a.id().to_string())
                .collect()
        };
        assert_eq!(ids(&["rg", "Alacritty", "ripgrep"]), ["ripgrep", "alacritty"]);
        let wrong = |n: &[&str]| compared_apps(&ctx, &names(n)).unwrap_err().to_string();
        assert!(wrong(&["rg", "ripgrep"]).contains("2 to 8 different"));
        assert!(wrong(&["rg"; 9]).contains("2 to 8 different"));
        assert!(wrong(&["rg", "no-such-app"]).contains("`no-such-app`"));
        std::fs::remove_dir_all(dir).ok();
    }
}
