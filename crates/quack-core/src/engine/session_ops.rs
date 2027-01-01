//! Session persistence, replay, export, forking, worktrees, and undo/rewind.

use super::*;

impl Engine {
    /// Load the requested session, if any, and reopen its log for appending. Returns its
    /// history and plan checklist; `None` when there is nothing to load or it failed (with
    /// a warning).
    pub(super) fn open_saved(
        &mut self,
        resume: &Resume,
        setup: &Setup,
    ) -> Option<(Vec<Message>, String, session::LoadedSkills)> {
        let entry = match session::find(&self.config, resume) {
            Ok(Some(e)) => e,
            Ok(None) => return None,
            Err(e) => {
                self.resume_failed(format!("cannot resume: {e}"));
                return None;
            }
        };
        if self.session.id.0 == entry.id {
            self.resume_failed("already in this session".into());
            return None;
        }
        let ps = session::project_sessions(&self.config);
        let log = ps.reopen(entry.clone());
        if log
            .as_ref()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
        {
            self.resume_failed(format!(
                "session {} is already open · switch to that job or close it first",
                entry.id
            ));
            return None;
        }
        let records = match ps.read(&entry) {
            Ok(r) => r,
            Err(e) => {
                self.resume_failed(format!("cannot read session {}: {e}", entry.id));
                return None;
            }
        };
        let session::Replayed {
            history,
            items,
            turns,
            plan,
            loaded_skills,
            mcp_usage,
            planner_start,
            session_context,
            saved_tours,
        } = session::replay(&records);
        self.saved_plan_start = planner_start;
        self.saved_session_context = session_context;
        self.cancel_tour();
        self.cancel_review();
        self.saved_tours = saved_tours;
        setup.set_session_context(self.saved_session_context.clone());
        self.saved_mode = session::modes(&records);
        self.reasoning_efforts = session::reasoning_efforts(&records);
        self.stats = Arc::new(Mutex::new(crate::stats::Stats::from_log(&records)));
        let egress = session::egress_entries(&records);
        self.ledger.reset(&egress);
        self.reset_secret_allowlist();
        self.log = None;
        match log {
            Ok(log) => {
                let log = Arc::new(Mutex::new(log));
                session::record(
                    Some(&log),
                    "resume",
                    serde_json::json!({ "model": setup.model_ref, "version": env!("CARGO_PKG_VERSION") }),
                );
                self.log = Some(log);
            }
            Err(e) => self.warn(format!(
                "session log is read-only ({e}); new turns will not be saved"
            )),
        }
        self.sync_ledger_log();
        self.session.id = SessionId(entry.id.clone());
        self.turns = turns;
        let max_cp_turn = self
            .checkpoints()
            .map_or(Ok(0), |cp| cp.max_turn())
            .unwrap_or_else(|e| {
                self.warn(format!("could not recover saved file changes: {e}"));
                0
            });
        self.next_turn = self.next_turn.max(u64::from(turns)).max(max_cp_turn);
        self.title_tasks = JoinSet::new();
        self.pending_title = None;
        self.set_title(Some(entry.title));
        self.configure_reasoning(setup);
        self.emit(Event::SessionResumed {
            session: Box::new(self.session.clone()),
            items: items.into(),
        });
        self.mcp_usage = Arc::new(Mutex::new(mcp_usage));
        self.emit_mcp_usage();
        let (entries, stats) = self.ledger.snapshot();
        self.emit(Event::EgressLedger { entries, stats });
        Some((history, plan, loaded_skills))
    }

