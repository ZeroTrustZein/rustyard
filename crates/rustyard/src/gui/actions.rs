use super::*;

/// Apps that take over old names: the app, the names, and how.
type Takeovers = Vec<(String, Vec<String>, NameMode)>;

impl Rustyard {
    pub(super) fn run_plans(
        &mut self,
        plans: Vec<Plan>,
        update: bool,
        add_path: bool,
        takeovers: Takeovers,
        watch: bool,
    ) -> Task<Message> {
        let label = if update { "Updating…" } else { "Installing…" };
        let jobs: Vec<(Plan, App, Option<takeover::Names>)> = plans
            .into_iter()
            .filter_map(|p| {
                let app = self.index.app(&p.id).cloned()?;
                let names = takeovers
                    .iter()
                    .find(|(id, ..)| *id == p.id)
                    .filter(|_| p.is_automatic())
                    .map(|(_, names, mode)| (names.clone(), *mode));
                Some((p, app, names))
            })
            .collect();
        if jobs.is_empty() {
            return Task::none();
        }
        for (p, ..) in &jobs {
            self.busy.insert(p.id.clone(), label);
            self.progress.remove(&p.id);
        }
        self.runs += 1;
        let run = self.runs;
        if watch {
            let apps: Vec<(String, String)> = jobs.iter().map(|(p, ..)| (p.id.clone(), p.name.clone())).collect();
            let replacing = jobs.iter().any(|(.., t)| t.is_some());
            self.run = Some(Run::new(run, update, replacing, &apps));
        }
        let (host, paths) = (self.host.clone(), self.paths.clone());
        let (tx, rx) = iced::futures::channel::mpsc::unbounded();
        std::thread::spawn(move || {
            let step = |i: usize, s: Step| drop(tx.unbounded_send(Message::Step(run, i, s)));
            let mut results = Vec::new();
            // What went wrong with old names, said once each.
            let mut notes: Vec<String> = Vec::new();
            let blocked = jobs.iter().any(|(.., t)| t.is_some()).then(replace::blocked).flatten();
            let report = |i: usize| {
                let mut last = None;
                // The card shows bytes too, not only the progress window.
                let mut card = throttled(&jobs[i].0.id, |m| drop(tx.unbounded_send(m)));
                move |p: Progress| {
                    card(p.clone());
                    if let Some(s) = Step::from_progress(p, &mut last) {
                        step(i, s);
                    }
                }
            };
            let plans: Vec<&Plan> = jobs.iter().map(|(p, ..)| p).collect();
            install::fetch_ahead(&plans, &paths, report, |i, download| {
                let (plan, app, takeover) = &jobs[i];
                let r = download.and_then(|d| install::complete(plan, app, &host, &paths, d, false, &mut report(i)));
                let (r, note) = match r {
                    Ok(done) => (Ok(done.receipt), done.note),
                    Err(e) => (Err(e), None),
                };
                let mut said = vec![note];
                if let (Ok(_), Some((names, mode))) = (&r, takeover) {
                    step(i, Step::Rename);
                    said.push(rename_note(&paths, app, names, *mode, blocked.as_deref()));
                }
                for n in said.into_iter().flatten() {
                    if !notes.iter().any(|said| said.ends_with(n.as_str())) {
                        notes.push(n);
                    }
                }
                step(
                    i,
                    match &r {
                        Ok(receipt) => Step::Done(after(receipt, app)),
                        Err(e) => Step::Failed(e.to_string()),
                    },
                );
                results.push((plan.id.clone(), r.map_err(|e| e.to_string())));
            });
            let wants_path = add_path
                && results
                    .iter()
                    .any(|(_, r)| r.as_ref().is_ok_and(|r| !r.executables.is_empty()));
            if let Some(Err(e)) = wants_path.then(|| pathenv::add_bin_to_path(&paths)) {
                notes.insert(0, format!("Could not add Rustyard to your PATH: {e}"));
            }
            let _ = tx.unbounded_send(Message::Done {
                run,
                update,
                installs: results,
                notes,
            });
        });
        Task::run(rx, |m| m)
    }

