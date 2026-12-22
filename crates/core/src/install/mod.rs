//! The installation engine: one plan → execute → receipt pipeline behind a
//! single Install / Update / Open / Uninstall interface, whatever the
//! underlying distribution mechanism is.
//!
//! 1. [`plan`] decides *how* to install on this machine, deterministically:
//!    the package manager chosen in the settings, if it has the application →
//!    manifest override → best GitHub release asset → an installed package
//!    manager → building from source with Cargo. Updates stay with whatever
//!    installed the application ([`plan_for`]). Nothing is downloaded or
//!    changed yet; the plan is shown to the user for explicit approval.
//! 2. [`execute`] downloads into a private staging directory ([`fetch`]),
//!    then verifies the checksum, extracts safely, swaps the result into
//!    place atomically and writes a receipt listing every file it created
//!    ([`complete`]). [`fetch_ahead`] downloads for several apps at once and
//!    hands them back one by one, in order.
//! 3. [`uninstall`] removes exactly the files in the receipt, and only if
//!    they are inside Rustyard's own directories.

mod ahead;
#[cfg(test)]
mod finish_tests;
mod launch;
mod place;
mod plan;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod unattended_tests;

pub use ahead::fetch_ahead;
pub use launch::launch;
use launch::open_installer;
pub(crate) use place::make_executable;
use place::*;
pub(crate) use plan::download_action;
pub use plan::{Action, Check, Host, PackageJob, Plan, plan, plan_for};
#[cfg(test)]
use plan::{adopt_if_present, plan_with};

use crate::archive::{self, Extracted};
use crate::assets::{self, Asset, Filter, Format, Resolution};
use crate::config::Config;
use crate::manifest::{Kind, Source, url_file_name};
use crate::paths::Paths;
use crate::pkgmgr::{Manager, Task, which};
use crate::platform::{Os, Platform};
use crate::policy::Block;
use crate::receipts::{self, Method, Receipt, Verification};
use crate::registry::{App, Index};
use crate::{Error, Result, bail, github, io_at, net, start_menu, version};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    Download {
        done: u64,
        total: u64,
    },
    Verify,
    Extract,
    Install,
    Run(String),
    /// What the command started by `Run` has printed so far.
    Output(crate::console::Output),
    /// The download of [`fetch_ahead`] failed, before its turn to be placed.
    Failed(String),
}

/// Removes the staging directory however the install ends.
pub(crate) struct Cleanup(pub(crate) PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A staging folder this old belongs to an install that was killed, closed
/// or crashed, which `Cleanup` never saw end.
const STAGE_MAX_AGE: u64 = 24 * 60 * 60;
/// How long an installer stays after it was opened, to be run again.
const INSTALLER_MAX_AGE: u64 = 7 * 24 * 60 * 60;

/// Delete staging folders interrupted installs left behind and installers
/// kept long enough. Costs two directory listings, so it runs before every
/// install and self-update.
pub fn tidy(paths: &Paths) {
    tidy_at(paths, receipts::now());
}

fn tidy_at(paths: &Paths, now: u64) {
    let old = |time: u64, max: u64| now.saturating_sub(time) > max;
    for e in fs::read_dir(&paths.staging).into_iter().flatten().flatten() {
        // `<id>-<pid>-<number>-<time>`, as `stage` names them, or without the
        // number, as the self-update does.
        let started = e.file_name().to_str().and_then(|n| n.rsplit('-').next()?.parse().ok());
        if started.is_some_and(|t| old(t, STAGE_MAX_AGE)) {
            let _ = remove_path(&e.path());
        }
    }
    for e in fs::read_dir(&paths.downloads).into_iter().flatten().flatten() {
        // The installer keeps the time it was downloaded when it is moved
        // here; a folder without one is dated by itself.
        let modified = |m: std::io::Result<fs::Metadata>| m.ok()?.modified().ok();
        let newest = fs::read_dir(e.path())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|f| modified(f.metadata()))
            .max()
            .or_else(|| modified(e.metadata()));
        let secs = newest.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        if secs.is_some_and(|t| old(t.as_secs(), INSTALLER_MAX_AGE)) {
            let _ = remove_path(&e.path());
        }
    }
}