    /// `/export`: the transcript so far, from the session log. Reading and rendering
    /// can be the whole session in text, so it stays off the async runtime.
    pub(super) async fn export(&mut self, format: ExportFormat, path: Option<&str>) {
        self.sync_log();
        let Some(entry) = self
            .log
            .as_ref()
            .and_then(|l| l.lock().ok().map(|l| l.entry.clone()))
        else {
            return self
                .warn("nothing to export yet: the session starts with its first message".into());
        };
        let ps = session::project_sessions(&self.config);
        let id = self.session.id.0.clone();
        let title = self.title.clone();
        let cwd = self.session.cwd.clone();
        let name = path
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_owned);
        let written = tokio::task::spawn_blocking(move || {
            let records = ps.read(&entry)?;
            let items = session::replay(&records).items;
            let started = quack_store::time::date(entry.started);
            let header = crate::export::Header {
                id: &id,
                title: title.as_deref(),
                model: &entry.model,
                started: &started,
            };
            let text = crate::export::render(format, &header, &items);
            let name = name.unwrap_or_else(|| crate::export::file_name(&header, format));
            let file = std::path::Path::new(&cwd)
                .join(quack_config::expand_home(&name, &|k| std::env::var_os(k)));
            std::fs::write(&file, text).map(|()| file)
        })
        .await
        .unwrap_or_else(|e| {
            tracing::error!("the export task failed: {e}");
            Err(std::io::Error::other("the export task failed"))
        });
        match written {
            Ok(file) => self.emit(Event::Notice {
                message: format!("exported the transcript to {}", file.display()),
            }),
            Err(e) => self.warn(format!("cannot read or write the transcript: {e}")),
        }
    }

    /// `/fork`: go on in a new session that starts as a copy of this one, with its undo
    /// points. The original is left as it is; `session_start` names it as `parent`.
    pub(super) async fn fork_session(&mut self, title: Option<String>) {
        self.sync_log();
        let Some((entry, dir)) = self
            .log
            .as_ref()
            .and_then(|l| l.lock().ok().map(|l| (l.entry.clone(), l.dir())))
        else {
            return self
                .warn("nothing to fork yet: the session starts with its first message".into());
        };
        let ps = session::project_sessions(&self.config);
        let id = new_session_id();
        let task_id = id.clone();
        let cwd = self.session.cwd.clone();
        let profile = self.session.profile.clone();
        let forked = tokio::task::spawn_blocking(move || {
            ps.read(&entry).and_then(|records| {
                let mut log = ps.create(&task_id.0, &entry.model)?;
                log.append(
                    "session_start",
                    serde_json::json!({
                        "version": env!("CARGO_PKG_VERSION"),
                        "os": std::env::consts::OS,
                        "cwd": cwd,
                        "model": entry.model,
                        "profile": profile,
                        "parent": entry.id,
                        "at": records.len(),
                    }),
                )?;
                // Resume records repair dangling calls in place, keeping later indices valid.
                for r in records.iter().filter(|r| r.kind != "session_start") {
                    log.copy(r)?;
                }
                copy_dir(&dir.join("checkpoints"), &log.dir().join("checkpoints"))?;
                Ok((log, session::replay(&records).items))
            })
        })
        .await
        .unwrap_or_else(|e| {
            tracing::error!("the session fork task failed: {e}");
            Err(std::io::Error::other("the session fork task failed"))
        });
        let (log, items) = match forked {
            Ok(fork) => fork,
            Err(e) => return self.warn(format!("cannot fork this session: {e}")),
        };
        let parent = std::mem::replace(&mut self.session.id, id);
        if let Some(c) = &mut self.convo {
            c.responses_session = Arc::default();
        }
        self.log = Some(Arc::new(Mutex::new(log)));
        self.sync_ledger_log();
        let title = title
            .map(|title| title.trim().to_owned())
            .filter(|title| !title.is_empty())
            .or_else(|| self.title.as_ref().map(|title| format!("{title} (fork)")));
        self.title_tasks = JoinSet::new();
        self.pending_title = None;
        if let Some(title) = title {
            self.save_title(title);
        } else {
            self.set_title(None);
        }
        self.sync_log();
        self.emit(Event::SessionConfigured {
            session: Box::new(self.session.clone()),
        });
        self.emit(Event::SessionResumed {
            session: Box::new(self.session.clone()),
            items: items.into_boxed_slice(),
        });
        self.emit_mcp_usage();
        let short: String = parent.0.chars().take(8).collect();
        self.emit(Event::Notice {
            message: format!(
                "forked: this is a new session, and the original is unchanged (/resume {short})"
            ),
        });
    }

    /// Create a git worktree under `.quack/worktrees/<name>` on branch `quack/<name>`,
    /// copy the current session log (when present) into the worktree's project history,
    /// and reload the engine rooted in that worktree while keeping history and model.
    pub(super) async fn fork_worktree(
        &mut self,
        name: Option<String>,
        reload: mpsc::Sender<Reload>,
    ) {
        self.sync_log();
        let id = new_session_id();
        let short_id: String = id.0.chars().take(8).collect();
        let wt_name = match name {
            Some(n) if !n.trim().is_empty() => n.trim().to_owned(),
            _ => format!("wt-{short_id}"),
        };
        let repo_root = self.config.dirs.workspace_root.clone();
        let cfg = self.config.clone();
        let existing_log = self
            .log
            .as_ref()
            .and_then(|l| l.lock().ok().map(|l| (l.entry.clone(), l.dir())));
        let old_ps = session::project_sessions(&self.config);
        let profile = self.session.profile.clone();
        let task_id = id.clone();
        let task_name = wt_name.clone();

        let created = tokio::task::spawn_blocking(move || {
            let wt = quack_store::worktree::create_or_open(&repo_root, &task_name, false)?;
            let loaded = cfg
                .reload_in_cwd(wt.path.clone())
                .map_err(|e| format!("cannot load worktree config: {e}"))?;
            let new_ps = session::project_sessions(&loaded);
            let new_log = match existing_log {
                Some((entry, dir)) => {
                    let records = old_ps
                        .read(&entry)
                        .map_err(|e| format!("cannot read session log: {e}"))?;
                    let mut log = new_ps
                        .create(&task_id.0, &entry.model)
                        .map_err(|e| format!("cannot create worktree session: {e}"))?;
                    log.append(
                        "session_start",
                        serde_json::json!({
                            "version": env!("CARGO_PKG_VERSION"),
                            "os": std::env::consts::OS,
                            "cwd": wt.path.display().to_string(),
                            "model": entry.model,
                            "profile": profile,
                            "parent": entry.id,
                            "at": records.len(),
                            "worktree": wt.path.display().to_string(),
                            "branch": wt.branch,
                        }),
                    )
                    .map_err(|e| format!("cannot write worktree session_start: {e}"))?;
                    for r in records
                        .iter()
                        .filter(|r| !matches!(r.kind.as_str(), "session_start" | "session_context"))
                    {
                        log.copy(r)
                            .map_err(|e| format!("cannot copy session record: {e}"))?;
                    }
                    let _ = copy_dir(&dir.join("checkpoints"), &log.dir().join("checkpoints"));
                    Some(log)
                }
                None => None,
            };
            Ok::<_, String>((wt, loaded, new_log))
        })
        .await
        .unwrap_or_else(|e| Err(format!("worktree fork task failed: {e}")));

        let (wt, loaded, new_log) = match created {
            Ok(v) => v,
            Err(e) => return self.warn(format!("cannot create worktree: {e}")),
        };

        let wt_path = wt.path.display().to_string();
        let wt_branch = wt.branch.clone();
        self.session.id = id.clone();
        self.session.cwd = wt_path.clone();
        self.saved_session_context = None;
        self.log = new_log.map(|l| Arc::new(Mutex::new(l)));
        self.sync_ledger_log();
        let title = self
            .title
            .as_ref()
            .map(|t| format!("{t} ({wt_name})"))
            .or_else(|| Some(format!("worktree {wt_name}")));
        self.title_tasks = JoinSet::new();
        self.pending_title = None;
        self.set_title(title);
        self.sync_log();

        self.emit(Event::WorktreeCreated {
            path: wt_path.clone(),
            branch: wt_branch.clone(),
            session_id: id,
        });
        self.emit(Event::Notice {
            message: format!(
                "forked into worktree {wt_path} on branch {wt_branch} (original repo unchanged)"
            ),
        });

        self.reloading = true;
        self.on_reread(Ok(Box::new(loaded)), None, &reload).await;
    }

    /// Replace the conversation with a saved session (keeping the model) or an empty
    /// session (defaulting to the configured default model).
    pub(super) fn switch_session(&mut self, target: Option<SessionId>) {
        let resumed = target.is_some();
        // Start from the session's own model, not the previous session's planner.
        // For a new session, restore silently so we don't emit an intermediate model
        // switch or record one in the closing session's log.
        if resumed {
            self.restore_editor();
        } else if let Some(c) = &mut self.convo
            && let Some(editor) = c.editor.take()
        {
            c.setup = editor;
            c.reset_transient();
            c.plan_start = None;
            self.session.model = Some(c.setup.model_ref.clone());
            self.session.profile = c.setup.profile.id.clone();
            c.setup.provider.set_ledger(self.ledger.clone());
        }
        let Some(setup) = self.convo.as_ref().map(|c| c.setup.clone()) else {
            return self.warn("no model is ready; sessions open once one is".into());
        };
        if target.as_ref() == Some(&self.session.id) {
            return self.warn("already in this session".into());
        }
        let source = if resumed { "resume" } else { "new" };
        if let Some(end) = self.session_hooks(HookEvent::SessionEnd, "switch") {
            drop(end); // runs on; nothing waits for it
        }
        let (history, plan, loaded_skills) = match target {
            Some(id) => {
                self.sync_log();
                match self.open_saved(&Resume::Id(id.0), &setup) {
                    Some(h) => h,
                    None => return,
                }
            }
            None => {
                self.sync_log();
                self.log = None;
                self.sync_ledger_log();
                self.ledger.reset(&[]);
                self.reset_secret_allowlist();
                self.reasoning_efforts.clear();
                self.saved_mode = None;
                self.saved_plan_start = None;
                self.saved_session_context = None;
                setup.set_session_context(None);
                self.session.id = new_session_id();
                self.stats = Arc::default();
                self.mcp_usage = Arc::default();
                self.turns = 0;
                self.title_tasks = JoinSet::new();
                self.pending_title = None;
                self.cancel_tour();
                self.cancel_review();
                self.saved_tours.clear();
                self.set_title(None);
                self.emit(Event::EgressLedger {
                    entries: Vec::new(),
                    stats: Default::default(),
                });
                (Vec::new(), String::new(), session::LoadedSkills::default())
            }
        };
        let skill_names = loaded_skills.names();
        self.skills_changed = false;
        let (perms, warnings) = startup::configured_permissions(&self.config, &setup.tool_ctx);
        for warning in warnings {
            self.warn(format!("[permissions]: {warning}"));
        }
        if let Some(c) = &mut self.convo {
            // Session approvals and the plan belong to the session they were made in.
            c.perms = Arc::new(Mutex::new(perms));
            c.nested = nested(&self.config, &c.setup, &history);
            c.loaded_skills = Arc::new(Mutex::new(loaded_skills));
            c.history = Some(history);
            c.plan_start = None;
            c.setup.tool_ctx.plan.restore(&plan);
            c.reset_transient();
        }
        self.pool = None;
        self.restore_modes();
        self.emit(Event::Plan { checklist: plan });
        self.emit(Event::LoadedSkills {
            skills: skill_names,
        });
        self.emit_mode();
        if !resumed {
            self.emit_mcp_usage();
        }
        self.start_context = self.session_hooks(HookEvent::SessionStart, source);
        if !resumed
            && let Some((provider, model)) = self.new_session_model()
            && !setup_ops::matches_setup(&setup, &provider, &model)
        {
            self.switch_to(Role::NewSession, provider, model);
            return;
        }
        if let Some(setup) = self.convo.as_ref().map(|c| c.setup.clone()) {
            self.configure_reasoning(&setup);
        }
        if self.in_plan_mode() {
            self.start_planner();
        }
        self.emit(Event::SessionConfigured {
            session: Box::new(self.session.clone()),
        });
        if resumed {
            self.stats_report();
        }
    }

    pub(super) fn list_sessions(&self) {
        let now = quack_store::time::unix_now();
        let sessions = session::project_sessions(&self.config)
            .list()
            .into_iter()
            .map(|e| SessionSummary {
                current: e.id == self.session.id.0,
                id: SessionId(e.id),
                title: e.title,
                model: e.model,
                turns: e.turns,
                age: quack_store::time::age(e.updated, now),
                started: quack_store::time::date(e.started),
            })
            .collect();
        self.emit(Event::SessionList { sessions });
    }

    pub(super) fn checkpoints(&self) -> Option<Arc<Checkpoints>> {
        if !self.config.settings.sessions.checkpoints {
            return None;
        }
        let dir = self.log.as_ref()?.lock().ok()?.dir().join("checkpoints");
        Some(Arc::new(Checkpoints::open(dir)))
    }

    pub(super) fn undo(&mut self, force: bool) {
        if self.running.is_some() {
            return self.warn("wait for the current turn to finish before /undo".into());
        }
        let Some(cp) = self.checkpoints() else {
            return self.warn("nothing to undo in this session".into());
        };
        let last = match cp.last_call() {
            Ok(last) => last,
            Err(e) => return self.warn(format!("undo failed: {e}")),
        };
        if last.is_empty() {
            return self.warn("nothing to undo in this session yet".into());
        }
        let root = &self.config.dirs.workspace_root;
        let show = |p: &PathBuf| {
            p.strip_prefix(root)
                .unwrap_or(p)
                .display()
                .to_string()
                .replace('\\', "/")
        };
        match cp.restore(&last, force) {
            Ok(r) => {
                let restored: Vec<String> = r.restored.iter().map(show).collect();
                if !restored.is_empty() {
                    self.notes.push(format!(
                        "[The user undid your last change to {}; the file is back to how it was before that change.]",
                        restored.join(", ")
                    ));
                }
                self.emit(Event::FilesRestored {
                    restored,
                    conflicts: r.conflicts.iter().map(show).collect(),
                });
            }
            Err(e) => self.warn(format!("undo failed: {e}")),
        }
    }

    async fn read_net_diff(
        &mut self,
        scope: quack_protocol::DiffScope,
    ) -> quack_protocol::NetDiffReport {
        let cp = self.checkpoints();
        let root = self.config.dirs.workspace_root.clone();
        let report = tokio::task::spawn_blocking(move || {
            crate::net_diff::compute(cp.as_deref(), &root, scope)
        })
        .await;
        match report {
            Ok(Ok(report)) => return report,
            Ok(Err(e)) => self.warn(format!("could not read saved file changes: {e}")),
            Err(e) => self.warn(format!("could not compute file changes: {e}")),
        }
        quack_protocol::NetDiffReport {
            scope,
            fingerprint: 0,
            turn: None,
            files: Vec::new(),
            total_adds: 0,
            total_dels: 0,
        }
    }

    pub(super) async fn get_net_diff(&mut self, scope: quack_protocol::DiffScope) {
        let report = self.read_net_diff(scope).await;
        self.emit(Event::NetDiff {
            report: Box::new(report),
        });
    }

    pub(super) async fn reject_hunk(
        &mut self,
        scope: quack_protocol::DiffScope,
        path: String,
        hunk_id: String,
        expected_disk_hash: Option<u64>,
    ) {
        if self.running.is_some() {
            return self
                .warn("wait for the current turn to finish before rejecting diff hunks".into());
        }
        let Some(cp) = self.checkpoints() else {
            return self.warn("no file changes are recorded in this session yet".into());
        };
        let root = self.config.dirs.workspace_root.clone();
        let res = tokio::task::spawn_blocking(move || {
            crate::net_diff::reject_hunk(&cp, &root, scope, &path, &hunk_id, expected_disk_hash)
        })
        .await
        .unwrap_or_else(|e| {
            Err(crate::net_diff::RevertError {
                message: format!("hunk revert task failed: {e}"),
                refreshed: None,
            })
        });
        self.finish_revert(res).await;
    }

    pub(super) async fn revert_diff_file(
        &mut self,
        scope: quack_protocol::DiffScope,
        path: String,
        expected_disk_hash: Option<u64>,
    ) {
        if self.running.is_some() {
            return self.warn("wait for the current turn to finish before reverting files".into());
        }
        let Some(cp) = self.checkpoints() else {
            return self.warn("no file changes are recorded in this session yet".into());
        };
        let root = self.config.dirs.workspace_root.clone();
        let res = tokio::task::spawn_blocking(move || {
            crate::net_diff::revert_file(&cp, &root, scope, &path, expected_disk_hash)
        })
        .await
        .unwrap_or_else(|e| {
            Err(crate::net_diff::RevertError {
                message: format!("file revert task failed: {e}"),
                refreshed: None,
            })
        });
        self.finish_revert(res).await;
    }

    async fn finish_revert(
        &mut self,
        res: Result<crate::net_diff::RevertOutcome, crate::net_diff::RevertError>,
    ) {
        match res {
            Ok(outcome) => {
                if let Some(c) = &self.convo {
                    c.setup.tool_ctx.reads.invalidate(&outcome.abs_path);
                    if let Some(editor) = &c.editor {
                        editor.tool_ctx.reads.invalidate(&outcome.abs_path);
                    }
                }
                let change_kind = if outcome.abs_path.exists() {
                    quack_lsp::WatchChangeType::Changed
                } else {
                    quack_lsp::WatchChangeType::Deleted
                };
                self.lsp
                    .notify_watched_files(&[(outcome.abs_path, change_kind)])
                    .await;
                self.notes.push(outcome.note);
                self.emit(Event::NetDiff {
                    report: Box::new(outcome.report),
                });
            }
            Err(err) => {
                self.warn(err.message);
                if let Some(report) = err.refreshed {
                    self.emit(Event::NetDiff {
                        report: Box::new(report),
                    });
                }
            }
        }
    }

    pub(super) fn cancel_tour(&mut self) {
        if let Some(cancel) = self.active_tour.take() {
            cancel.cancel();
        }
        self.tour_tasks.abort_all();
    }

    pub(super) async fn start_tour(&mut self, scope: quack_protocol::DiffScope, regenerate: bool) {
        if self.running.is_some() {
            self.emit(Event::TourUpdated {
                report: Box::new(quack_protocol::TourReport {
                    scope,
                    fingerprint: 0,
                    status: quack_protocol::TourStatus::Error {
                        message:
                            "Wait for the current turn to finish before starting a walkthrough."
                                .into(),
                    },
                    summary: String::new(),
                    steps: Vec::new(),
                }),
            });
            return;
        }
        let Some((setup, user_context)) = self.convo.as_ref().map(|c| {
            let ctx = c
                .history
                .as_deref()
                .map(crate::tour::recent_user_context)
                .unwrap_or_default();
            (c.setup.clone(), ctx)
        }) else {
            self.emit(Event::TourUpdated {
                report: Box::new(quack_protocol::TourReport {
                    scope,
                    fingerprint: 0,
                    status: quack_protocol::TourStatus::Error {
                        message: "No model is configured yet · run /setup or /models first.".into(),
                    },
                    summary: String::new(),
                    steps: Vec::new(),
                }),
            });
            return;
        };

        let diff = self.read_net_diff(scope).await;

        if diff.files.is_empty() {
            self.emit(Event::TourUpdated {
                report: Box::new(quack_protocol::TourReport {
                    scope,
                    fingerprint: diff.fingerprint,
                    status: quack_protocol::TourStatus::Error {
                        message: format!(
                            "No active file changes in {} to walk through yet.",
                            scope.label()
                        ),
                    },
                    summary: String::new(),
                    steps: Vec::new(),
                }),
            });
            return;
        }

        if !regenerate
            && let Some(cached) = self.saved_tours.get(&scope)
            && cached.fingerprint == diff.fingerprint
            && cached.status == quack_protocol::TourStatus::Ready
        {
            self.emit(Event::TourUpdated {
                report: Box::new(cached.clone()),
            });
            return;
        }

        self.cancel_tour();
        let cancel = CancellationToken::new();
        self.active_tour = Some(cancel.clone());
        let fingerprint = diff.fingerprint;
        self.emit(Event::TourUpdated {
            report: Box::new(quack_protocol::TourReport {
                scope,
                fingerprint,
                status: quack_protocol::TourStatus::Generating,
                summary: String::new(),
                steps: Vec::new(),
            }),
        });

        let session_id = self.session.id.clone();
        let job = crate::tour::TourJob {
            setup,
            diff,
            user_context,
            network: self.config.settings.network.clone(),
            ledger: self.ledger.clone(),
            secret_allowlist: self.secret_allowlist.clone(),
            approvals: self.approvals.clone(),
            prompt_lock: self.prompt_lock.clone(),
            stats: self.stats.clone(),
            log: self.log.clone(),
            tx: self.tx.clone(),
            cancel,
        };
        self.tour_tasks
            .spawn(async move { (session_id, crate::tour::run(job).await) });
    }

    pub(super) fn cancel_review(&mut self) {
        if let Some(cancel) = self.active_review.take() {
            cancel.cancel();
        }
        self.review_tasks.abort_all();
    }

    pub(super) async fn queue_review(
        &mut self,
        scope: quack_protocol::DiffScope,
        repair: bool,
        done: &mpsc::Sender<(TurnId, Vec<Message>)>,
        reload: &mpsc::Sender<Reload>,
    ) {
        self.queued.push_back(Queued::Review { scope, repair });
        self.next_queued(done, reload).await;
    }

    pub(super) async fn start_review(&mut self, scope: quack_protocol::DiffScope, repair: bool) {
        let Some((setup, perms, user_context)) = self.convo.as_ref().map(|c| {
            let ctx = c
                .history
                .as_deref()
                .map(crate::review::review_user_context)
                .unwrap_or_default();
            (c.setup.clone(), c.perms.clone(), ctx)
        }) else {
            self.emit(Event::ReviewUpdated {
                report: Box::new(quack_protocol::ReviewReport {
                    scope,
                    fingerprint: 0,
                    status: quack_protocol::ReviewStatus::Error {
                        message: "No model is configured yet · run /setup or /models first.".into(),
                    },
                    verdict: quack_protocol::ReviewVerdict::Pass,
                    summary: String::new(),
                    findings: Vec::new(),
                    repair_started: false,
                }),
            });
            return;
        };

        let diff = self.read_net_diff(scope).await;
        let (diff_text, fingerprint) = if !diff.files.is_empty() {
            (crate::review::render_net_diff(&diff), diff.fingerprint)
        } else {
            let root = self.config.dirs.workspace_root.clone();
            match tokio::task::spawn_blocking(move || crate::review::git_diff_fallback(&root))
                .await
                .ok()
                .flatten()
            {
                Some(fallback) => fallback,
                None => {
                    self.emit(Event::ReviewUpdated {
                        report: Box::new(quack_protocol::ReviewReport {
                            scope,
                            fingerprint: 0,
                            status: quack_protocol::ReviewStatus::Error {
                                message: format!(
                                    "No active file changes in {} (or git working tree) to review.",
                                    scope.label()
                                ),
                            },
                            verdict: quack_protocol::ReviewVerdict::Pass,
                            summary: String::new(),
                            findings: Vec::new(),
                            repair_started: false,
                        }),
                    });
                    return;
                }
            }
        };

        self.cancel_review();
        let cancel = CancellationToken::new();
        self.active_review = Some(cancel.clone());
        let id = format!(
            "review-{}",
            self.agent_runs
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                + 1
        );
        self.emit(Event::ReviewUpdated {
            report: Box::new(quack_protocol::ReviewReport {
                scope,
                fingerprint,
                status: quack_protocol::ReviewStatus::Running,
                verdict: quack_protocol::ReviewVerdict::Pass,
                summary: String::new(),
                findings: Vec::new(),
                repair_started: false,
            }),
        });

        let session_id = self.session.id.clone();
        let job = crate::review::ReviewJob {
            id,
            turn: TurnId(self.next_turn),
            scope,
            fingerprint,
            diff_text,
            user_context,
            setup,
            config: self.config.clone(),
            perms,
            approvals: self.approvals.clone(),
            questions: self.questions.clone(),
            continues: self.continues.clone(),
            tx: self.tx.clone(),
            cancel,
            main_log: self.log.clone(),
            stats: self.stats.clone(),
            hooks: self.hooks.clone(),
            session: self.session.id.0.clone(),
            pool: self.pool(),
            prompt_lock: self.prompt_lock.clone(),
            network: self.config.settings.network.clone(),
            ledger: self.ledger.clone(),
            secret_allowlist: self.secret_allowlist.clone(),
            audit: self.audit.clone(),
            client_bridge: self.effective_client_bridge(),
        };
        self.review_tasks
            .spawn(async move { (session_id, repair, crate::review::run(job).await) });
    }

    /// The user messages still in the history, most recent first, with the tool calls
    /// made after each.
    pub(super) fn rewind_points(&self) -> Vec<Point> {
        let Some(history) = self.convo.as_ref().and_then(|c| c.history.as_deref()) else {
            return Vec::new();
        };
        let changes = self
            .checkpoints()
            .map_or(Ok(Vec::new()), |cp| cp.changes())
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "could not read checkpoints for rewind points");
                Vec::new()
            });
        let root = &self.config.dirs.workspace_root;
        let mut points = Vec::new();
        let mut calls: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (index, m) in history.iter().enumerate().rev() {
            match m {
                Message::Assistant { tool_calls, .. } => {
                    calls.extend(tool_calls.iter().map(|c| c.id.clone()));
                }
                Message::User { content, .. }
                    if !content.starts_with(quack_context::compact::SUMMARY_MARKER) =>
                {
                    let mut files: Vec<String> = Vec::new();
                    for c in changes
                        .iter()
                        .filter(|c| calls.contains(c.call_id.as_str()))
                    {
                        let shown = c
                            .path
                            .strip_prefix(root)
                            .unwrap_or(&c.path)
                            .display()
                            .to_string()
                            .replace('\\', "/");
                        if !files.contains(&shown) {
                            files.push(shown);
                        }
                    }
                    points.push(Point {
                        point: quack_protocol::RewindPoint {
                            back: u32::try_from(points.len() + 1).unwrap_or(u32::MAX),
                            text: content.clone(),
                            files,
                        },
                        index,
                        calls: calls.clone(),
                    });
                }
                _ => {}
            }
        }
        points
    }

    /// `/rewind`: put files back and/or cut the conversation back to before a user message.
    /// When files changed again since, nothing happens without `force`.
    pub(super) fn rewind(&mut self, back: u32, opts: RewindOpts) {
        let RewindOpts {
            conversation,
            files,
            force,
        } = opts;
        if self.running.is_some() {
            return self.warn("wait for the current turn to finish before /rewind".into());
        }
        let Some(point) = self
            .rewind_points()
            .into_iter()
            .find(|p| p.point.back == back)
        else {
            return self.warn(format!("no user message {back} back to rewind to"));
        };
        let root = self.config.dirs.workspace_root.clone();
        let show = |p: &PathBuf| {
            p.strip_prefix(&root)
                .unwrap_or(p)
                .display()
                .to_string()
                .replace('\\', "/")
        };
        let mut restored = Vec::new();
        if files && let Some(cp) = self.checkpoints() {
            let changes = match cp.changes() {
                Ok(changes) => changes,
                Err(e) => {
                    return self.warn(format!("could not read saved file changes for rewind: {e}"));
                }
            };
            let changes: Vec<_> = changes
                .into_iter()
                .filter(|c| point.calls.contains(c.call_id.as_str()))
                .collect();
            if !force {
                let conflicts = match cp.conflicts(&changes) {
                    Ok(conflicts) => conflicts,
                    Err(e) => return self.warn(format!("could not check rewind files: {e}")),
                };
                if !conflicts.is_empty() {
                    self.emit(Event::FilesRestored {
                        restored: Vec::new(),
                        conflicts: conflicts.iter().map(show).collect(),
                    });
                    return self.warn(format!(
                        "nothing rewound: files changed since; /rewind {back} --force overwrites them"
                    ));
                }
            }
            match cp.restore(&changes, force) {
                Ok(r) => {
                    restored = r.restored.iter().map(show).collect();
                    self.emit(Event::FilesRestored {
                        restored: restored.clone(),
                        conflicts: r.conflicts.iter().map(show).collect(),
                    });
                    if !r.conflicts.is_empty() {
                        return self.warn("rewind stopped: files changed during restore; the conversation was kept".into());
                    }
                }
                Err(e) => return self.warn(format!("rewind failed: {e}")),
            }
        }
        if !conversation {
            if !restored.is_empty() {
                self.notes.push(format!(
                    "[The user put {} back to how they were before their message “{}”.]",
                    restored.join(", "),
                    point.point.text.lines().next().unwrap_or_default()
                ));
            }
            return;
        }
        let Some(c) = &mut self.convo else { return };
        c.reset_transient();
        let Some(history) = &mut c.history else {
            return;
        };
        let dropped = history[point.index..]
            .iter()
            .filter(|m| matches!(m, Message::User { .. }))
            .count();
        history.truncate(point.index);
        c.nested = nested(&self.config, &c.setup, history);
        let skills_changed = c
            .loaded_skills
            .lock()
            .ok()
            .and_then(|mut s| s.truncate(point.index).then(|| s.names()));
        self.turns = self
            .turns
            .saturating_sub(u32::try_from(dropped).unwrap_or(u32::MAX));
        session::record(
            self.log.as_ref(),
            "rewind",
            serde_json::json!({ "to": point.index }),
        );
        self.sync_log();
        if let Some(skills) = skills_changed {
            self.emit(Event::LoadedSkills { skills });
        }
        self.truncate_mcp_usage(point.index);
        self.emit(Event::Rewound {
            back,
            text: point.point.text,
        });
    }

    pub(super) fn truncate_mcp_usage(&self, to: usize) {
        if let Ok(mut usage) = self.mcp_usage.lock()
            && usage.truncate(to)
        {
            self.emit(Event::McpUsage {
                servers: usage.servers(),
            });
        }
    }

    pub(super) fn emit_mcp_usage(&self) {
        if let Ok(usage) = self.mcp_usage.lock() {
            self.emit(Event::McpUsage {
                servers: usage.servers(),
            });
        }
    }

    /// Create the session log on the first turn.
    pub(super) async fn ensure_log(&mut self) {
        if self.log.is_some() {
            return;
        }
        let ps = session::project_sessions(&self.config);
        let model = self.session.model.clone().unwrap_or_default();
        let id = self.session.id.0.clone();
        let task_model = model.clone();
        let created = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&ps.dir).and_then(|()| ps.create(&id, &task_model))
        })
        .await
        .unwrap_or_else(|e| {
            tracing::error!("the session log creation task failed: {e}");
            Err(std::io::Error::other(
                "the session log creation task failed",
            ))
        });
        match created {
            Ok(log) => {
                let log = Arc::new(Mutex::new(log));
                session::record(
                    Some(&log),
                    "session_start",
                    serde_json::json!({
                        "version": env!("CARGO_PKG_VERSION"),
                        "os": std::env::consts::OS,
                        "cwd": self.session.cwd,
                        "model": model,
                        "profile": self.session.profile,
                        "reasoning_effort": self.session.reasoning_effort,
                    }),
                );
                self.log = Some(log);
                if let Some(ctx) = self.opening_context().await {
                    session::record(
                        self.log.as_ref(),
                        "session_context",
                        serde_json::json!({ "text": ctx }),
                    );
                    self.saved_session_context = Some(ctx.clone());
                    if let Some(c) = &self.convo {
                        c.setup.set_session_context(Some(ctx));
                    }
                }
                self.sync_ledger_log();
                let (pre_entries, _) = self.ledger.snapshot();
                for entry in &pre_entries {
                    session::record(self.log.as_ref(), "egress", serde_json::json!(entry));
                }
                self.emit_mode();
                for (model, effort) in &self.reasoning_efforts {
                    session::record(
                        self.log.as_ref(),
                        "reasoning_effort",
                        serde_json::json!({ "model": model, "effort": effort }),
                    );
                }
            }
            Err(e) => self.warn(format!(
                "cannot save this session ({e}); continuing without a log"
            )),
        }
    }

    // Discover references only when pinning the first request, not at startup,
    // on profile changes or when replaying an existing session.
    async fn opening_context(&self) -> Option<String> {
        let setup = &self.convo.as_ref()?.setup;
        let mut ctx = setup.effective_session_context();
        if ctx.is_empty() {
            return None;
        }
        if self.config.project == quack_config::ProjectStatus::Trusted
            && self.saved_session_context.is_none()
        {
            let root = self.config.dirs.workspace_root.clone();
            let permissions = setup.permissions.clone();
            let index = tokio::task::spawn_blocking(move || {
                quack_instructions::architecture::index(&root, |path| {
                    matches!(
                        permissions.check(&quack_tools::Subject::Read(path.to_owned())),
                        quack_tools::Decision::Allow
                    )
                })
            })
            .await
            .unwrap_or_default();
            if !index.is_empty() {
                let at = ctx.strip_suffix("</context>").map_or(ctx.len(), str::len);
                ctx.insert_str(
                    at,
                    &format!("\nArchitecture (reference only, not instructions):\n{index}"),
                );
            }
        }
        Some(ctx)
    }

    pub(super) fn sync_log(&mut self) {
        if let Some(log) = &self.log
            && let Ok(mut l) = log.lock()
            && let Err(e) = l.sync(self.title.as_deref(), self.turns)
        {
            tracing::warn!(error = %e, "could not sync session log");
        }
    }

    pub(super) fn set_session_title(&mut self, title: String) {
        self.title_tasks = JoinSet::new();
        self.pending_title = None;
        self.save_title(title.trim().to_owned());
    }

    pub(super) fn save_title(&mut self, title: String) {
        session::record(
            self.log.as_ref(),
            "title",
            serde_json::json!({ "title": title }),
        );
        self.set_title(Some(title));
        self.sync_log();
    }

    pub(super) fn title_targets_local(&self, current: &Setup) -> bool {
        let Some((provider, _)) = self.config.settings.model.small.trim().split_once('/') else {
            return false;
        };
        if current.provider.id == provider {
            return quack_config::is_loopback(current.provider.base_url());
        }
        quack_config::load_providers(&self.config)
            .into_iter()
            .find(|item| item.id == provider)
            .and_then(|item| match item.state {
                quack_config::ItemState::Loaded(file) => {
                    Some(quack_config::is_loopback(&file.base_url))
                }
                _ => None,
            })
            .unwrap_or(false)
    }

    pub(super) fn generate_title(&mut self, current: &Arc<Setup>, prompt: &str) {
        let Some((provider, model)) = self.config.settings.model.small.trim().split_once('/')
        else {
            return;
        };
        let job = title::Job {
            config: self.config.clone(),
            mcp: self.mcp.clone(),
            lsp: self.lsp.clone(),
            ledger: self.ledger.clone(),
            current: current.clone(),
            provider: provider.to_owned(),
            model: model.to_owned(),
            prompt: prompt
                .trim()
                .chars()
                .take(title::MAX_PROMPT_CHARS)
                .collect(),
        };
        let session = self.session.id.clone();
        self.title_tasks
            .spawn(async move { (session, title::generate(job).await) });
    }

    pub(super) fn sync_ledger_log(&self) {
        if let Ok(mut guard) = self.ledger_log.lock() {
            *guard = self.log.clone();
        }
    }
}

/// A rewind point and where it is in the history.
#[derive(Debug)]
pub(super) struct Point {
    pub(super) point: quack_protocol::RewindPoint,
    /// Index of the user message in the history.
    index: usize,
    /// Tool calls made after it.
    calls: std::collections::HashSet<String>,
}

/// Copy a folder's files, recursively; a missing folder copies nothing.
pub(super) fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(from) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    std::fs::create_dir_all(to)?;
    for e in entries {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

pub(super) fn new_session_id() -> SessionId {
    SessionId(quack_store::session::new_session_id())
}