    /// How to install `plans` without asking, when nothing about them needs
    /// a word from the user: each is a verified download or comes from a
    /// package manager, needs no administrator, and is not a brand-new
    /// project. Old names go as recommended. `None` when the dialog should
    /// ask instead.
    pub(super) fn no_questions(
        &self,
        plans: &[Plan],
        rows: &[takeover::Row],
        replace: bool,
        blocked: Option<&str>,
    ) -> Option<(bool, Takeovers)> {
        let now = rustyard_core::policy::now_secs();
        let plain = |p: &Plan| {
            !p.elevated
                && (install::unattended(p) || matches!(p.action, Action::Package { .. }))
                && self
                    .index
                    .app(&p.id)
                    .is_none_or(|a| a.new_project_warning(p.sha256(), now).is_empty())
        };
        if !plans.iter().all(plain) || (replace && blocked.is_some()) {
            return None;
        }
        let takeovers = if replace {
            Choices::new(rows.to_vec()).takeovers()
        } else {
            Vec::new()
        };
        Some((!pathenv::bin_on_path(&self.paths), takeovers))
    }

    /// Start updates for apps with auto-update on. Plans that cannot run
    /// unattended are left for the user on the Updates page.
    pub(super) fn auto_update(&mut self) -> Task<Message> {
        let apps: Vec<App> = self
            .pending
            .iter()
            .filter(|u| self.config.auto_update.contains(&u.id) && !self.busy.contains_key(&u.id))
            .filter_map(|u| self.index.app(&u.id).cloned())
            .collect();
        if apps.is_empty() {
            return Task::none();
        }
        for a in &apps {
            self.busy.insert(a.id().to_string(), "Preparing…");
        }
        let plan = self.planner();
        work(
            move || {
                apps.iter()
                    .map(|a| plan(a).map_err(|e| format!("{}: {e}", a.manifest.name)))
                    .collect()
            },
            Message::AutoPlans,
        )
    }

    pub(super) fn update_self(&mut self) -> Task<Message> {
        let (Some(release), Some(exe)) = (self.own_release().cloned(), self.exe.clone()) else {
            return Task::none();
        };
        if self.own_update != OwnUpdate::Idle {
            return Task::none();
        }
        self.own_update = OwnUpdate::Running;
        self.own_run = Some(own::OwnRun::new());
        let (paths, platform) = (self.paths.clone(), self.host.platform);
        let (url, index) = (self.config.registry_url.clone(), self.index.clone());
        watch(
            move |report| {
                // The index in memory can be an hour old: go to the newest
                // release. Homebrew installs what it has whatever this says.
                let release = self_update::newest(&paths, &url, &index, &release);
                self_update::update(
                    &release,
                    self_update::Edition::App,
                    platform,
                    &exe,
                    &paths,
                    false,
                    &mut |p| report(p),
                )
                .map_err(|e| e.to_string())
            },
            Message::OwnProgress,
            Message::SelfUpdated,
        )
    }

    fn ask_homebrew(&self) -> Task<Message> {
        if !self.by_homebrew() || self_update::available(&self.index, VERSION).is_none() {
            return Task::none();
        }
        let (index, managed) = (self.index.clone(), self.managed.clone());
        work(
            move || self_update::offered(&index, VERSION, managed.as_ref()),
            Message::HomebrewOffer,
        )
    }

    pub(super) fn auto_update_all(&mut self) -> Task<Message> {
        let own = if self.config.auto_update.contains(self_update::ID) && self.own_managed().is_none() {
            self.update_self()
        } else {
            Task::none()
        };
        Task::batch([own, self.auto_update()])
    }

    /// Remember the answer, so the offer is made once.
    pub(super) fn answer_start_menu(&mut self) {
        self.config.start_menu_answered = true;
        if let Err(e) = self.config.save(&self.paths) {
            self.notify(format!("Could not save settings: {e}"), true);
        }
    }

    fn answer_star(&mut self) {
        self.star_offer = None;
        self.config.star_asked = true;
        if let Err(e) = self.config.save(&self.paths) {
            self.notify(format!("Could not save settings: {e}"), true);
        }
    }

    pub(super) fn notify(&mut self, msg: impl Into<String>, error: bool) {
        self.notice = Some((msg.into(), error));
    }

    fn plan(&self, id: String) -> Task<Message> {
        let Some(app) = self.index.app(&id).cloned().filter(|_| !self.plans.contains_key(&id)) else {
            return Task::none();
        };
        let plan = self.planner();
        work(move || plan(&app), move |r| Message::Planned(id.clone(), r))
    }