fn sanitize_file_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._+-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let s = s.trim_start_matches('.').to_string();
    if s.is_empty() { "download".into() } else { s }
}

/// The publisher checksum file, fetched on its own thread while the download
/// runs, so checking the download costs no extra round trip at the end.
pub(crate) struct ChecksumFetch(Option<JoinHandle<Option<String>>>);

impl ChecksumFetch {
    pub(crate) fn start(check: &Check) -> Self {
        // A registry pin decides alone; the file is not read then.
        let url = check.checksum_file.as_ref().filter(|_| check.pinned.is_none());
        ChecksumFetch(url.map(|(url, _)| {
            let url = url.clone();
            // One retry: a dropped connection should not cost the user a
            // whole download.
            thread::spawn(move || {
                net::get_text(&url)
                    .or_else(|_| {
                        thread::sleep(Duration::from_millis(500));
                        net::get_text(&url)
                    })
                    .ok()
            })
        }))
    }

    /// Check the finished download, with the rules of [`verify_with`].
    pub(crate) fn verify(self, check: &Check, original_name: &str, actual: &str) -> Result<Verification> {
        let text = self.0.and_then(|h| h.join().ok().flatten());
        verify_with(check, text.as_deref(), original_name, actual)
    }
}

/// `checksum_text`: the publisher checksum file, if it could be read.
fn verify_with(check: &Check, checksum_text: Option<&str>, original_name: &str, actual: &str) -> Result<Verification> {
    let mismatch = || {
        Error::new(format!(
            "{original_name} does not match its published checksum. It may have been corrupted or tampered with, so it was deleted and nothing was installed."
        ))
    };
    if let Some(pin) = &check.pinned {
        return if pin.eq_ignore_ascii_case(actual) {
            Ok(Verification::RegistryPin)
        } else {
            Err(mismatch())
        };
    }
    let mut result = Verification::Unverified;
    if let Some((_, single)) = &check.checksum_file
        && let Some(expected) = checksum_text.and_then(|t| assets::parse_checksum(t, original_name, *single))
    {
        if !expected.eq_ignore_ascii_case(actual) {
            return Err(mismatch());
        }
        result = Verification::PublisherChecksum;
    }
    if let Some(d) = check.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")) {
        if !d.eq_ignore_ascii_case(actual) {
            return Err(mismatch());
        }
        if result == Verification::Unverified {
            result = Verification::GithubDigest;
        }
    }
    Ok(result)
}

/// The user, or the rule for automatic updates, agreed to a download that
/// would be checked. Without the check it is a different agreement.
fn keeps_promise(planned: Verification, actual: Verification, file_name: &str) -> Result<()> {
    if planned.is_verified() && !actual.is_verified() {
        bail!(
            "The published checksum for {file_name} could not be read, so the download was not checked and nothing was installed. Try again later."
        );
    }
    Ok(())
}

/// An install or update that worked.
#[derive(Debug, Clone)]
pub struct Installed {
    pub receipt: Receipt,
    /// What the user should know: old names that still open the old version.
    pub note: Option<String>,
}

/// A finished download in a staging folder of its own. Nothing about it is
/// trusted yet: [`complete`] checks it right before it is used.
pub struct Download {
    stage: Cleanup,
    file: PathBuf,
    /// The hash of what the server sent.
    sha256: String,
    sums: ChecksumFetch,
}

/// A new staging folder that no other install uses, in this process or another.
fn stage(paths: &Paths, id: &str) -> Result<Cleanup> {
    fs::create_dir_all(&paths.staging).map_err(io_at("create", &paths.staging))?;
    let mut number = 0;
    loop {
        let name = format!("{id}-{}-{number}-{}", std::process::id(), receipts::now());
        let dir = paths.staging.join(name);
        match fs::create_dir(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
            made => return made.map(|()| Cleanup(dir.clone())).map_err(io_at("create", &dir)),
        }
    }
}

/// Download what `plan` installs, and nothing more. `None` when a package
/// manager does the work. May run for several plans at once.
pub fn fetch(plan: &Plan, paths: &Paths, progress: &mut dyn FnMut(Progress)) -> Result<Option<Download>> {
    fetch_with(&net::download, plan, paths, progress)
}