    /// Works out how to install an app, or to update it the way it was
    /// installed. Runs off the window's thread.
    pub(super) fn planner(&self) -> impl Fn(&App) -> Result<Plan, String> + Send + 'static {
        let (host, config, installed) = (self.host.clone(), self.config.clone(), self.receipts.clone());
        let pulled = self.index.blocked.clone();
        move |app| {
            let receipt = installed.iter().find(|r| r.id == app.id());
            install::plan_for(app, &host, &config, receipt, &pulled).map_err(|e| dates::in_text(&e.to_string()))
        }
    }

    fn sync(&mut self) -> Task<Message> {
        if self.syncing {
            return Task::none();
        }
        self.syncing = true;
        self.sync_status = "checking…".into();
        let (paths, url, index) = (self.paths.clone(), self.config.registry_url.clone(), self.index.clone());
        work(
            move || match registry::sync(&paths, &url, &index) {
                Ok(registry::SyncOutcome::Updated(i)) => Ok(Some(i)),
                Ok(registry::SyncOutcome::Unchanged) => Ok(None),
                Err(e) => Err(e.to_string()),
            },
            Message::Synced,
        )
    }

    pub(super) fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Nav(p) => {
                self.page = p;
                self.shown = PAGE;
                self.detail = None;
                self.query.clear();
                self.clear_needs();
                if p == Page::Browse {
                    self.category = None;
                }
                return to_top();
            }
            Message::Onboard(act) => return self.walk_update(act),
            Message::Sort(s) => {
                self.sort = s;
                self.shown = PAGE;
                return to_top();
            }
            Message::DesktopOnly(on) => {
                self.desktop_only = on;
                self.shown = PAGE;
                return to_top();
            }
            Message::FilterSearch(filters) => {
                self.search_filters = filters;
                self.shown = PAGE;
                return to_top();
            }
            Message::ToggleCategories => {
                if self.page == Page::Browse && self.detail.is_none() && self.query.is_empty() {
                    self.categories_open = false;
                    self.page = Page::Discover;
                    self.clear_needs();
                } else {
                    self.categories_open = !self.categories_open;
                    if self.categories_open {
                        self.page = Page::Browse;
                        self.category = None;
                        self.detail = None;
                        self.query.clear();
                        self.clear_needs();
                        self.shown = PAGE;
                        return to_top();
                    }
                }
            }
            Message::Feature(at) => {
                let n = self.featured_apps().len().max(1);
                return match at {
                    Some(i) => {
                        self.featured = i % n;
                        Task::none()
                    }
                    None => {
                        self.featured = (self.featured + 1) % n;
                        rotate()
                    }
                };
            }
            Message::More => self.shown = self.shown.saturating_add(PAGE),
            Message::Resized(w) => self.width = w,
            Message::AutoUpdate(id, on) => {
                if on {
                    self.config.auto_update.insert(id);
                } else {
                    self.config.auto_update.remove(&id);
                }
                if let Err(e) = self.config.save(&self.paths) {
                    self.notify(format!("Could not save settings: {e}"), true);
                }
                if on {
                    return self.auto_update_all();
                }
            }
            Message::AutoPlans(plans) => {
                self.busy.retain(|_, s| *s != "Preparing…");
                let mut errors = Vec::new();
                let (ready, held): (Vec<Plan>, Vec<Plan>) = plans
                    .into_iter()
                    .filter_map(|p| p.map_err(|e| errors.push(e)).ok())
                    .partition(install::unattended);
                let mut parts = Vec::new();
                if !held.is_empty() {
                    let names: Vec<&str> = held.iter().map(|p| p.name.as_str()).collect();
                    parts.push(format!(
                        "{} can’t update on its own (not a verified portable download). Update it from Updates.",
                        names.join(", ")
                    ));
                }
                if !errors.is_empty() {
                    let mut text = format!(
                        "Could not prepare an automatic update: {}",
                        errors
                            .iter()
                            .map(|e| e.trim_end().trim_end_matches('.'))
                            .collect::<Vec<_>>()
                            .join("; ")
                    );
                    if !text.ends_with(['.', '!', '?']) {
                        text.push('.');
                    }
                    parts.push(text);
                }
                if !parts.is_empty() {
                    self.notify(parts.join(" "), !errors.is_empty());
                }
                if !ready.is_empty() {
                    return self.run_plans(ready, true, false, Vec::new(), false);
                }
            }
            Message::Query(q) => {
                if q.trim().is_empty() {
                    self.clear_needs();
                }
                self.query = q;
                self.shown = PAGE;
                self.detail = None;
                self.page = Page::Discover;
            }
            Message::FilterInstalled(q) => self.installed_query = q,
            Message::FocusSearch => {
                let id = iced::widget::Id::new(SEARCH);
                return Task::batch([
                    iced::widget::operation::focus(id.clone()),
                    iced::widget::operation::move_cursor_to_end(id),
                ]);
            }
            Message::Category(c) => {
                self.keep_needs_for(c.as_deref());
                self.category = c;
                self.shown = PAGE;
                self.page = Page::Browse;
                self.detail = None;
                self.query.clear();
                return to_top();
            }
            Message::Need(id) => self.toggle_need(id),
            Message::ClearNeeds => {
                self.clear_needs();
                self.shown = PAGE;
            }
            Message::IncludeUnknown(on) => self.include_unknown = on,
            Message::ToggleFeatures => {
                self.features_open = !self.features_open;
                self.feature_find.clear();
            }
            Message::FindFeature(words) => self.feature_find = words,
            Message::Open(id) => {
                self.detail = Some(id.clone());
                self.show_tech = false;
                return Task::batch([self.plan(id), to_top()]);
            }
            Message::Back => {
                self.detail = None;
                return to_top();
            }
            Message::ToggleTech => self.show_tech = !self.show_tech,
            Message::Planned(id, plan) => {
                self.plans.insert(id, plan);
            }
            Message::Install(ids, intent) => {
                if let (Intent::Replace, [id]) = (intent, ids.as_slice())
                    && self.receipt(id).is_some()
                {
                    let id = id.clone();
                    return work(replace::blocked, move |b| Message::ReplaceReady(id.clone(), b));
                }
                let apps: Vec<App> = ids
                    .iter()
                    .filter(|id| !self.busy.contains_key(id.as_str()))
                    .filter_map(|id| self.index.app(id).cloned())
                    .collect();
                if apps.is_empty() {
                    return Task::none();
                }
                for a in &apps {
                    self.busy.insert(a.id().to_string(), "Preparing…");
                }
                let plan = self.planner();
                return work(
                    move || {
                        let plans = apps
                            .iter()
                            .map(|a| plan(a).map_err(|e| format!("{}: {e}", a.manifest.name)))
                            .collect();
                        let blocked = (intent == Intent::Replace).then(replace::blocked).flatten();
                        (plans, blocked)
                    },
                    move |(plans, blocked)| Message::PlansReady(plans, intent, blocked),
                );
            }
            Message::ReplaceReady(id, blocked) => {
                let name = self.receipt(&id).map_or(id.clone(), |r| r.name.clone());
                let row = self.takeover_row(&id, &name, true);
                self.dialog = Some(Dialog::Replace {
                    choices: Choices::new(vec![row]),
                    blocked,
                });
            }
            Message::Choose(i, choice) => match &mut self.dialog {
                Some(Dialog::Install {
                    choices: Some(choices), ..
                })
                | Some(Dialog::Replace { choices, .. }) => choices.set(i, choice),
                _ => {}
            },
            Message::Step(run, i, step) => {
                if let Some(r) = self.run.as_mut().filter(|r| r.id == run)
                    && let Some(row) = r.rows.get_mut(i)
                {
                    row.step = step;
                }
            }
            Message::Tick(at) => {
                self.now = at;
                self.walk_tick();
                if self.frames < 2 {
                    self.frames += 1;
                    if self.frames == 2 {
                        crate::renderer::confirm_started();
                    }
                }
            }
            Message::HideRun => {
                if let Some(r) = &mut self.run {
                    r.hidden = true;
                }
            }
            Message::CloseRun => self.run = None,
            Message::Restore(id) => {
                let paths = self.paths.clone();
                self.busy.insert(id.clone(), "Restoring…");
                return work(
                    move || {
                        let r = replace::restore(&paths, &id).map_err(|e| e.to_string());
                        (id, r)
                    },
                    |(id, r)| Message::Renamed(id, r),
                );
            }
            Message::Renamed(id, r) => {
                self.busy.remove(&id);
                self.receipts = receipts::load_all(&self.paths);
                match r {
                    Ok(m) => self.notify(m, false),
                    Err(e) => self.notify(e, true),
                }
            }
            Message::Copy(s) => return iced::clipboard::write(s),
            Message::PlansReady(plans, intent, blocked) => {
                let mut ok = Vec::new();
                let mut errors = Vec::new();
                for p in plans {
                    match p {
                        Ok(p) => ok.push(p),
                        Err(e) => errors.push(e),
                    }
                }
                self.busy.retain(|_, s| *s != "Preparing…");
                if !errors.is_empty() {
                    self.notify(errors.join("\n"), true);
                }
                if !ok.is_empty() {
                    // An app with its own installer finishes outside Rustyard,
                    // so there is nothing yet for the old name to open.
                    // Nor does an app found only in the app menu have an old name.
                    let rows: Vec<takeover::Row> = ok
                        .iter()
                        .map(|p| {
                            if p.is_automatic() {
                                self.takeover_row(&p.id, &p.name, false)
                            } else {
                                takeover::Row::fixed(&p.id, &p.name)
                            }
                        })
                        .collect();
                    let replace = intent == Intent::Replace && rows.iter().any(takeover::Row::open);
                    if let Some((add_path, takeovers)) = self.no_questions(&ok, &rows, replace, blocked.as_deref()) {
                        return self.run_plans(ok, intent == Intent::Update, add_path, takeovers, false);
                    }
                    self.dialog = Some(Dialog::Install {
                        plans: ok,
                        update: intent == Intent::Update,
                        add_path: !pathenv::bin_on_path(&self.paths),
                        choices: replace.then(|| Choices::new(rows)),
                        blocked,
                    });
                }
            }
            Message::Cancel => self.dialog = None,
            Message::SetAddPath(on) => {
                if let Some(Dialog::Install { add_path, .. }) = &mut self.dialog {
                    *add_path = on;
                }
            }
            Message::Confirm => match self.dialog.take() {
                Some(Dialog::Install {
                    plans,
                    update,
                    add_path,
                    choices,
                    ..
                }) => {
                    let takeovers = choices.map(|c| c.takeovers()).unwrap_or_default();
                    return self.run_plans(plans, update, add_path, takeovers, true);
                }
                Some(Dialog::Replace { choices, .. }) => {
                    let Some((id, names, mode)) = choices.takeovers().into_iter().next() else {
                        return Task::none();
                    };
                    let Some(app) = self.index.app(&id).cloned() else {
                        return Task::none();
                    };
                    self.busy.insert(id.clone(), "Replacing…");
                    let paths = self.paths.clone();
                    return work(
                        move || replace::apply(&paths, &app, &names, mode).map_err(|e| e.to_string()),
                        move |r| Message::Renamed(id.clone(), r),
                    );
                }
                Some(Dialog::Uninstall(r)) => {
                    self.busy.insert(r.id.clone(), "Removing…");
                    let paths = self.paths.clone();
                    let id = r.id.clone();
                    return work(
                        move || {
                            install::uninstall(&r, &paths, false)
                                .map(|out| {
                                    let mut msg = format!("{} was uninstalled.", r.name);
                                    if let Some(m) = out.message {
                                        msg = format!("{msg} {m}");
                                    }
                                    for k in out.kept {
                                        msg = format!(
                                            "{msg} Left in place, because it is not Rustyard's: {}",
                                            k.display()
                                        );
                                    }
                                    msg
                                })
                                .map_err(|e| e.to_string())
                        },
                        move |res| Message::Uninstalled(id.clone(), res),
                    );
                }
                None => {}
            },
            Message::Done {
                run,
                update,
                installs: results,
                notes,
            } => {
                let total = results.len();
                let first_new = results.iter().find_map(|(id, r)| {
                    let r = r.as_ref().ok()?;
                    let finished = !matches!(r.method, Method::Assisted { .. });
                    (finished && self.receipt(id).is_none()).then(|| r.name.clone())
                });
                if !self.config.star_asked && self.star_offer.is_none() {
                    self.star_offer = first_new;
                }
                let mut installed = Vec::new();
                let mut failed = Vec::new();
                for (id, r) in results {
                    self.busy.remove(&id);
                    self.plans.remove(&id);
                    match r {
                        Ok(r) => installed.push(r),
                        Err(e) => {
                            let name = self.index.app(&id).map_or(id, |a| a.manifest.name.clone());
                            failed.push((name, e));
                        }
                    }
                }
                let (line, hint) = summary(&installed, &failed, total, update, &self.receipts);
                self.receipts = receipts::load_all(&self.paths);
                self.refresh_updates();
                let watching = self.run.as_ref().is_some_and(|r| r.id == run && !r.hidden);
                if let Some(r) = self.run.as_mut().filter(|r| r.id == run) {
                    // The rows already say what failed.
                    r.summary = Some((hint.clone(), notes.clone()));
                }
                if !watching {
                    if self.run.as_ref().is_some_and(|r| r.id == run) {
                        self.run = None;
                    }
                    let mut toast = format!("{line}{hint}");
                    for n in &notes {
                        toast = format!("{toast} {n}");
                    }
                    let error = !failed.is_empty() || !notes.is_empty();
                    self.notify(toast, error);
                }
                return self.detail.clone().map_or_else(Task::none, |id| self.plan(id));
            }
            Message::AskUninstall(id) => {
                if let Some(r) = self.receipt(&id).cloned() {
                    self.dialog = Some(Dialog::Uninstall(Box::new(r)));
                }
            }
            Message::Uninstalled(id, res) => {
                self.busy.remove(&id);
                self.plans.remove(&id);
                self.receipts = receipts::load_all(&self.paths);
                self.refresh_updates();
                match res {
                    Ok(m) => self.notify(m, false),
                    Err(e) => self.notify(e, true),
                }
                return self.detail.clone().map_or_else(Task::none, |id| self.plan(id));
            }
            Message::Launch(id) => {
                if let Some(r) = self.receipt(&id)
                    && let Err(e) = install::launch(r, self.index.app(&id))
                {
                    self.notify(e.to_string(), true);
                }
            }
            Message::Url(u) => {
                if !open_url(&u) {
                    self.notify(
                        format!("No browser opened the link, so it was copied instead: {u}. Check your default browser in system settings."),
                        true,
                    );
                    return iced::clipboard::write(u);
                }
            }
            Message::Sync => {
                self.auto_updated = false;
                return self.sync();
            }
            Message::Recheck => {
                let next = work(|| std::thread::sleep(RECHECK), |()| Message::Recheck);
                return Task::batch([self.sync(), next]);
            }
            Message::Synced(r) => {
                self.syncing = false;
                match r {
                    Ok(Some(i)) => {
                        self.index = Arc::new(i);
                        let category = self.list_category().map(str::to_string);
                        self.keep_needs_for(category.as_deref());
                        self.refresh_updates();
                        self.plans.clear();
                        self.sync_status = "updated".into();
                        self.auto_updated = true;
                        let open = self.detail.clone().map_or_else(Task::none, |id| self.plan(id));
                        return Task::batch([
                            self.load_icons(),
                            self.remove_unused_icons(),
                            self.auto_update_all(),
                            open,
                            self.ask_homebrew(),
                        ]);
                    }
                    Ok(None) => {
                        self.sync_status = "up to date".into();
                        let homebrew = self.ask_homebrew();
                        if !self.auto_updated {
                            self.auto_updated = true;
                            return Task::batch([self.auto_update_all(), homebrew]);
                        }
                        return homebrew;
                    }
                    Err(_) => self.sync_status = "offline, using cached".into(),
                }
            }
            Message::Scan => {
                let index = self.index.clone();
                return work(
                    move || {
                        oxidize::scan(&index)
                            .into_iter()
                            .map(|f| Found {
                                incumbent: f.incumbent.name.clone(),
                                path: f.found_at.display().to_string(),
                                commands: f.commands.clone(),
                                alternatives: f
                                    .alternatives
                                    .iter()
                                    .map(|(a, rel, n)| (a.id().to_string(), *rel, n.map(str::to_string)))
                                    .collect(),
                                partial: f.partial_rust.iter().map(|a| a.id().to_string()).collect(),
                            })
                            .collect()
                    },
                    Message::Scanned,
                );
            }
            Message::Scanned(found) => {
                self.found = Some(found);
                self.walk_scanned();
            }
            Message::Pick(id, on) => {
                if on {
                    self.picked.insert(id);
                } else {
                    self.picked.remove(&id);
                }
            }
            Message::SetTheme(t) => {
                self.config.theme = t;
                if let Err(e) = self.config.save(&self.paths) {
                    self.notify(format!("Could not save settings: {e}"), true);
                }
            }
            Message::UsePackageManagers(on) => {
                self.config.use_package_managers = on;
                self.plans.clear();
                if let Err(e) = self.config.save(&self.paths) {
                    self.notify(format!("Could not save settings: {e}"), true);
                }
            }
            Message::InstallWith(choice) => {
                self.config.install_with = choice;
                self.plans.clear();
                if let Err(e) = self.config.save(&self.paths) {
                    self.notify(format!("Could not save settings: {e}"), true);
                }
            }
            Message::StartMenu(on) => {
                let paths = self.paths.clone();
                self.answer_start_menu();
                return work(
                    move || {
                        if on {
                            start_menu::add_own(&paths)
                        } else {
                            start_menu::remove_own(&paths)
                        }
                        .map(|()| start_menu::own_state(&paths))
                        .map_err(|e| e.to_string())
                    },
                    Message::StartMenuDone,
                );
            }
            Message::SkipStartMenu => self.answer_start_menu(),
            Message::StarRustyard => {
                self.answer_star();
                return self.update(Message::Url(REPO.to_string()));
            }
            Message::SkipStar => self.answer_star(),
            Message::InstallSelf => {
                let Some(exe) = self.exe.clone() else {
                    return Task::none();
                };
                let paths = self.paths.clone();
                return work(
                    move || {
                        self_install::install(&paths, VERSION, &exe)
                            .map(|i| i.exe)
                            .map_err(|e| e.to_string())
                    },
                    Message::SelfInstalled,
                );
            }
            // Hand over to the installed copy, so the Start menu one is what runs.
            Message::SelfInstalled(Ok(exe)) => {
                self.answer_start_menu();
                if std::process::Command::new(&exe).spawn().is_ok() {
                    return iced::exit();
                }
                self.installable = false;
                self.notify("Rustyard is installed. Open it from the Start menu.", false);
            }
            Message::SelfInstalled(Err(e)) => self.notify(e, true),
            Message::UpdateSelf => return self.update_self(),
            Message::OwnProgress(p) => {
                if let Some(run) = &mut self.own_run {
                    run.take(p);
                }
            }
            Message::ToggleOwnLog => {
                if let Some(run) = &mut self.own_run {
                    run.open = !run.open;
                }
            }
            Message::HomebrewOffer(r) => self.homebrew_offer = r,
            Message::SelfUpdated(r) => {
                let r = r.map(drop);
                if let Some(run) = &mut self.own_run {
                    run.end(r.clone());
                }
                match r {
                    Ok(()) => self.own_update = OwnUpdate::Done,
                    // The banner has the whole story; this reaches other pages.
                    Err(_) => {
                        self.own_update = OwnUpdate::Idle;
                        self.notify("Rustyard was not updated. Updates shows what went wrong.", true);
                    }
                }
            }
            Message::Restart => {
                let started = self.exe.as_ref().map(|exe| std::process::Command::new(exe).spawn());
                match started {
                    Some(Ok(_)) => return iced::exit(),
                    _ => self.notify("Rustyard could not restart. Close it and open it again.", true),
                }
            }
            Message::StartMenuDone(r) => match r {
                Ok(state) => {
                    self.start_menu = Some(state);
                    let done = match state {
                        Own::Missing => "Rustyard is no longer in the Start menu.",
                        Own::Scoop => "Rustyard's own entry is gone. Scoop's, under Scoop Apps, stays.",
                        _ => "Rustyard is in the Start menu. Search for it there.",
                    };
                    self.notify(done, false);
                }
                Err(e) => self.notify(e, true),
            },
            Message::AddPath => {
                let paths = self.paths.clone();
                return work(
                    move || pathenv::add_bin_to_path(&paths).map_err(|e| e.to_string()),
                    Message::PathAdded,
                );
            }
            Message::PathAdded(r) => {
                self.path_status = Some(match r {
                    Ok(m) | Err(m) => m,
                })
            }
            Message::SystemTheme(mode) => self.system_dark = Some(mode == Mode::Dark),
            Message::Dismiss => self.notice = None,
            Message::Progress(id, p) => {
                self.progress.insert(id, p);
            }
            Message::Window(op) => return chrome::apply(op),
            Message::Icons(list) => self.icons.extend(list.into_iter().map(|(url, h)| (url, Some(h)))),
        }
        Task::none()
    }
}

/// What to know about an app once it is installed, if anything.
fn after(r: &Receipt, app: &App) -> Option<String> {
    let latest = app.meta.latest_version.as_deref();
    if let Some(behind) = latest.and_then(|l| install::behind(r, l)) {
        return Some(behind);
    }
    match &r.method {
        Method::Assisted { .. } => Some("Finish the installation in the installer window.".into()),
        Method::Package { manager, .. } => Some(format!("Installed with {}.", manager.label())),
        Method::Managed { .. } => None,
    }
}

/// How a run went, in one line: what happened, and what to do now (with a
/// leading space, or empty). The toast shows both; the progress window,
/// whose rows say what happened, only the second. `before` is the receipts
/// as they were, to tell an update that changed nothing.
fn summary(
    installed: &[Receipt],
    failed: &[(String, String)],
    total: usize,
    update: bool,
    before: &[Receipt],
) -> (String, String) {
    let done = if update { "updated" } else { "installed" };
    let unchanged = |r: &Receipt| update && before.iter().any(|b| b.id == r.id && b.version == r.version);
    let terminal = installed.iter().any(|r| !r.gui && !r.executables.is_empty());
    let assisted: Vec<&str> = installed
        .iter()
        .filter(|r| matches!(r.method, Method::Assisted { .. }))
        .map(|r| r.name.as_str())
        .collect();
    let line = match (installed, failed) {
        ([r], []) if !update && !r.replaces.is_empty() => {
            let names: Vec<&str> = r.replaces.iter().map(|t| t.command.as_str()).collect();
            format!("{} is {done}. Typing {} now opens it.", r.name, names.join(" or "))
        }
        ([r], []) if unchanged(r) => already_newest(r),
        ([r], []) => format!("{} is {done}.", r.name),
        (_, []) => {
            let same: Vec<&str> = installed
                .iter()
                .filter(|r| unchanged(r))
                .map(|r| r.name.as_str())
                .collect();
            match installed.len() - same.len() {
                _ if same.is_empty() => format!("{} apps {done}.", installed.len()),
                0 => format!("Nothing newer for {}.", same.join(", ")),
                1 => format!("1 app {done}. Nothing newer for {}.", same.join(", ")),
                n => format!("{n} apps {done}. Nothing newer for {}.", same.join(", ")),
            }
        }
        ([], [(id, e)]) if total == 1 => format!("{id} was not {done}: {e}"),
        _ => format!(
            "{} of {total} {done}; {} failed.",
            installed.len(),
            failed.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>().join(", ")
        ),
    };
    let mut hint = String::new();
    if terminal && !update {
        hint.push_str(if installed.len() == 1 {
            " Open a new terminal to use it."
        } else {
            " Open a new terminal to use them."
        });
    }
    if !assisted.is_empty() {
        hint.push_str(&format!(" Finish {} in its installer window.", assisted.join(", ")));
    }
    (line, hint)
}

fn already_newest(r: &Receipt) -> String {
    let current = version::titled(&r.name, &r.version);
    match &r.method {
        Method::Package { manager, .. } => {
            format!("{current} is already the newest version {} has.", manager.label())
        }
        _ => format!("{current} is already the newest version."),
    }
}

/// Let the installed app take over `names`. Returns what to tell the user when
/// the names do not open it everywhere; `blocked` is [`replace::blocked`].
fn rename_note(paths: &Paths, app: &App, names: &[String], mode: NameMode, blocked: Option<&str>) -> Option<String> {
    match replace::apply(paths, app, names, mode) {
        Err(e) => Some(e.to_string()),
        // Done, but a shell will not see it yet.
        Ok(m) if blocked == Some(m.as_str()) => Some(short_blocked()),
        Ok(_) => None,
    }
}

/// The PowerShell warning, short enough to sit under a list.
pub(super) fn short_blocked() -> String {
    "PowerShell blocks profile scripts here, so the old names still open the old programs there.".into()
}

#[cfg(test)]
mod rename_note_tests;
#[cfg(test)]
mod summary_tests;