type Get<'a> = &'a dyn Fn(&str, &Path, &mut dyn FnMut(u64, u64)) -> Result<String>;

fn fetch_with(
    get: Get<'_>,
    plan: &Plan,
    paths: &Paths,
    progress: &mut dyn FnMut(Progress),
) -> Result<Option<Download>> {
    let Action::Download {
        url, file_name, check, ..
    } = &plan.action
    else {
        return Ok(None);
    };
    let stage = stage(paths, &plan.id)?;
    let file = stage.0.join("dl").join(sanitize_file_name(file_name));
    let sums = ChecksumFetch::start(check);
    let sha256 = get(url, &file, &mut |done, total| {
        progress(Progress::Download { done, total })
    })?;
    Ok(Some(Download {
        stage,
        file,
        sha256,
        sums,
    }))
}

/// `interactive` is true when a terminal is attached (CLI).
pub fn execute(
    plan: &Plan,
    app: &App,
    host: &Host,
    paths: &Paths,
    interactive: bool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Installed> {
    tidy(paths);
    let download = fetch(plan, paths, progress)?;
    complete(plan, app, host, paths, download, interactive, progress)
}

/// Verify what [`fetch`] downloaded for `plan` and put it in place, or let the
/// package manager do its work. Only one at a time.
pub fn complete(
    plan: &Plan,
    app: &App,
    host: &Host,
    paths: &Paths,
    download: Option<Download>,
    interactive: bool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Installed> {
    let base = Receipt {
        id: plan.id.clone(),
        name: plan.name.clone(),
        version: plan.version.clone(),
        method: Method::Managed { format: Format::Binary },
        source: String::new(),
        verification: plan.verification,
        installed_at: receipts::now(),
        files: Vec::new(),
        executables: Vec::new(),
        launch: None,
        gui: app.manifest.gui,
        // Updating keeps the names the app has taken over.
        replaces: receipts::load(paths, &plan.id).map(|r| r.replaces).unwrap_or_default(),
        copies: Default::default(),
        sha256: None,
    };

    let receipt = match &plan.action {
        Action::Package { manager, package, job } => {
            if let Some(task) = job.task() {
                let cmd = manager.command(task, package)?;
                if *job == PackageJob::Install && manager.has_installed(package) {
                    bail!(
                        "{0} is already installed with {1}, but not by Rustyard. Install it again in Rustyard to let Rustyard manage it.",
                        plan.name,
                        manager.label()
                    );
                }
                progress(Progress::Run(cmd.display()));
                cmd.run(interactive)?;
            } else if !manager.has_installed(package) {
                bail!(
                    "{} is no longer installed with {}. Install it again in Rustyard.",
                    plan.name,
                    manager.label()
                );
            }
            // What the manager installed, which can be older than the
            // release the plan named.
            let version = manager.installed_version(package).unwrap_or(base.version.clone());
            Receipt {
                version,
                method: Method::Package {
                    manager: *manager,
                    package: package.clone(),
                },
                source: format!("{}:{package}", manager.key()),
                verification: Verification::PackageManager,
                ..base
            }
        }
        Action::Download {
            url,
            file_name,
            format,
            check,
            ..
        } => {
            let Some(Download {
                stage: cleanup,
                file: dl,
                sha256: sha,
                sums,
            }) = download
            else {
                bail!("{file_name} was not downloaded");
            };
            let stage = &cleanup.0;
            progress(Progress::Verify);
            // It may have waited for other installs since it was hashed.
            if net::sha256_file(&dl)? != sha {
                bail!("{file_name} changed on disk after it was downloaded, so nothing was installed.");
            }
            let verification = sums.verify(check, file_name, &sha)?;
            keeps_promise(plan.verification, verification, file_name)?;
            let base = Receipt {
                source: url.clone(),
                verification,
                sha256: Some(sha.to_lowercase()),
                ..base
            };
            let content = stage.join("content");
            match format {
                f if f.is_archive() => {
                    progress(Progress::Extract);
                    let files = archive::extract(&dl, *f, &content)?;
                    progress(Progress::Install);
                    place(
                        app,
                        host,
                        paths,
                        &content,
                        &files,
                        Receipt {
                            method: Method::Managed { format: *f },
                            ..base
                        },
                    )?
                }
                Format::Binary | Format::AppImage => {
                    let name = if *format == Format::AppImage {
                        format!("{}.AppImage", plan.id)
                    } else {
                        let stem = app.manifest.binaries.first().map(String::as_str).unwrap_or(&plan.id);
                        format!("{stem}{}", host.platform.exe_suffix())
                    };
                    fs::create_dir_all(&content).map_err(io_at("create", &content))?;
                    let exe = content.join(&name);
                    fs::rename(&dl, &exe).map_err(io_at("move the download to", &exe))?;
                    make_executable(&exe)?;
                    let files = [Extracted {
                        path: PathBuf::from(name),
                        executable: true,
                    }];
                    let gui = base.gui || *format == Format::AppImage;
                    progress(Progress::Install);
                    place(
                        app,
                        host,
                        paths,
                        &content,
                        &files,
                        Receipt {
                            method: Method::Managed { format: *format },
                            gui,
                            ..base
                        },
                    )?
                }
                Format::Dmg => {
                    progress(Progress::Extract);
                    copy_app_from_dmg(&dl, &stage.join("mnt"), &content)?;
                    progress(Progress::Install);
                    place(
                        app,
                        host,
                        paths,
                        &content,
                        &[],
                        Receipt {
                            method: Method::Managed { format: Format::Dmg },
                            ..base
                        },
                    )?
                }
                Format::Msi | Format::Installer | Format::Pkg | Format::Deb | Format::Rpm => {
                    let dir = paths.downloads.join(&plan.id);
                    let _ = fs::remove_dir_all(&dir);
                    fs::create_dir_all(&dir).map_err(io_at("create", &dir))?;
                    let dest = dir.join(sanitize_file_name(file_name));
                    move_path(&dl, &dest)?;
                    progress(Progress::Run(format!("Opening {}", format.label())));
                    open_installer(&dest, *format)?;
                    Receipt {
                        method: Method::Assisted { format: *format },
                        files: vec![dir],
                        ..base
                    }
                }
                _ => bail!("unsupported format"),
            }
        }
    };
    finish(paths, receipt, app)
}

/// Record what is now on disk and move the old names to it. Once the receipt
/// is saved the install worked; old names left behind are only a note.
fn finish(paths: &Paths, mut receipt: Receipt, app: &App) -> Result<Installed> {
    let moved = crate::replace::refresh(&mut receipt, app);
    let kept = receipts::save(paths, &receipt)?;
    settle(paths, &receipt.id);
    // The new receipt has no names the kept one had, so they are given back.
    let why = if moved || kept.is_some() {
        crate::replace::sync(paths).err()
    } else {
        None
    };
    let name = &receipt.name;
    let kept = kept.map(|bad| {
        format!(
            "The old receipt of {name} could not be read, so it was kept as {}. \
             If {name} took over old names before, choose them again.",
            bad.display()
        )
    });
    let why = why.map(|why| format!("The old names could not be moved to the new version of {name}. {why}"));
    let note = [kept, why].into_iter().flatten().reduce(|a, b| format!("{a} {b}"));
    Ok(Installed { receipt, note })
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Removal {
    pub removed: Vec<PathBuf>,
    /// Paths in the receipt that Rustyard refused to touch.
    pub kept: Vec<PathBuf>,
    pub message: Option<String>,
}

pub fn uninstall(r: &Receipt, paths: &Paths, interactive: bool) -> Result<Removal> {
    let mut out = remove(r, paths, interactive)?;
    let (_, note) = give_back_names(r, paths, true);
    out.message = [out.message, note]
        .into_iter()
        .flatten()
        .reduce(|a, b| format!("{a} {b}"));
    Ok(out)
}

/// [`uninstall`] without [`give_back_names`].
pub fn remove(r: &Receipt, paths: &Paths, interactive: bool) -> Result<Removal> {
    let mut out = Removal::default();
    match &r.method {
        Method::Package { manager, package } => {
            manager.command(Task::Remove, package)?.run(interactive)?;
        }
        Method::Assisted { format } => {
            if cfg!(windows) && matches!(format, Format::Msi | Format::Installer) {
                // Only opens the page; removing it there is up to the user.
                let _ = Command::new("explorer").arg("ms-settings:appsfeatures").spawn();
            }
            out.message = Some(format!(
                "{} was installed by the system installer ({}). Remove it from {}.",
                r.name,
                format.label(),
                match format {
                    Format::Msi | Format::Installer => "the list of installed apps, which Rustyard opened",
                    Format::Pkg => "the location the installer chose",
                    _ => "your distribution's software manager",
                }
            ));
        }
        Method::Managed { .. } => {}
    }
    let (own, kept) = own_files(r, paths);
    out.kept = kept;
    for p in &own {
        clear_left_behind(p.parent(), &aside_prefix(p));
        if r.executables.contains(p) {
            clear_link_left_behind(p);
        }
        if fs::symlink_metadata(p).is_ok() {
            remove_path(p)
                .map_err(|e| Error::new(format!("could not remove {} (is it running?): {e}", p.display())))?;
            out.removed.push(p.clone());
        }
    }
    if cfg!(windows) {
        // Only succeeds when the last shortcut in it is gone.
        let _ = fs::remove_dir(&paths.desktop_entries);
    }
    receipts::delete(paths, &r.id)?;
    settle(paths, &r.id);
    Ok(out)
}

/// Give back the old names of the removed `r`. The app is gone either way, so
/// this never fails: whether a name may be left, and what to say. Rustyard
/// itself `stays` or not, and can then try again.
pub fn give_back_names(r: &Receipt, paths: &Paths, stays: bool) -> (bool, Option<String>) {
    // `sync` removes no name while a receipt is unreadable, so take out only
    // this app's names, or they would open the removed program.
    let done = if let Some(note) = crate::replace::uninstall_note(paths, &r.name) {
        crate::replace::release(paths, r).map(|changed| changed.then_some(note))
    } else if !r.replaces.is_empty() || crate::replace::behind(paths) {
        crate::replace::sync(paths).map(|_| None)
    } else {
        Ok(None)
    };
    match done {
        Ok(note) => (false, note),
        Err(why) => {
            let (left, note) = crate::replace::left_note(paths, r, &why, stays);
            (left, Some(note))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub id: String,
    pub name: String,
    pub installed: String,
    pub latest: String,
}

/// Whether a plan may run without the user approving it: an update the user
/// turned auto-update on for. Only verified, portable downloads that need no
/// administrator rights and open no installer qualify; anything else waits
/// for the user.
pub fn unattended(plan: &Plan) -> bool {
    !plan.elevated
        && plan.verification.is_verified()
        && matches!(
            plan.action,
            Action::Download {
                format: Format::Zip | Format::TarGz | Format::TarXz | Format::Binary | Format::AppImage,
                ..
            }
        )
}

/// When a package manager installed an older version than `latest`: says so,
/// for the message after installing.
pub fn behind(r: &Receipt, latest: &str) -> Option<String> {
    let Method::Package { manager, .. } = &r.method else {
        return None;
    };
    version::is_newer(latest, &r.version).then(|| {
        format!(
            "{} does not have {} yet, so {} {} is installed. Update again later.",
            manager.label(),
            version::display(latest),
            r.name,
            version::display(&r.version)
        )
    })
}

/// Updates known from the (synced) index; costs no network requests.
/// Package-manager installs are updated through their package manager, see
/// [`plan_for`].
pub fn updates(index: &Index, installed: &[Receipt]) -> Vec<Update> {
    installed
        .iter()
        .filter_map(|r| {
            let latest = index.app(&r.id)?.meta.latest_version.clone()?;
            // The registry never offers a pulled release; an old cached index might.
            if index.block(&r.id, Some(&latest), None).is_some() {
                return None;
            }
            version::is_newer(&latest, &r.version).then(|| Update {
                id: r.id.clone(),
                name: r.name.clone(),
                installed: r.version.clone(),
                latest,
            })
        })
        .collect()
}
