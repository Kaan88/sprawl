//! Clean-up inside the Advisor: tick findings, review them, and Sprawl removes them itself,
//! showing each item's progress. The tree, the map and the findings update in place afterwards.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::Instant;

use sprawl_advisor::clean::{self, Action, Outcome};
use sprawl_advisor::cleaners::Closed;
use sprawl_advisor::{Finding, Remedy, Risk, Source};

use crate::state::State;
use crate::ui;

/// The state, the rules and the words live in the shared library; this file draws them and
/// ties them to the window.
pub(crate) use crate::cleanup_logic::*;

/// A finished compress's row: what it saved, and what it left.
fn compress_label(o: &Outcome) -> (&'static str, String, String) {
    let saved = crate::format::size(o.freed);
    let Some(c) = &o.compress else {
        return ("&#xE7BA;", crate::tokens::refer("warn"), "Not compressed; nothing changed".to_string());
    };
    let busy = if c.in_use > 0 { format!("; {} file(s) in use left as they were", c.in_use) } else { String::new() };
    match (succeeded(o), c.compressed) {
        (true, 0) if c.already > 0 => ("&#xE73E;", crate::tokens::refer("good"), "Already compressed".to_string()),
        (true, 0) => ("&#xE73E;", crate::tokens::refer("good"), format!("Nothing to compress{busy}")),
        (true, n) => ("&#xE73E;", crate::tokens::refer("good"), format!("Compressed {n} files, saved {saved}{busy}")),
        (false, _) if o.stopped => ("&#xE7BA;", crate::tokens::refer("warn"), format!("Stopped part way: saved {saved}")),
        (false, _) => ("&#xE7BA;", crate::tokens::refer("warn"), format!("Saved {saved}; some files couldn't be compressed")),
    }
}

/// Whether "Tick enough for N GB" may pick `f`: not what can't be undone, nor git's removals.
pub(crate) fn goal_may_pick(f: &Finding) -> bool {
    !crate::advisor::gone_for_good(f) && !matches!(&f.source, Source::Rule(id) if id == sprawl_advisor::devgit::WORKTREE || id == sprawl_advisor::devgit::CLONE)
}

impl State {
    /// Why the run would leave `f` as it is: [`held_in_app`], or a Recycle Bin it should go to
    /// that its drive doesn't have (a network drive). Sprawl never deletes for good instead.
    pub(crate) fn held_here(&self, f: &Finding) -> Option<String> {
        held_in_app(f).or_else(|| {
            let why = goes_to_bin(f, self.recycle_on()).then(|| sprawl_advisor::recycle::no_bin(&f.path)).flatten()?;
            Some(format!("{why}, so it would stay: Sprawl doesn't delete for good what is meant for the bin. Turn \"Send my own files to the Recycle Bin\" off in Settings to delete such files for good"))
        })
    }

    fn selection_context(&self) -> Option<SelectionContext> {
        let (tree, r) = (self.active_tree()?, self.advice()?);
        Some(SelectionContext { tree: Arc::downgrade(&tree), findings: r.findings.clone(), privacy: r.privacy.clone(), definitions: r.catalogue.clone() })
    }

    pub(crate) fn cleanup_context_sync(&mut self) -> bool {
        let unchanged = self.advisor.cleanup.context.as_ref().zip(self.active_tree()).zip(self.advice()).is_some_and(|((old, tree), report)|
            old.tree.upgrade().is_some_and(|previous| Arc::ptr_eq(&previous, &tree))
                && old.findings == report.findings && old.privacy == report.privacy && old.definitions == report.catalogue);
        if unchanged { return self.advisor.cleanup.sync_confirmation_selection(); }
        let next = self.selection_context();
        let changed = self.advisor.cleanup.bind(next);
        let selection_changed = self.advisor.cleanup.sync_confirmation_selection();
        if changed { self.advisor.cl.preview = None; }
        changed || selection_changed
    }

    /// An explicit user change to a finding keeps their ticks, but requires fresh consent.
    pub(crate) fn cleanup_accept_context(&mut self) {
        self.advisor.cleanup.context = self.selection_context();
        self.advisor.cleanup.own_ok = false;
        self.advisor.cleanup.privacy_ok = false;
        self.advisor.cleanup.measured.clear();
        self.advisor.cleanup.measuring = None;
        self.advisor.cl.preview = None;
    }

    /// Ticks for a new report: the user's own ticks that still apply, else none. Sprawl never
    /// ticks a delete by itself; "Tick the safe ones" does it on request.
    pub(crate) fn cleanup_defaults(&mut self) {
        self.cleanup_context_sync();
        let Some(r) = self.advice() else { return };
        if self.advisor.cleanup.ticked_for == Some(r.tree) {
            return;
        }
        let gen = r.tree;
        if let Some(p) = self.advisor.cleanup.pending.as_ref() {
            let ticked: HashSet<String> = r.findings.iter().zip(&r.counted).filter(|(f, c)| untickable(f, **c).is_none()).map(|(f, _)| key(&f.path)).filter(|k| p.contains(k)).collect();
            let c = &mut self.advisor.cleanup;
            c.ticked = ticked;
            c.ticked_for = Some(gen);
            c.auto = false;
            c.pending = None;
            let left = std::mem::take(&mut c.pending_left);
            if left > 0 {
                self.adv_say(&format!("{left} of the ticks couldn't be carried over the restart: tick those again."));
            }
            return;
        }
        // ticks the user chose stay, for findings that are still there and can be ticked
        if !self.advisor.cleanup.auto && self.advisor.cleanup.ticked_for.is_some() {
            let old = &self.advisor.cleanup.ticked;
            let kept: HashSet<String> = r.findings.iter().zip(&r.counted).filter(|(f, c)| untickable(f, **c).is_none()).map(|(f, _)| key(&f.path)).filter(|k| old.contains(k)).collect();
            let c = &mut self.advisor.cleanup;
            c.ticked = kept;
            c.ticked_for = Some(gen);
            c.review = false;
            c.single = None;
            return;
        }
        let c = &mut self.advisor.cleanup;
        c.ticked.clear();
        c.ticked_for = Some(gen);
        c.review = false;
        c.own_ok = false;
        c.single = None;
        c.auto = false;
    }

    /// What "Tick the safe ones" ticks: what comes back by itself, from Sprawl's own rules (not a
    /// guess by shape), inside the user's own profile, 1 MB or more.
    fn safe_ticks(&self) -> HashSet<String> {
        let Some(r) = self.advice() else { return HashSet::new() };
        r.findings.iter().zip(&r.counted).filter(|(f, c)| safe_tick(f, **c) && !r.quiet.contains(&key(&f.path))).map(|(f, _)| key(&f.path)).collect()
    }

    /// The ticked findings of the report on screen, in list order (index, finding).
    pub(crate) fn ticked_findings(&self) -> Vec<(usize, Finding)> {
        let Some(r) = self.advice() else { return Vec::new() };
        r.findings
            .iter()
            .enumerate()
            .filter(|(i, f)| {
                let k = key(&f.path);
                let chosen = match &self.advisor.cleanup.single {
                    Some(one) => *one == k,
                    None => self.advisor.cleanup.ticked.contains(&k),
                };
                chosen && untickable(f, r.counted[*i]).is_none()
            })
            .map(|(i, f)| (i, self.with_choices(f)))
            .collect()
    }

    /// `f` as the user set it up: a compress with the algorithm they picked. The clean-up's
    /// checks then run on that command.
    pub(crate) fn with_choices(&self, f: &Finding) -> Finding {
        self.advisor.cleanup.algs.get(&key(&f.path))
            .and_then(|alg| sprawl_advisor::remedies::with_compress_alg(f, alg))
            .unwrap_or_else(|| f.clone())
    }

    /// The algorithm a compress item will use: the user's pick, or the one Sprawl chose.
    pub(crate) fn compress_alg_of(&self, f: &Finding) -> Option<String> {
        let f = self.with_choices(f);
        match sprawl_advisor::clean::action(&f) {
            Some((sprawl_advisor::clean::Action::Tool { command }, _)) => sprawl_advisor::remedies::compress_alg(&command).map(str::to_string),
            _ => None,
        }
    }

    /// The ticked privacy parts of the report on screen. Never for a one-row review.
    pub(crate) fn ticked_privacy(&self) -> Vec<Finding> {
        if !self.privacy_on() { return Vec::new(); }
        let Some(r) = self.advice() else { return Vec::new() };
        if self.advisor.cleanup.single.is_some() {
            return Vec::new();
        }
        r.privacy.iter().filter(|f| self.advisor.cleanup.privacy_ticked.contains(&key(&f.path))).cloned().collect()
    }

    /// Tick or untick privacy part `i` (the user's own tick: the only way one is ticked).
    pub(crate) fn privacy_toggle(&mut self, i: usize) {
        if !self.privacy_on() { return; }
        let Some(k) = self.advice().and_then(|r| r.privacy.get(i)).map(|f| key(&f.path)) else { return };
        let c = &mut self.advisor.cleanup;
        if !c.privacy_ticked.remove(&k) {
            c.privacy_ticked.insert(k);
        }
        c.privacy_ok = false;
        c.single = None;
    }

    pub(crate) fn cleanup_toggle(&mut self, i: usize) {
        let Some(f) = self.advice().and_then(|r| r.findings.get(i)).map(|f| key(&f.path)) else { return };
        let c = &mut self.advisor.cleanup;
        // the user's own now
        c.ai_ticked.remove(&f);
        if !c.ticked.remove(&f) {
            c.ticked.insert(f);
        }
        // the ticks are what counts now, and a changed set is confirmed again
        c.single = None;
        c.own_ok = false;
        c.auto = false;
    }

    /// R7c: a row Sprawl doesn't tick, clicked. The first click says why it isn't ticked; the
    /// second makes it a delete of the whole path to the Recycle Bin and ticks it, once the
    /// deletion checks pass for it as such (the never-list, links, the scan's root). It is
    /// checked again at Clean up like every other, and the review asks for the "my own files"
    /// box. A new report (Check again, a filter) has it as it was.
    pub(crate) fn second_try_click(&mut self, i: usize) {
        if self.own_active() || self.advisor.cleanup.running.is_some() {
            return;
        }
        let Some(r) = self.advisor.report.as_ref().filter(|r| r.tree == self.tree_gen) else { return };
        let Some(f) = r.findings.get(i) else { return };
        if !second_try(f, r.counted[i]) {
            return;
        }
        let k = key(&f.path);
        if self.advisor.cleanup.armed.as_deref() != Some(k.as_str()) {
            self.advisor.cleanup.armed = Some(k);
            return;
        }
        self.advisor.cleanup.armed = None;
        let mut g = f.clone();
        g.forced_from = Some(g.remedy);
        g.remedy = Remedy::Delete;
        g.risk = g.risk.max(Risk::Orange);
        g.on_path = true;
        // Sprawl writes this command itself (the same Remove a left-behind folder gets)
        g.trusted = true;
        g.set_action(Action::Remove, false);
        g.evidence.push("You ticked this yourself: all of it goes to the Recycle Bin".into());
        let Some(t) = self.active_tree() else { return };
        let never = sprawl_advisor::safety::Never::default_list();
        match sprawl_advisor::safety::check(&g, &t, &never) {
            Ok(g) => {
                if let Some(r) = self.advisor.report.as_mut() {
                    r.findings[i] = g;
                }
                let c = &mut self.advisor.cleanup;
                c.ticked.insert(k);
                c.single = None;
                c.own_ok = false;
                c.auto = false;
                self.cleanup_accept_context();
            }
            Err(why) => {
                let title = f.title.clone();
                self.adv_say(&format!("{title} can't be ticked: {why}"));
            }
        }
    }

    /// Tick all of `keys` (a cleaner's part), or untick them when they are all ticked already.
    pub(crate) fn cleanup_tick_many(&mut self, keys: Vec<String>) {
        if keys.is_empty() {
            return;
        }
        let c = &mut self.advisor.cleanup;
        if keys.iter().all(|k| c.ticked.contains(k)) {
            for k in &keys {
                c.ticked.remove(k);
            }
        } else {
            c.ticked.extend(keys);
        }
        c.single = None;
        c.own_ok = false;
        c.auto = false;
    }

    /// Tick what comes back by itself (on the user's request).
    pub(crate) fn cleanup_select_safe(&mut self) {
        self.cleanup_defaults();
        let safe = self.safe_ticks();
        let c = &mut self.advisor.cleanup;
        c.ticked = safe;
        c.single = None;
        c.own_ok = false;
        c.auto = true;
    }

    /// Tick enough for `need` bytes: the plan's choice (green first, then amber).
    pub(crate) fn cleanup_select_enough(&mut self, need: u64) -> Option<u64> {
        let r = self.advice()?;
        // never what can't be undone (emptying the bin, Windows.old) or git's removals: the user
        // ticks those by hand (Fable 1.0.4-1.0.5 P2-5)
        let allowed: Vec<bool> = r.findings.iter().zip(&r.counted).map(|(f, &c)| c && !r.quiet.contains(&key(&f.path)) && goal_may_pick(f)).collect();
        let plan = sprawl_advisor::plan::plan(&r.findings, &allowed, need);
        let ticked: HashSet<String> = plan.picked.iter().filter(|&&i| !sprawl_advisor::remedies::compresses(&r.findings[i]) && !sprawl_advisor::remedies::shrinks(&r.findings[i]) && counts_as_space(&r.findings[i]) && untickable(&r.findings[i], r.counted[i]).is_none() && held_in_app(&r.findings[i]).is_none()).map(|&i| key(&r.findings[i].path)).collect();
        let bytes = r.findings.iter().filter(|f| ticked.contains(&key(&f.path))).map(|f| f.bytes).sum();
        self.advisor.cleanup.ticked = ticked;
        self.advisor.cleanup.auto = false;
        Some(bytes)
    }

    /// Start cleaning what is ticked: each item is checked again first.
    pub(crate) fn cleanup_start(&mut self) {
        if crate::settings::read_only() || self.advisor.cleanup.running.is_some() || self.advisor.file_op() || self.job.is_some() || self.update.applying {
            return;
        }
        if self.cleanup_context_sync() {
            self.adv_say("The scan or cleanup actions changed. Review the current items and confirm again.");
            self.render_advisor();
            return;
        }
        // approved rules since the review: the findings may be classed differently now
        if self.owed_before_cleaning() {
            self.advisor.cleanup.review = false;
            return;
        }
        // checked against the whole scan, not a filtered view of it
        let Some(t) = self.active_tree() else { return };
        let picked = self.ticked_findings();
        let privacy = self.ticked_privacy();
        if !privacy.is_empty() && !crate::settings::Settings::disk_enabled(sprawl_advisor::privacy::SETTING) {
            self.advisor.cleanup.clear_privacy_selection();
            self.adv_say("Privacy cleaners are off or their setting couldn't be read. Review the remaining items again.");
            self.render_advisor();
            return;
        }
        if picked.is_empty() && privacy.is_empty() {
            return;
        }
        if !privacy.is_empty() && !self.advisor.cleanup.privacy_ok {
            self.adv_say("Tick \"I understand what each of these removes\" first, or untick the privacy items.");
            return;
        }
        // the Keep list must be known: not read, nothing is cleaned; and what is on disk now
        // counts too (another Sprawl window may have kept something since)
        if let Some(e) = self.advisor.memory_error.clone() {
            self.adv_say(&format!("Nothing was cleaned. {}", crate::advisor::memory_unreadable(&e)));
            return;
        }
        // A command held back on screen cannot become runnable behind that review, even if
        // another instance removed a protection. The executor also checks current protections.
        let (picked, mut held) = {
            let reviewed = self.advisor.cleanup.reviewed_tools.borrow();
            let mut held = Vec::new();
            let picked: Vec<_> = picked.into_iter().filter(|(_, f)| {
                let Some(command) = external_command(f) else { return true; };
                if self.advisor.cleanup.review && reviewed.get(&(f.path.clone(), command)).is_some_and(|r| r.as_ref().is_ok_and(|r| r.matches_finding(f))) { return true; }
                held.push(format!("{}: not cleaned, the external command wasn't shown as runnable in this review", f.title));
                false
            }).collect();
            (picked, held)
        };
        let needs_ok = picked.iter().any(|(_, f)| f.risk >= Risk::Orange);
        if needs_ok && !self.advisor.cleanup.own_ok {
            self.adv_say("Tick \"These are my own files and I want them gone\" first, or untick your own files.");
            return;
        }
        // a tool command from the user's own folders, as administrator: allowed in Settings, asked
        // once; refused, the executor holds it back with the reason
        let risky = picked.iter().any(|(_, f)| matches!(clean::action(f), Some((Action::Tool { command }, _)) if clean::elevated_risk(&command).is_some()));
        if risky {
            if let Err(why) = self.admin_allows(&crate::admin::USER_TOOLS) {
                self.adv_say(&why);
            }
        }
        let never = sprawl_advisor::safety::Never::default_list();
        // what the run leaves: anything new since the scan began, and what the user keeps
        let mut spare = self.spare();
        if let Err(e) = sprawl_advisor::memory::refresh_keeps(&mut spare.keep) {
            self.adv_say(&format!("Nothing was cleaned: {e}. Try again."));
            return;
        }
        self.cleaner_procs(true);
        self.remember_usual(&picked.iter().map(|(_, f)| f.clone()).collect::<Vec<_>>());
        let bin_on = self.recycle_on();
        let mut work = Vec::new();
        let mut items = Vec::new();
        // the privacy sets after the rest, checked the same way (their own set checks inside)
        for f in picked.into_iter().map(|(_, f)| f).chain(privacy) {
            if let Some(why) = self.held_here(&f) {
                held.push(format!("{}: not cleaned, {why}", f.title));
                continue;
            }
            if let Some(keep) = spare.kept_path(&f.path) {
                held.push(format!("{}: not cleaned. {}", f.title, sprawl_advisor::memory::keep_reason(keep)));
                continue;
            }
            // the same checks as when it was found, against this scan; a registry part has no
            // path in the tree: its own module reads the fixed keys again and backs them up. A
            // finding merely *named* registry.* without an executable action never skips this.
            let registry_action = matches!(f.action, Some(Action::Reg { .. })) && clean::action(&f).is_some();
            let f = if registry_action {
                f
            } else {
                match sprawl_advisor::safety::check(&f, &t, &never) {
                    Ok(current) if review_changed(&f, &current) => {
                        held.push(format!("{}: its risk or cleanup scope changed. Check again and review the updated item before cleaning it.", f.title));
                        continue;
                    }
                    Ok(f) => f,
                    Err(why) => {
                        held.push(format!("{}: not cleaned, {why}", f.title));
                        continue;
                    }
                }
            };
            let Some((action, _)) = clean::action(&f) else {
                held.push(format!("{}: not cleaned, its command is not one Sprawl can run", f.title));
                continue;
            };
            let reviewed = if let Some(command) = external_command(&f) {
                let tools = self.advisor.cleanup.reviewed_tools.borrow();
                let Some(Ok(receipt)) = tools.get(&(f.path.clone(), command)).filter(|r| r.as_ref().is_ok_and(|r| r.matches_finding(&f))) else {
                    held.push(format!("{}: not cleaned, review the external command again", f.title));
                    continue;
                };
                Some(receipt.clone())
            } else { None };
            let compression = if let Some(command) = compression_command(&f) {
                let reviewed = self.advisor.cleanup.reviewed_compressions.borrow();
                let Some(Ok(receipt)) = reviewed.get(&(f.path.clone(), command.clone())).filter(|receipt|
                    self.advisor.cleanup.review && receipt.as_ref().is_ok_and(|r| r.matches(&f.path, &command))) else {
                    held.push(format!("{}: not compressed, review the directory again", f.title));
                    continue;
                };
                Some(receipt.clone())
            } else { None };
            // its application must be closed: checked now, and again just before it runs
            let gate = self.part_gate(&f);
            if let Some((app, Closed::Must)) = self.app_open(&f) {
                held.push(format!("{}: not cleaned, {app} is open. Close it, then clean up again.", f.title));
                continue;
            }
            let recycle = goes_to_bin(&f, bin_on);
            work.push((f.path.clone(), action, gate, recycle, f.privacy(), reviewed, compression));
            items.push(Item {
                path: f.path.clone(),
                title: f.title.clone(),
                bytes: f.bytes,
                state: ItemState::Waiting,
                measuring: false,
                rule: match &f.source {
                    sprawl_advisor::Source::Rule(r) => Some(r.clone()),
                    sprawl_advisor::Source::Model(_) => None,
                },
                recycle,
                privacy: f.privacy(),
                prevention: sprawl_advisor::prevention::for_finding(&f),
                learn: !f.privacy() && !f.heuristic()
                    && matches!(f.source, Source::Rule(_)) && !f.links()
                    && !sprawl_advisor::remedies::compresses(&f) && !sprawl_advisor::remedies::shrinks(&f),
                command: match clean::action(&f) {
                    Some((Action::Tool { command }, _)) => Some(command),
                    _ => None,
                },
                fate: outcome(&f, bin_on),
            });
        }
        if items.is_empty() {
            if held.is_empty() {
                self.adv_say("Nothing was cleaned: the items no longer pass the safety checks. Scan again.");
            } else {
                self.adv_say(&format!("Nothing was cleaned. {}", held.join(". ")));
            }
            return;
        }
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        std::thread::spawn(move || {
            // each volume's Recycle Bin, found once; what this run sends counts against its room
            let mut bins: std::collections::HashMap<String, Result<sprawl_advisor::recycle::Bin, String>> = Default::default();
            let mut compression_batch = sprawl_advisor::remedies::CompressionBatch::default();
            for (i, (path, action, gate, recycle, privacy, reviewed, compression)) in work.into_iter().enumerate() {
                if stop2.load(Ordering::Relaxed) {
                    break;
                }
                let _ = tx.send(Msg::Start(i));
                if privacy && !crate::settings::Settings::disk_enabled(sprawl_advisor::privacy::SETTING) {
                    let mut out = Outcome::default();
                    out.problems.push("Privacy cleaners are off or their setting couldn't be read.".into());
                    let _ = tx.send(Msg::Finished(i, out, None));
                    continue;
                }
                // an application that must be closed: the process list and the files' users,
                // just before; an answer Windows can't give counts as open
                if let Some((app, exes)) = &gate {
                    if let Some(why) = still_open(&path, app, exes) {
                        let mut out = Outcome::default();
                        out.problems.push(why);
                        let _ = tx.send(Msg::Finished(i, out, None));
                        continue;
                    }
                }
                let mut last = Instant::now();
                let bin = recycle.then(|| {
                    let vol = path.to_string_lossy().chars().take(2).collect::<String>().to_uppercase();
                    bins.entry(vol).or_insert_with(|| sprawl_advisor::recycle::bin_for(&path))
                });
                let tool = matches!(action, Action::Tool { .. });
                // a compress measures what it saved on each file it compresses: the folder isn't
                // read twice more for it
                let compress = sprawl_advisor::remedies::is_compress(&action);
                let in_place = sprawl_advisor::remedies::in_place(&action);
                let before = if compress { None }
                    else if in_place { sprawl_advisor::remedies::on_disk(&path) }
                    else if tool { complete_size(rescan_after(&path, false, None).as_ref()) } else { None };
                if let Err(why) = sprawl_advisor::memory::refresh_keeps(&mut spare.keep) {
                    let mut out = Outcome::default();
                    out.problems.push(why);
                    let _ = tx.send(Msg::Finished(i, out, None));
                    continue;
                }
                if let Some(keep) = spare.kept_path(&path) {
                    let mut out = Outcome::default();
                    out.problems.push(format!("Not cleaned after review. {}.", sprawl_advisor::memory::keep_reason(keep)));
                    let _ = tx.send(Msg::Finished(i, out, None));
                    continue;
                }
                let mut progress = |freed| {
                    if last.elapsed().as_millis() >= 200 {
                        last = Instant::now();
                        let _ = tx.send(Msg::Progress(i, freed));
                    }
                };
                let mut out = if let Some(reviewed) = &reviewed {
                    clean::run_reviewed_external(reviewed, &spare, &stop2)
                } else if let Some(receipt) = &compression {
                    clean::run_reviewed_compression(&path, receipt, &spare, &stop2, &mut progress, &mut compression_batch)
                } else {
                    clean::run_with(&path, &action, &spare, bin, &stop2, &mut progress)
                };
                if out.tool_unconfirmed {
                    // Do not measure a still-running command as finished or continue the batch.
                    let _ = tx.send(Msg::Finished(i, out, None));
                    break;
                }
                // what is there now, for the tree
                let _ = tx.send(Msg::Measuring(i));
                let now = rescan_after(&path, compress, Some(&stop2));
                if compress {
                    // what the files compressed now saved, also when it was stopped part way
                    out.freed = out.compress.as_ref().map_or(0, |d| d.before.saturating_sub(d.after));
                } else if tool {
                    let after = if in_place { sprawl_advisor::remedies::on_disk(&path) }
                        else { complete_size(now.as_ref()) };
                    credit_tool(&mut out, before, after);
                }
                let _ = tx.send(Msg::Finished(i, out, now));
            }
            let _ = tx.send(Msg::End);
        });
        let at = std::time::Instant::now();
        self.own_deletes.extend(items.iter().map(|it| (it.path.to_string_lossy().trim_end_matches('\\').to_lowercase(), at)));
        let c = &mut self.advisor.cleanup;
        c.review = false;
        c.single = None;
        c.done = None;
        c.running = Some(Running { items, rx, stop, rescans: Vec::new(), held, stop_at: None, told_wait: false });
        self.advisor_redraw();
    }

    /// The review opened: count what each pattern or keep-days item would free now, by the
    /// clean-up's own tests, off the UI thread.
    pub(crate) fn cleanup_measure(&mut self) {
        // the report's own count is still going, and covers these
        if self.advisor.cleanup.measuring.is_some() {
            return;
        }
        let c = &self.advisor.cleanup;
        let ticked: Vec<Finding> = self.ticked_findings().into_iter().map(|(_, f)| f).filter(|f| !c.measured.contains_key(&key(&f.path))).collect();
        self.measure(ticked);
    }

    /// A new report: what each "up to" finding would free now, so the headline and the bar
    /// count that, not the scan's whole folder.
    pub(crate) fn cleanup_measure_report(&mut self) {
        self.advisor.cleanup.measured.clear();
        let all: Vec<Finding> = self.advice().map(|r| r.findings.iter().zip(&r.counted).filter(|(_, c)| **c).map(|(f, _)| f.clone()).collect()).unwrap_or_default();
        self.measure(all);
    }

    /// Count again, on a thread, what the run would free for each of `findings` that is an
    /// estimate; the answers replace the earlier ones as they come.
    fn measure(&mut self, findings: Vec<Finding>) {
        let spare = self.spare();
        let work: Vec<(PathBuf, Action)> = findings.into_iter().filter(|f| f.estimate()).filter_map(|f| Some((f.path.clone(), clean::action(&f)?.0))).collect();
        let c = &mut self.advisor.cleanup;
        if work.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for (p, a) in work {
                if let Some(b) = clean::would_free(&p, &a, &spare) {
                    if tx.send((key(&p), b)).is_err() {
                        return;
                    }
                }
            }
        });
        c.measuring = Some(rx);
    }

    /// The size the review shows for a ticked finding: counted now, or "up to" the scan's.
    pub(crate) fn review_size(&self, f: &Finding) -> (u64, bool) {
        match self.advisor.cleanup.measured.get(&key(&f.path)) {
            Some(&b) => (b, false),
            None => match f.gain {
                Some(g) => (g, true),
                None => (f.bytes, f.estimate()),
            },
        }
    }

    /// Progress from the clean-up thread; at the end, the tree is updated in place.
    pub(crate) fn cleanup_poll(&mut self) {
        if let Some(rx) = &self.advisor.cleanup.measuring {
            let mut got = Vec::new();
            let done = loop {
                match rx.try_recv() {
                    Ok(m) => got.push(m),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break false,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break true,
                }
            };
            if done {
                self.advisor.cleanup.measuring = None;
            }
            let any = !got.is_empty();
            self.advisor.cleanup.measured.extend(got);
            // the review as answers come; the headline and the bar once all are in
            let review = self.advisor.cleanup.review && self.advisor.cleanup.running.is_none();
            if (review && any) || done {
                self.advisor_redraw();
            }
        }
        let Some(run) = self.advisor.cleanup.running.as_mut() else { return };
        let mut redraw = false;
        let mut ended = false;
        for m in run.rx.try_iter().collect::<Vec<_>>() {
            match m {
                Msg::Start(i) => {
                    if let Some(it) = run.items.get_mut(i) {
                        it.state = ItemState::Running(0);
                    }
                    redraw = true;
                }
                Msg::Progress(i, freed) => {
                    if let Some(it) = run.items.get_mut(i) {
                        it.state = ItemState::Running(freed);
                        self.advisor.slot_foot.text(&format!("AdvCS{i}"), &running_label(it, freed));
                    }
                }
                Msg::Measuring(i) => {
                    if let Some(it) = run.items.get_mut(i) {
                        it.measuring = true;
                        let so_far = match it.state { ItemState::Running(f) => f, _ => 0 };
                        self.advisor.slot_foot.text(&format!("AdvCS{i}"), &running_label(it, so_far));
                    }
                }
                Msg::Finished(i, out, now) => {
                    if let Some(it) = run.items.get_mut(i) {
                        if let Some(now) = now {
                            run.rescans.push((it.path.clone(), now));
                        }
                        it.state = ItemState::Done(out);
                    }
                    redraw = true;
                }
                Msg::End => ended = true,
            }
        }
        // Stop pressed and the item in hand still not back (a big file being compressed, a
        // rescan of a large folder, a slow drive): nothing after it starts, and the run ends
        // when it does
        if !ended && !run.told_wait && run.stop_at.is_some_and(|t| t.elapsed() >= STOP_WAIT) {
            run.told_wait = true;
            for (i, it) in run.items.iter().enumerate() {
                if matches!(it.state, ItemState::Running(_)) {
                    self.advisor.slot_foot.text(&format!("AdvCS{i}"), "Finishing this item: Windows can't stop it part way. Nothing after it starts.");
                }
            }
        }
        if ended {
            self.cleanup_finish();
        } else if redraw {
            self.advisor_redraw();
        }
    }

    fn cleanup_finish(&mut self) {
        if std::mem::take(&mut self.advisor.close_after_cleanup) {
            // "Stop and close": the run is recorded as usual (what was freed, a compress to
            // undo later), memory saved, then Sprawl closes
            self.cleanup_finish();
            self.save_memory();
            if closes_after(self.advisor.cleanup.done.as_ref().and_then(|d| d.log.as_ref())) {
                return self.exit_now();
            }
            crate::state::text(&self.root, "FootLeft", "Sprawl stayed open: this clean-up's record couldn't be saved. Copy summary keeps what was removed.");
            return;
        }
        let Some(run) = self.advisor.cleanup.running.take() else { return };
        let (summary, log) = log_run(&run.items, &run.held, run.stop.load(Ordering::Relaxed));
        let mut done = Done { problems: run.held.clone(), stopped: run.stop.load(Ordering::Relaxed), summary, log: Some(log), ..Done::default() };
        let learned_at = sprawl_advisor::learning::now();
        for it in &run.items {
            if let (true, Some(rule), ItemState::Done(o)) = (it.learn, &it.rule, &it.state) {
                if succeeded(o) && o.freed > 0 {
                    let remaining = run.rescans.iter().find(|(p, _)| p == &it.path).and_then(|(_, t)| match t {
                        None => Some(0), Some(t) if t.errors == 0 => Some(t.nodes[sprawl_core::ROOT].size), _ => None,
                    });
                    if remaining.is_some() { self.advisor.memory.learning.success(&it.path, rule, o.freed, remaining, learned_at); }
                }
            }
        }
        for it in &run.items {
            if let ItemState::Done(o) = &it.state {
                // a privacy set: counted on its own, never in what was freed; one that went is
                // unticked, one held back stays ticked for "Check again"
                if it.privacy {
                    let browser = it.rule.as_deref().and_then(sprawl_advisor::privacy::part).map(|p| p.browser().short);
                    // a registry part went when its values did; it has its backup to put back
                    let reg_went = o.registry.as_ref().is_some_and(|r| r.removed > 0) && o.problems.is_empty();
                    if let Some(reg) = &o.registry {
                        done.registry.push(reg.clone());
                    }
                    // the copy is there whatever else was said about the item
                    done.edit_backups.extend(o.edit_backup.clone());
                    if (o.problems.is_empty() && (o.files > 0 || o.edited.is_some())) || reg_went {
                        if it.rule.as_deref().is_some_and(sprawl_advisor::regclean::is_id) {
                            done.registry_items += 1;
                        } else {
                            done.privacy_items += 1;
                        }
                        self.advisor.cleanup.privacy_ticked.remove(&key(&it.path));
                    } else {
                        for who in o.problems.iter().filter_map(|p| holder(p, browser)) {
                            if !done.privacy_open.contains(&who) {
                                done.privacy_open.push(who);
                            }
                        }
                    }
                    done.problems.extend(o.problems.iter().map(|p| format!("{}: {p}", it.title)));
                    // not a failure, but something the user should see: a copy left behind
                    done.problems.extend(o.notes.iter().map(|n| format!("{}: {n}", it.title)));
                    continue;
                }
                if o.freed > 0 {
                    done.items += 1;
                }
                // what happened to it, for the banner's words: only a delete deletes
                match it.fate {
                    Fate::Compress => {
                        if let Some(c) = &o.compress {
                            done.compressed_files += c.compressed;
                            done.already_compressed += c.already;
                            done.in_use += c.in_use;
                        }
                        if o.freed > 0 { done.compressed_items += 1; }
                    }
                    Fate::Link if o.freed > 0 => done.linked_items += 1,
                    Fate::Shrink if o.freed > 0 => done.shrunk_items += 1,
                    Fate::Gone | Fate::Tool if o.freed > 0 => done.deleted_items += 1,
                    _ => {}
                }
                if o.recycled > 0 {
                    done.recycled_items += 1;
                }
                done.freed += o.freed;
                done.recycled += o.recycled;
                if o.saving_unknown && succeeded(o) { done.unmeasured += 1; }
                done.kept_new += o.kept_new;
                done.kept_chosen += o.kept_chosen;
                done.kept_protected += o.kept_protected;
                if done.first_kept_path.is_none() {
                    done.first_kept_path.clone_from(&o.first_kept_path);
                }
                done.problems.extend(o.problems.iter().take(3).cloned());
                if o.more_problems > 0 || o.problems.len() > 3 {
                    done.problems.push(format!("{}: and {} more", it.title, o.more_problems + o.problems.len().saturating_sub(3) as u64));
                }
                done.output.extend(o.output.iter().cloned());
                if succeeded(o) && (o.freed > 0 || o.recycled > 0) {
                    if let Some(tip) = it.prevention {
                        if !done.prevention.contains(&tip) { done.prevention.push(tip); }
                    }
                }
                // remembered as done when most of it went, never over the user's own Keep
                let kept = self.advisor.memory.hides(&it.path).is_some_and(|d| d.verdict == sprawl_advisor::memory::Verdict::Keep);
                // (a compress is remembered under Compressed instead, complete or not)
                if it.fate != Fate::Compress && succeeded(o) && o.freed.saturating_add(o.recycled) > 0 && o.freed.saturating_add(o.recycled) >= it.bytes / 2 && !kept {
                    self.advisor.memory.decide(&it.path, &it.title, sprawl_advisor::memory::Verdict::Done);
                }
            }
        }
        // what each cleaner part really freed this time, for the AI's numbers next time
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut freed: std::collections::BTreeMap<String, u64> = Default::default();
        for it in &run.items {
            if let (Some(rule), ItemState::Done(o), false) = (&it.rule, &it.state, it.privacy) {
                if !succeeded(o) || o.freed == 0 { continue; }
                *freed.entry(rule.clone()).or_default() += o.freed;
            }
        }
        for (rule, b) in freed {
            self.advisor.memory.freed.insert(rule, (b, now));
        }
        // the folders compressed, for "Compressed" and Uncompress (F1)
        for it in &run.items {
            let (Some(c), ItemState::Done(o)) = (&it.command, &it.state) else { continue };
            let Some(alg) = sprawl_advisor::remedies::compress_alg(c) else { continue };
            // compressed now (some files or all), or found compressed already by an earlier run:
            // recorded, so it can be undone
            let Some(d) = &o.compress else { continue };
            note_compressed(&mut self.advisor.memory.compressed, &it.path.display().to_string(), alg, now, it.bytes, o.freed, d, succeeded(o));
        }
        self.save_memory();
        self.advisor.cleanup.done = Some(done);
        // what ran no longer counts as ticked, nor is put back by the Cleaners tab on this
        // report; the other ticks stay as they were (a "Clean up just this" runs that one only)
        self.advisor.cl.preview = None;
        // (only the items that started: a stopped batch's waiting ones stay ticked)
        let c = &mut self.advisor.cleanup;
        for it in run.items.iter().filter(|it| !matches!(it.state, ItemState::Waiting)) {
            c.ticked.remove(&key(&it.path));
        }
        c.auto = false;
        // the tree as it is now: each item's folder scanned again, or taken out when gone
        self.apply_rescans(run.rescans);
        // the registry parts read again, so their counts and rows match what went
        self.refresh_registry_advice();
        // the Cleaners tab's own read: read again
        if self.own_active() {
            self.own_start();
        }
    }

    /// The clean-up's panel: running, or the result.
    pub(crate) fn cleanup_status_xaml(&self) -> String {
        let c = &self.advisor.cleanup;
        let mut x = String::new();
        if let Some(run) = &c.running {
            // a compress reports what it has gone through, not what it freed
            let freed: u64 = run.items.iter().filter(|it| !it.recycle && !it.privacy).map(|it| match &it.state {
                ItemState::Running(_) if it.fate == Fate::Compress => 0,
                ItemState::Running(f) => *f,
                ItemState::Done(o) => o.freed,
                ItemState::Waiting => 0,
            }).sum();
            let only_compress = run.items.iter().all(|it| it.fate == Fate::Compress);
            // a compress's saving is measured when it ends: meanwhile, how far through it is
            let through: u64 = run.items.iter().map(|it| match &it.state {
                ItemState::Running(f) => (*f).min(it.bytes),
                ItemState::Done(_) => it.bytes,
                ItemState::Waiting => 0,
            }).sum();
            let total: u64 = run.items.iter().map(|it| it.bytes).sum();
            let head = if only_compress && freed == 0 { format!("Compressing... {} of {} gone through", self.size(through), self.size(total)) }
                else if only_compress { format!("Compressing... {} of {} gone through, {} saved so far", self.size(through), self.size(total), self.size(freed)) }
                else { format!("Cleaning up... {} freed so far", self.size(freed)) };
            x += &format!(
                r##"<Border Padding="14,12" CornerRadius="{{$rc8}}" Background="{{$accentwash}}" BorderBrush="{{$accentline}}" BorderThickness="1"><StackPanel Spacing="8"><StackPanel Orientation="Horizontal" Spacing="10"><ProgressRing IsActive="True" Width="18" Height="18"/><TextBlock Text="{}" {num} FontSize="{{$fs15}}" FontWeight="SemiBold" VerticalAlignment="Center"/><Button x:Name="AdvCleanStop" Content="Stop"/></StackPanel>"##,
                ui::esc(&head),
                num = crate::look::NUM
            );
            for (i, it) in run.items.iter().enumerate() {
                let (glyph, colour, state) = match &it.state {
                    ItemState::Waiting => ("&#xE823;", crate::tokens::refer("text3"), "Waiting".to_string()),
                    ItemState::Running(_) if it.privacy => ("&#xE895;", crate::tokens::refer("link"), "Removing...".to_string()),
                    ItemState::Done(o) if it.privacy && it.rule.as_deref().is_some_and(sprawl_advisor::regclean::is_id) && o.registry.as_ref().is_none_or(|r| r.removed == 0) => ("&#xE7BA;", crate::tokens::refer("warn"), "Nothing was removed".to_string()),
                    ItemState::Done(o) if it.privacy && o.problems.is_empty() && (o.edited.is_some() || o.files > 0 || o.registry.as_ref().is_some_and(|r| r.removed > 0)) => ("&#xE73E;", crate::tokens::refer("good"), "Removed".to_string()),
                    ItemState::Done(o) if it.privacy && o.registry.as_ref().is_some_and(|r| r.removed > 0) => {
                        let n = o.registry.as_ref().map_or(0, |r| r.removed);
                        ("&#xE7BA;", crate::tokens::refer("warn"), format!("{n} {} removed; some couldn't go", if n == 1 { "value" } else { "values" }))
                    }
                    ItemState::Done(_) if it.privacy => ("&#xE7BA;", crate::tokens::refer("warn"), "Held back: nothing was changed".to_string()),
                    ItemState::Running(f) => ("&#xE895;", crate::tokens::refer("link"), running_label(it, *f)),
                    ItemState::Done(o) if it.fate == Fate::Compress => compress_label(o),
                    ItemState::Done(o) if o.tool_unconfirmed => ("&#xE7BA;", crate::tokens::refer("warn"), "Windows hasn't confirmed the tool stopped".to_string()),
                    ItemState::Done(o) if it.recycle && o.problems.is_empty() => ("&#xE73E;", crate::tokens::refer("good"), format!("{} to the Recycle Bin", self.size(o.recycled))),
                    ItemState::Done(o) if it.recycle => ("&#xE7BA;", crate::tokens::refer("warn"), format!("{} to the Recycle Bin; some couldn't go", self.size(o.recycled))),
                    ItemState::Done(o) if o.saving_unknown && succeeded(o) => ("&#xE73E;", crate::tokens::refer("good"), "Done; the saving couldn't be measured".to_string()),
                    ItemState::Done(o) if o.problems.is_empty() => ("&#xE73E;", crate::tokens::refer("good"), format!("Freed {}", self.size(o.freed))),
                    ItemState::Done(o) => ("&#xE7BA;", crate::tokens::refer("warn"), format!("Freed {}; some couldn't go", self.size(o.freed))),
                };
                x += &format!(
                    r##"<Grid ColumnSpacing="10"><Grid.ColumnDefinitions><ColumnDefinition Width="18"/><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions><FontIcon Glyph="{glyph}" FontSize="{{$fs13}}" Foreground="{colour}"/><TextBlock Grid.Column="1" Text="{}" ToolTipService.ToolTip="{0}" FontSize="{{$fs12}}" TextTrimming="CharacterEllipsis"/><TextBlock x:Name="AdvCS{i}" Grid.Column="2" Text="{}" {num} MinWidth="160" TextAlignment="Right" FontSize="{{$fs12}}" Foreground="{{$text2}}"/></Grid>"##,
                    ui::esc(&it.title),
                    ui::esc(&state),
                    num = crate::look::NUM
                );
            }
            x += "</StackPanel></Border>";
        } else if let Some(d) = &c.done {
            let fine = d.problems.is_empty() && !d.stopped && d.freed + d.recycled + (d.privacy_items + d.registry_items) as u64 + d.unmeasured as u64 > 0;
            let (bg, border, glyph, colour) = if fine { (crate::tokens::refer("goodwash"), crate::tokens::refer("goodline"), "&#xE73E;", crate::tokens::refer("good")) } else { (crate::tokens::refer("warnwash"), crate::tokens::refer("warnline"), "&#xE7BA;", crate::tokens::refer("warn")) };
            let items = if d.items == 1 { "1 item".to_string() } else { format!("{} items", d.items) };
            let head = match (d.stopped, d.items) {
                (true, 0) if d.recycled == 0 && d.privacy_items + d.registry_items == 0 => "Stopped. Nothing was freed.".to_string(),
                (false, 0) if d.recycled == 0 && d.privacy_items + d.registry_items == 0 => "Nothing was freed.".to_string(),
                (true, 0) => "Stopped.".to_string(),
                (false, 0) => String::new(),
                (true, _) => format!("Stopped. Freed {} from {items}.", self.size(d.freed)),
                (false, _) => format!("Freed {} from {items}.", self.size(d.freed)),
            };
            let binned = if d.recycled_items == 1 { "1 item".to_string() } else { format!("{} items", d.recycled_items) };
            let head = match d.recycled {
                0 => head,
                r => format!("{head} {} ({binned}) sent to the Recycle Bin.", self.size(r)).trim().to_string(),
            };
            let head = match d.unmeasured {
                0 => head,
                n => {
                    let head = if head == "Nothing was freed." { String::new() } else { head };
                    let what = if n == 1 { "1 tool finished; what it saved couldn't be measured.".to_string() } else { format!("{n} tools finished; what they saved couldn't be measured.") };
                    format!("{head} {what}").trim().to_string()
                }
            };
            let head = match d.privacy_items + d.registry_items {
                0 => head,
                n => format!("{head} {} removed.", privacy_count(n)).trim().to_string(),
            };
            // what happened to them, in plain words
            let gone = done_words(d);
            let gone = gone.as_str();
            let mut reg = String::new();
            if !d.registry.is_empty() {
                reg += r##"<TextBlock Text="Registry entries removed. Each part's values were copied to a backup first: Put back writes the removed values back; values written since stay." FontSize="{$fs12}" Foreground="{$text2}" TextWrapping="Wrap"/>"##;
                for (i, r) in d.registry.iter().enumerate() {
                    reg += &format!(
                        r##"<Grid ColumnSpacing="10"><Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions><TextBlock Text="{}" ToolTipService.ToolTip="{0}" FontSize="{{$fs12}}" VerticalAlignment="Center" TextTrimming="CharacterEllipsis"/><StackPanel Grid.Column="1" Orientation="Horizontal" Spacing="8"><TextBlock Text="{}" {num} FontSize="{{$fs12}}" Foreground="{{$text2}}" VerticalAlignment="Center"/><Button x:Name="AdvRegBack{i}" Content="Put back"/></StackPanel></Grid>"##,
                        ui::esc(&r.title),
                        if r.removed == 1 { "1 value".to_string() } else { format!("{} values", r.removed) },
                        num = crate::look::NUM
                    );
                }
            }
            x += &format!(
                r##"<Border Padding="14,12" CornerRadius="{{$rc8}}" Background="{bg}" BorderBrush="{border}" BorderThickness="1"><StackPanel Spacing="6"><Grid><StackPanel Orientation="Horizontal" Spacing="10"><FontIcon Glyph="{glyph}" FontSize="{{$fs16}}" Foreground="{colour}"/><TextBlock Text="{}" {num} FontSize="{{$fs15}}" FontWeight="SemiBold"/></StackPanel><Button x:Name="AdvCleanedOk" HorizontalAlignment="Right" Content="OK"/></Grid>{reg}<TextBlock Text="{gone} The tree, the map and the findings are updated.{}" FontSize="{{$fs12}}" Foreground="{{$text2}}" TextWrapping="Wrap"/><StackPanel Orientation="Horizontal" Spacing="8"><Button x:Name="AdvCleanMore" Content="Find more with AI"/>{log}</StackPanel>"##,
                ui::esc(&head),
                self.tree.as_ref().and_then(|t| crate::win32::disk_space(&t.path_of(sprawl_core::ROOT))).map_or(String::new(), |(_, free)| ui::esc(&format!(" The disk now has {} free.", self.size(free)))),
                num = crate::look::NUM,
                // the record of what went: its file, or why there is none and the text to copy
                log = match &d.log {
                    Some(Ok(_)) => r##"<Button x:Name="AdvCleanLog" Content="See what was removed"/>"##,
                    Some(Err(_)) => r##"<Button x:Name="AdvCleanCopy" Content="Copy summary" ToolTipService.ToolTip="What this clean-up removed, as its record would have said"/>"##,
                    None => "",
                }
            );
            if let Some(Err(e)) = &d.log {
                x += &format!(
                    r##"<TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$warn}}" TextWrapping="Wrap"/>"##,
                    ui::esc(&format!("The clean-up finished, but its record couldn't be saved ({e}). Copy summary keeps what it removed."))
                );
            }
            // a privacy set held because its browser was open leads somewhere
            if !d.privacy_open.is_empty() {
                x += &format!(
                    r##"<StackPanel Orientation="Horizontal" Spacing="8"><TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$warn}}" TextWrapping="Wrap" VerticalAlignment="Center"/><Button x:Name="AdvPvAgain" Content="Check again"/></StackPanel>"##,
                    ui::esc(&close_then(&d.privacy_open))
                );
            }
            if !d.problems.is_empty() {
                x += r##"<TextBlock Text="Some things couldn't go (in use, no access, or no room in the Recycle Bin): they stay as they were." FontSize="{$fs12}" Foreground="{$warn}" TextWrapping="Wrap"/>"##;
                for p in d.problems.iter().take(8) {
                    x += &format!(r##"<TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$text3}}" TextWrapping="Wrap" Margin="10,0,0,0"/>"##, ui::esc(p));
                }
            }
            if d.kept_new + d.kept_chosen + d.kept_protected > 0 {
                let mut parts = Vec::new();
                if d.kept_new > 0 {
                    parts.push(format!("{} new since the scan", d.kept_new));
                }
                if d.kept_chosen > 0 {
                    parts.push(format!("{} you chose to keep", d.kept_chosen));
                }
                if d.kept_protected > 0 {
                    parts.push(format!("{} protected (mail stores, disk images and the like)", d.kept_protected));
                }
                x += &format!(r##"<TextBlock Text="Left alone: {}." FontSize="{{$fs12}}" Foreground="{{$text2}}" TextWrapping="Wrap"/>"##, ui::esc(&parts.join(", ")));
            }
            if let Some(keep) = &d.first_kept_path {
                x += &format!(r##"<TextBlock Text="{}." FontSize="{{$fs12}}" Foreground="{{$text2}}" TextWrapping="Wrap"/>"##, ui::esc(&sprawl_advisor::memory::keep_reason(keep)));
            }
            if !d.output.is_empty() {
                x += &format!(
                    r##"<Border Padding="10,8" CornerRadius="{{$rc5}}" Background="{{$shade}}"><TextBlock FontFamily="Consolas" FontSize="{{$fs12}}" TextWrapping="Wrap" IsTextSelectionEnabled="True" Text="{}"/></Border>"##,
                    d.output.iter().map(|l| ui::esc(l)).collect::<Vec<_>>().join("&#10;")
                );
            }
            if !d.prevention.is_empty() {
                x += r##"<TextBlock Text="Keep it from coming back" FontSize="{$fs13}" FontWeight="SemiBold" Margin="0,6,0,0"/>"##;
                for tip in d.prevention.iter().take(5) {
                    x += &format!(r##"<TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$text2}}" TextWrapping="Wrap" IsTextSelectionEnabled="True"/>"##, ui::esc(tip));
                }
            }
            x += "</StackPanel></Border>";
        }
        x
    }

    /// The selection tray's fold is open: the user's choice, else open in a tall window.
    pub(crate) fn tray_more(&self) -> bool {
        self.advisor.cl.tray_more.unwrap_or(self.win_h >= TRAY_ROOM)
    }

    /// The bar above the findings: what is ticked, and the ways to tick and clean.
    pub(crate) fn cleanup_bar_xaml(&self, goal: &str) -> String {
        let picked = self.ticked_findings();
        let privacy = self.ticked_privacy().len();
        let bytes: u64 = picked.iter().map(|(_, f)| self.review_size(f).0).sum();
        let up_to = picked.iter().any(|(_, f)| self.review_size(f).1);
        let num = crate::look::NUM;
        let admin_waiting = self.advice().is_some_and(|r| r.findings.iter().zip(&r.counted).any(|(f, c)| untickable(f, *c).is_none() && needs_admin(f)));
        // Nothing ticked: one line with the ways to tick. Review, Preview, Untick all and the
        // script have nothing to work on yet, so they wait until something is ticked.
        if picked.is_empty() && privacy == 0 && !admin_waiting {
            let options = if self.advisor.cleaners_tab_on() {
                ""
            } else {
                r##"<Button x:Name="AdvGoalOptions" Grid.Column="1" Content="Compare options for this goal" VerticalAlignment="Center"/>"##
            };
            return format!(
                r##"<Border Padding="12,8" CornerRadius="{{$rc8}}" Background="{{$surface3}}" BorderBrush="{{$line2}}" BorderThickness="1"><Grid ColumnSpacing="10"><Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
<StackPanel Orientation="Horizontal" Spacing="6" VerticalAlignment="Center"><TextBlock Text="Nothing ticked" FontSize="{{$fs13}}" FontWeight="SemiBold" VerticalAlignment="Center" Margin="0,0,8,0"/><Button x:Name="AdvSelSafe" Content="Tick the safe ones"/><TextBlock Text="or tick enough for" FontSize="{{$fs12}}" VerticalAlignment="Center" Margin="8,0,0,0" Foreground="{{$text2}}"/><TextBox x:Name="AdvGoal" Width="64" PlaceholderText="{goal}"/><TextBlock Text="GB" FontSize="{{$fs12}}" VerticalAlignment="Center" Foreground="{{$text2}}"/><Button x:Name="AdvSelGoal" Content="Tick"/></StackPanel>{options}</Grid></Border>"##
            );
        }
        // B2: what the ticked items take on disk now, and about what is left after
        let on_disk: u64 = picked.iter().map(|(_, f)| f.bytes).sum();
        let sizes = if picked.is_empty() {
            String::new()
        } else {
            format!(
                r##"<TextBlock {num} FontSize="{{$fs12}}" Foreground="{{$text2}}" Text="On disk now {}  ·  after {}{}  ·  frees {}{}"/>"##,
                self.size(on_disk), if up_to { "at least " } else { "about " }, self.size(on_disk.saturating_sub(bytes)), if up_to { "up to " } else { "about " }, self.size(bytes)
            )
        };
        // B6 and Fable's 1.0.11 note: one row (the count, Review, Preview) that always fits the
        // smallest window; the other ways to tick, the sizes and the script behind a fold. A
        // restart as administrator that items wait for stays on the row while it is folded.
        let more = self.tray_more();
        let none = picked.is_empty() && privacy == 0;
        let shape = tray_shape(more, self.win_h, admin_waiting);
        let admin_row = if shape.admin_on_top {
            r##"<Button x:Name="AdvAdmin" VerticalAlignment="Center" ToolTipService.ToolTip="Some items need administrator rights."><StackPanel Orientation="Horizontal" Spacing="6"><FontIcon Glyph="&#xE7EF;" FontSize="{$fs13}" Foreground="{$warn}"/><TextBlock Text="Restart as administrator"/></StackPanel></Button>"##
        } else { "" };
        let fold = format!(
            r##"<Button x:Name="AdvTrayMore" Grid.Column="1" VerticalAlignment="Center" Padding="8,2" FontSize="{{$fs12}}" CornerRadius="{{$rc4}}" Style="{{StaticResource SprawlSubtle}}" AutomationProperties.Name="{0}" ToolTipService.ToolTip="{0}"><StackPanel Orientation="Horizontal" Spacing="6"><TextBlock Text="{1}"/><FontIcon Glyph="{2}" FontSize="{{$fs12}}"/></StackPanel></Button>"##,
            if more { "Fewer ways to tick" } else { "More ways to tick, sizes and the script" },
            if more { "Less" } else { "More" },
            if more { "&#xE70E;" } else { "&#xE70D;" }
        );
        let mut x = format!(
            r##"<Border Padding="12,8" CornerRadius="{{$rc8}}" Background="{{$surface3}}" BorderBrush="{{$line2}}" BorderThickness="1"><StackPanel Spacing="8">
<Grid ColumnSpacing="8"><Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions><StackPanel Orientation="Horizontal" Spacing="8"><TextBlock Text="{}" {num} FontSize="{{$fs15}}" FontWeight="SemiBold" VerticalAlignment="Center" Margin="0,0,6,0"/>{first}{prev}{admin_row}</StackPanel>{fold}</Grid>
"##,
            match (picked.is_empty(), privacy) {
                (true, 0) => "Nothing ticked".to_string(),
                (true, n) => format!("{} ticked", privacy_count(n)),
                (false, 0) => format!("{} ticked · {}{}", picked.len(), if up_to { "up to " } else { "" }, self.size(bytes)),
                (false, n) => format!("{} ticked · {}{}, and {}", picked.len(), if up_to { "up to " } else { "" }, self.size(bytes), privacy_count(n)),
            },
            // nothing ticked (only a restart waits): the way to tick, not a Review with nothing in it
            first = if none {
                r##"<Button x:Name="AdvSelSafe" Content="Tick the safe ones" VerticalAlignment="Center"/>"##.to_string()
            } else {
                r##"<Button x:Name="AdvClean" Content="Review selection..." Style="{StaticResource SprawlPrimary}"/>"##.to_string()
            },
            prev = if self.advisor.cleaners_tab_on() && !none {
                format!(
                    r##"<Button x:Name="AdvClPrev" Content="Preview" IsEnabled="{}" ToolTipService.ToolTip="The exact files that would go, counted now. Nothing is deleted."/>"##,
                    if picked.is_empty() || matches!(self.advisor.cl.preview, Some(crate::cleaners::PreviewRun::Counting(_))) { "False" } else { "True" }
                )
            } else {
                String::new()
            },
        );
        if shape.fold == Fold::Closed {
            x += "</StackPanel></Border>";
            return x;
        }
        let ways = format!(
            r##"<StackPanel Orientation="Horizontal" Spacing="6">{}<Button x:Name="AdvSelNone" Content="Untick all" VerticalAlignment="Center"/><Border Width="1" Height="22" Margin="4,0" Background="{{$edge}}" VerticalAlignment="Center"/><TextBlock Text="or tick enough for" FontSize="{{$fs12}}" VerticalAlignment="Center" Foreground="{{$text2}}"/><TextBox x:Name="AdvGoal" Width="64" PlaceholderText="{goal}"/><TextBlock Text="GB" FontSize="{{$fs12}}" VerticalAlignment="Center" Foreground="{{$text2}}"/><Button x:Name="AdvSelGoal" Content="Tick"/></StackPanel>"##,
            if none { "" } else { r##"<Button x:Name="AdvSelSafe" Content="Tick the safe ones" VerticalAlignment="Center"/>"## },
        );
        let export = r##"<Button x:Name="AdvExport" Padding="0" FontSize="{$fs12}" BorderThickness="0" Background="Transparent" Foreground="{$text3}" Content="Save as a script instead..."/>"##;
        if shape.fold == Fold::Compact {
            // a short window: the ways to tick, then the sizes and the script on one line;
            // nothing in a box that cuts a line through (review), the hint left out
            x += &ways;
            x += &format!(
                r##"<Grid ColumnSpacing="12"><Grid.ColumnDefinitions><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions><Border VerticalAlignment="Center">{sizes}</Border>{}<Border Grid.Column="2" VerticalAlignment="Center">{export}</Border></Grid>"##,
                if self.advisor.cleaners_tab_on() { String::new() } else { r##"<Button x:Name="AdvGoalOptions" Grid.Column="1" Content="Compare options for this goal"/>"##.to_string() },
            );
            x += "</StackPanel></Border>";
            return x;
        }
        x += &ways;
        x += &format!(
            "{sizes}{}",
            if self.advisor.cleanup.auto && !picked.is_empty() {
                ui::note("The safe ones are ticked.", "Change the ticks, then review them: nothing goes before you confirm.")
            } else {
                ui::note("Review what is ticked:", "nothing goes before you confirm. Sprawl removes it itself and shows what was freed.")
            },
        );
        if admin_waiting && !shape.admin_on_top {
            x += r##"<StackPanel Orientation="Horizontal" Spacing="8"><FontIcon Glyph="&#xE7EF;" FontSize="{$fs13}" Foreground="{$warn}"/><TextBlock Text="Some items need administrator rights." FontSize="{$fs12}" Foreground="{$text2}" VerticalAlignment="Center"/><Button x:Name="AdvAdmin" Content="Restart as administrator"/></StackPanel>"##;
        }
        if !self.advisor.cleaners_tab_on() {
            x += r##"<Button x:Name="AdvGoalOptions" Content="Compare options for this goal" HorizontalAlignment="Left"/>"##;
        }
        x += export;
        x += "</StackPanel></Border>";
        x
    }

    /// The review before anything goes.
    pub(crate) fn cleanup_review_xaml(&self) -> String {
        let all = self.ticked_findings();
        // what the run will hold back is shown with its reason, and not counted
        let policy = all.iter().any(|(_, f)| external_command(f).is_some())
            .then(|| clean::ToolProtection::load(&self.advisor.memory.kept_paths()));
        let mut held = Vec::new();
        let mut picked = Vec::new();
        let mut reviewed = self.advisor.cleanup.reviewed_tools.borrow_mut();
        for (i, f) in all {
            let compression_error = compression_command(&f).and_then(|command| {
                // Redraws must not replace the identity that was shown at review.
                let mut receipts = self.advisor.cleanup.reviewed_compressions.borrow_mut();
                receipts.entry((f.path.clone(), command.clone()))
                    .or_insert_with(|| sprawl_advisor::remedies::review_compression(&f.path, &command))
                    .as_ref().err().cloned()
            });
            let tool = external_command(&f);
            let tool_error = tool.as_ref().zip(policy.as_ref()).and_then(|(command, policy)| {
                let held_here = self.held_here(&f);
                reviewed.entry((f.path.clone(), command.clone())).or_insert_with(|| {
                    if let Some(why) = held_here { return Err(why); }
                    policy.as_ref().map_err(String::clone).and_then(|policy| clean::review_external(&f, policy))
                }).as_ref().err().cloned()
            });
            if let Some(why) = compression_error.or(tool_error).or_else(|| self.held_here(&f)) {
                held.push((f, why));
            } else {
                picked.push((i, f));
            }
        }
        let privacy = self.ticked_privacy();
        let bytes: u64 = picked.iter().map(|(_, f)| self.review_size(f).0).sum();
        let up_to = picked.iter().any(|(_, f)| self.review_size(f).1);
        let own = picked.iter().any(|(_, f)| f.risk >= Risk::Orange);
        let bin_on = self.recycle_on();
        let mut x = format!(
            r##"<Border Padding="14,12" CornerRadius="{{$rc8}}" Background="{{$surface3}}" BorderBrush="{{$accentline}}" BorderThickness="1"><StackPanel Spacing="8"><TextBlock Text="{}" FontSize="{{$fs16}}" FontWeight="SemiBold"/><TextBlock Text="{}" FontSize="{{$fs13}}" FontWeight="SemiBold" Foreground="{{$warn}}" TextWrapping="Wrap"/><TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$text2}}" TextWrapping="Wrap"/>"##,
            // all three escaped: the lead line quotes a group's name ("Deleted for good"), and
            // a quote left in would end the attribute, fail the whole review, and leave the bar
            // on screen as if Review did nothing
            ui::esc(&{
                // the privacy items: by number, never in the space
                // a shrink's win is known only after it ran (F3)
                let unknown = picked.iter().any(|(_, f)| sprawl_advisor::remedies::shrinks(f));
                let space = match picked.len() {
                    0 => String::new(),
                    n => format!(
                        "{}, {}",
                        if n == 1 { "1 item".to_string() } else { format!("{n} items") },
                        if unknown && bytes == 0 {
                            "the space known only after".to_string()
                        } else if unknown {
                            format!("{} and more", self.size(bytes))
                        } else if up_to {
                            format!("up to {}", self.size(bytes))
                        } else {
                            format!("about {}", self.size(bytes))
                        }
                    ),
                };
                match (space.is_empty(), privacy.len()) {
                    // everything ticked is held back
                    (true, 0) => "Nothing ticked can run now".to_string(),
                    (_, 0) => format!("Clean up {space}?"),
                    (true, n) => format!("Clean up {}?", privacy_count(n)),
                    (false, n) => format!("Clean up {space}, and {}?", privacy_count(n)),
                }
            }),
            // the same outcome list as the groups and the button
            ui::esc(&lead_line(&picked.iter().map(|(_, f)| outcome(f, bin_on)).collect::<Vec<_>>(), privacy.len())),
            ui::esc(&{
                let tools = picked.iter().filter(|(_, f)| external_command(f).is_some()).count();
                let in_place = picked.iter().filter(|(_, f)| sprawl_advisor::remedies::compresses(f) || sprawl_advisor::remedies::shrinks(f)).count();
                let own = format!(
                    "Sprawl removes them itself. Links inside are never followed: deleted for good, a link is removed as a link; with the Recycle Bin it stays where it is (what it points to stays either way). Files a program has locked are skipped, and anything created or changed since the scan began ({}) is left alone, as is anything you chose to keep.",
                    sprawl_core::local_time(self.active_began())
                );
                let tool = "Sprawl checks the program's cleanup scope again before launching it. An unknown scope or one that reaches a kept path or skipped folder is held back. Inside an allowed scope the program decides what goes, including files new since the scan.";
                let mut text = Vec::new();
                if tools + in_place < picked.len() { text.push(own.as_str()); }
                if tools > 0 { text.push(tool); }
                text.join(" ")
            })
        );
        // only privacy items: no space lines, no space list
        if picked.is_empty() {
            x = x.replace(r##"<TextBlock Text="" FontSize="{$fs13}" FontWeight="SemiBold" Foreground="{$warn}" TextWrapping="Wrap"/><TextBlock Text="" FontSize="{$fs12}" Foreground="{$text2}" TextWrapping="Wrap"/>"##, "");
        }
        // the rows scroll; the boxes and buttons under them stay in view
        x += r##"<ScrollViewer MaxHeight="190" VerticalScrollBarVisibility="Auto" HorizontalScrollBarVisibility="Disabled" Padding="0,0,12,0"><StackPanel Spacing="8">"##;
        // grouped by what will happen to each, the one that can't be undone first
        let mut rows: Vec<&(usize, Finding)> = picked.iter().collect();
        rows.sort_by_key(|(_, f)| outcome(f, bin_on) as u8);
        let mut group = None;
        for (_, f) in rows {
            let o = outcome(f, bin_on);
            if group != Some(o) {
                group = Some(o);
                let of: Vec<&Finding> = picked.iter().map(|(_, f)| f).filter(|f| outcome(f, bin_on) == o).collect();
                let size: u64 = of.iter().map(|f| self.review_size(f).0).sum();
                let n = if of.len() == 1 { "1 item".to_string() } else { format!("{} items", of.len()) };
                let total = if o == Fate::Link || size == 0 { String::new() } else { format!(" · {}", self.size(size)) };
                x += &format!(
                    r##"<TextBlock Text="{}" FontSize="{{$fs12}}" FontWeight="SemiBold" Foreground="{}" Margin="0,4,0,0"/>"##,
                    ui::esc(&format!("{} · {n}{total}", o.heading())),
                    if o == Fate::Gone { crate::tokens::refer("warn") } else { crate::tokens::refer("text1") }
                );
            }
            let what = crate::advisor::risk_words_for(f);
            let ai = if matches!(f.source, Source::Model(_)) { " · suggested by the AI" } else { "" };
            // a command is shown whole (R7): what runs is never cut short
            let wrap = if matches!(clean::action(f), Some((Action::Tool { .. }, _))) { r#"TextWrapping="Wrap" IsTextSelectionEnabled="True""# } else { r#"TextTrimming="CharacterEllipsis""# };
            x += &format!(
                r##"<Grid ColumnSpacing="10"><Grid.ColumnDefinitions><ColumnDefinition Width="10"/><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>{}<StackPanel Grid.Column="1"><TextBlock Text="{}" ToolTipService.ToolTip="{1}" FontSize="{{$fs13}}" TextTrimming="CharacterEllipsis"/><TextBlock Text="{}{ai}" ToolTipService.ToolTip="{2}" FontSize="{{$fs12}}" Foreground="{{$text3}}" {wrap}/></StackPanel><TextBlock Grid.Column="2" Text="{}" FontSize="{{$fs13}}" VerticalAlignment="Center"/></Grid>"##,
                crate::advisor::risk_mark(f.risk, 8, ""),
                ui::esc(&f.title),
                ui::esc(&match clean::action(f) {
                    Some((Action::Tool { command }, _)) => match reviewed.get(&(f.path.clone(), command.clone())) {
                        Some(Ok(receipt)) => format!("{what} · {}", receipt.description()),
                        _ => format!("{what} · runs: {command}"),
                    },
                    Some((Action::Link { keep, copies }, _)) => format!("{} to {}, compared again first", if copies.len() == 1 { "1 copy made a link".to_string() } else { format!("{} copies made links", copies.len()) }, keep.display()),
                    // not "gone for good": the bin can give it back (its group says so)
                    _ if goes_to_bin(f, bin_on) => {
                        let what = if f.forced_from.is_some() { "You ticked it yourself" } else if f.risk == Risk::Orange { "Your own files" } else { what };
                        format!("{what} · {}", f.path.display())
                    }
                    _ => format!("{what} · {}", f.path.display()),
                }),
                match self.review_size(f) {
                    (b, true) => format!("up to {}", self.size(b)),
                    (b, false) if f.estimate() => format!("{} now", self.size(b)),
                    (b, false) => self.size(b),
                }
            );
        }
        if !held.is_empty() {
            x += &format!(r##"<TextBlock Text="{}" FontSize="{{$fs12}}" FontWeight="SemiBold" Foreground="{{$text3}}" Margin="0,4,0,0"/>"##, ui::esc(&format!("Held back, not run · {}", if held.len() == 1 { "1 item".to_string() } else { format!("{} items", held.len()) })));
        }
        for (f, why) in &held {
            x += &format!(
                r##"<Grid ColumnSpacing="10"><Grid.ColumnDefinitions><ColumnDefinition Width="10"/><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions><FontIcon Glyph="&#xE7BA;" FontSize="{{$fs10}}" Foreground="{{$warn}}"/><StackPanel Grid.Column="1"><TextBlock Text="{}" ToolTipService.ToolTip="{0}" FontSize="{{$fs13}}" TextTrimming="CharacterEllipsis" Foreground="{{$text3}}"/><TextBlock Text="Held back: {}" FontSize="{{$fs12}}" Foreground="{{$warn}}" TextWrapping="Wrap"/></StackPanel><TextBlock Grid.Column="2" Text="not run" FontSize="{{$fs13}}" VerticalAlignment="Center" Foreground="{{$text3}}"/></Grid>"##,
                ui::esc(&f.title),
                ui::esc(why),
            );
        }
        x += "</StackPanel></ScrollViewer>";
        if picked.is_empty() && held.is_empty() {
            x = x.replace(r##"<ScrollViewer MaxHeight="190" VerticalScrollBarVisibility="Auto" HorizontalScrollBarVisibility="Disabled" Padding="0,0,12,0"><StackPanel Spacing="8"></StackPanel></ScrollViewer>"##, "");
        }
        x += &self.privacy_review_xaml(&privacy);
        // everything changed since the scan began stays: an old scan leaves most of it
        if let Some(age) = scan_age_words(self.active_began(), std::time::SystemTime::now()) {
            x += &format!(
                r##"<StackPanel Orientation="Horizontal" Spacing="8"><FontIcon Glyph="&#xE823;" FontSize="{{$fs13}}" Foreground="{{$warn}}"/><TextBlock Text="The scan is {age} old. What changed since it began is left alone, so this may free less than shown. Scan again first for a full clean-up." FontSize="{{$fs12}}" Foreground="{{$warn}}" TextWrapping="Wrap" MaxWidth="760" VerticalAlignment="Center"/><Button x:Name="AdvRescanOld" Content="Scan again" VerticalAlignment="Center"/></StackPanel>"##
            );
        }
        for (_, f) in picked.iter().filter(|(_, f)| crate::advisor::gone_for_good(f) && !goes_to_bin(f, bin_on)) {
            x += &format!(r##"<TextBlock Text="{}: what is in it now cannot be brought back afterwards." FontSize="{{$fs12}}" Foreground="{{$warn}}" TextWrapping="Wrap"/>"##, ui::esc(&f.title));
        }
        // what the user keeps inside a ticked folder stays: say which
        let kept: Vec<PathBuf> = self
            .advisor
            .memory
            .kept_paths()
            .into_iter()
            .filter(|k| {
                let k = PathBuf::from(key(k));
                picked.iter().any(|(_, f)| !matches!(clean::action(f), Some((Action::Tool { .. }, _))) && k.starts_with(PathBuf::from(key(&f.path))))
            })
            .collect();
        if !kept.is_empty() {
            x += r##"<StackPanel Spacing="2"><TextBlock Text="Kept, because you chose to keep them:" FontSize="{$fs12}" Foreground="{$text2}"/>"##;
            for k in kept.iter().take(6) {
                x += &format!(r##"<TextBlock Text="{}" ToolTipService.ToolTip="{0}" FontSize="{{$fs12}}" Foreground="{{$text3}}" TextTrimming="CharacterEllipsis" Margin="10,0,0,0"/>"##, ui::esc(&k.display().to_string()));
            }
            if kept.len() > 6 {
                x += &format!(r##"<TextBlock Text="and {} more" FontSize="{{$fs12}}" Foreground="{{$text3}}" Margin="10,0,0,0"/>"##, kept.len() - 6);
            }
            x += "</StackPanel>";
        }
        // an open application: a part that must have it closed stays, the rest skip what it holds
        let mut must: Vec<String> = Vec::new();
        let mut warn: Vec<String> = Vec::new();
        // (a privacy set's browser is said in its own block)
        for (_, f) in &picked {
            match self.app_open(f) {
                Some((app, sprawl_advisor::cleaners::Closed::Must)) if !must.contains(&app) => must.push(app),
                Some((app, sprawl_advisor::cleaners::Closed::Warn)) if !warn.contains(&app) => warn.push(app),
                _ => {}
            }
        }
        if !must.is_empty() || !warn.is_empty() {
            x += r##"<StackPanel Spacing="4">"##;
            if !must.is_empty() {
                x += &format!(
                    r##"<TextBlock Text="{} {} open: close {} first, or its parts stay. Sprawl never closes a program." FontSize="{{$fs12}}" Foreground="{{$warn}}" TextWrapping="Wrap"/>"##,
                    ui::esc(&must.join(", ")),
                    if must.len() == 1 { "is" } else { "are" },
                    if must.len() == 1 { "it" } else { "them" }
                );
            }
            if !warn.is_empty() {
                x += &format!(r##"<TextBlock Text="{} {} open: files in use are skipped." FontSize="{{$fs12}}" Foreground="{{$warnquiet}}" TextWrapping="Wrap"/>"##, ui::esc(&warn.join(", ")), if warn.len() == 1 { "is" } else { "are" });
            }
            x += r##"<Button x:Name="AdvClCheck" Content="Check again"/></StackPanel>"##;
        }
        if own {
            // all of the user's own go to the bin: they can be brought back from there
            // copies made links lose nothing, but behave as one file from then on (F4)
            let mine = || picked.iter().filter(|(_, f)| f.risk >= Risk::Orange);
            let all_links = mine().all(|(_, f)| f.links());
            let all_binned = mine().all(|(_, f)| goes_to_bin(f, bin_on) || f.links());
            x += &format!(
                r##"<CheckBox x:Name="AdvOwnOk" IsChecked="{}" Content="{}" FontSize="{{$fs13}}"/>"##,
                if self.advisor.cleanup.own_ok { "True" } else { "False" },
                if all_links {
                    "These are my own files: make the copies links (then a change to one changes all)"
                } else if all_binned {
                    "These are my own files and I want them gone (to the Recycle Bin)"
                } else {
                    "These are my own files, I want them gone, and I know they can't be brought back"
                }
            );
        }
        let outcomes: Vec<Fate> = picked.iter().map(|(_, f)| outcome(f, bin_on)).collect();
        // red when anything is deleted for good (privacy sets skip the Recycle Bin too), the
        // accent when everything can be brought back or is a cleaner's own clean-up
        let style = if outcomes.contains(&Fate::Gone) || !privacy.is_empty() { "SprawlDanger" } else { "SprawlPrimary" };
        x += &format!(r##"<StackPanel Orientation="Horizontal" Spacing="8"><Button x:Name="AdvCleanNow" Content="{}" Style="{{StaticResource {style}}}" IsEnabled="{}"/>"##, ui::esc(&final_action(&outcomes, privacy.len())), if (picked.is_empty() && privacy.is_empty()) || (own && !self.advisor.cleanup.own_ok) || (!privacy.is_empty() && !self.advisor.cleanup.privacy_ok) { "False" } else { "True" });
        x += r##"<Button x:Name="AdvReviewBack" Content="Back"/></StackPanel>"##;
        x += "</StackPanel></Border>";
        x
    }
}

impl State {
    /// Settings > Cleaning, "Send my own files to the Recycle Bin" (on unless switched off).
    pub(crate) fn recycle_on(&self) -> bool {
        self.settings.bool("recycleOwn") != Some(false)
    }

    /// Draw the Advisor again when it is on screen.
    pub(crate) fn advisor_redraw(&mut self) {
        if self.view == crate::state::View::Advisor {
            self.render_advisor();
        }
    }
}

impl State {
    /// A message for the user, in the Advisor's foot next to the buttons (or the status line
    /// when the Advisor isn't on screen).
    pub(crate) fn adv_say(&self, msg: &str) {
        *self.advisor.msg.borrow_mut() = Some(msg.to_string());
        let shown = self.view == crate::state::View::Advisor
            && self.advisor.ffind::<crate::bindings::Microsoft::UI::Xaml::Controls::TextBlock>("AdvMsg").is_some_and(|t| {
                let _ = t.SetText(&msg.into());
                let _ = t.SetVisibility(crate::bindings::Microsoft::UI::Xaml::Visibility::Visible);
                self.advisor.slot_foot.touch("AdvMsg");
                true
            });
        if !shown {
            crate::state::text(&self.root, "StatusText", msg);
        }
    }

    /// The Advisor's foot, pinned under the list: the message, then the clean-up's status, review
    /// or bar, whatever section is open.
    pub(crate) fn advisor_foot_xaml(&self) -> String {
        let mut x = format!(r##"<StackPanel {} Spacing="8" Padding="18,10,18,12" BorderBrush="{{$line2}}" BorderThickness="0,1,0,0" Background="{{$panel}}">"##, crate::ui::NS);
        let msg = self.advisor.msg.borrow().clone();
        x += &format!(
            r##"<TextBlock x:Name="AdvMsg" Text="{}" FontSize="{{$fs12}}" Foreground="{{$link}}" TextWrapping="Wrap" Visibility="{}"/>"##,
            ui::esc(msg.as_deref().unwrap_or("")),
            if msg.is_some() { "Visible" } else { "Collapsed" }
        );
        let bare = x.len();
        x += &self.exported_xaml();
        let c = &self.advisor.cleanup;
        x += &self.cleanup_status_xaml();
        if c.running.is_none() {
            if c.review {
                x += &self.cleanup_review_xaml();
            } else if self.advice().is_some_and(|r| !r.privacy.is_empty() || r.findings.iter().zip(&r.counted).any(|(f, k)| !matches!(untickable(f, *k), Some("")))
                || !self.advisor.cleaners_tab_on() && (!r.games.is_empty() || self.advisor.goal_options || r.findings.iter().any(|f| f.remedy == Remedy::Move))) {
                x += &self.cleanup_bar_xaml(crate::advisor::GOAL_EXAMPLE);
            }
        }
        if msg.is_none() && x.len() == bare {
            return format!(r##"<StackPanel {}/>"##, crate::ui::NS);
        }
        x += "</StackPanel>";
        x
    }
}

impl State {
    /// The review's privacy block: each ticked part, what it removes and its exact files (the
    /// executor's own preview), a browser that is open, and a tick box of its own.
    fn privacy_review_xaml(&self, privacy: &[Finding]) -> String {
        if privacy.is_empty() {
            return String::new();
        }
        let spare = self.spare();
        let mut x = format!(r##"<Border Padding="10,8" CornerRadius="{{$rc6}}" Background="{{$surface1}}" BorderBrush="{{$warnline}}" BorderThickness="1"><StackPanel Spacing="6"><TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$text2}}" TextWrapping="Wrap"/>"##, ui::esc(PV_REVIEW_HEAD));
        if privacy.iter().any(|f| f.registry()) {
            x += &format!(r##"<TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$text2}}" TextWrapping="Wrap"/>"##, ui::esc(PV_REG_REVIEW));
        }
        let mut open: Vec<String> = Vec::new();
        for f in privacy {
            let browser = match &f.source {
                Source::Rule(id) => sprawl_advisor::privacy::part(id),
                _ => None,
            };
            let reg = match &f.source {
                Source::Rule(id) => sprawl_advisor::regclean::part(id),
                _ => None,
            };
            let preview = clean::action(f).and_then(|(a, _)| clean::preview(&f.path, &a, &spare, 0));
            let files: Vec<String> = preview.as_ref().map(|p| p.biggest.iter().map(|(p, b)| format!("{} ({})", p.display(), self.size(*b))).collect()).unwrap_or_default();
            let rows = preview.as_ref().map_or(0, |p| p.rows);
            let n = reg.map_or(0, |p| self.registry_values(p.id));
            let held = self.app_open(f).map(|(app, _)| app);
            if let Some(app) = &held {
                let short = browser.map_or(app.as_str(), |p| p.browser().short).to_string();
                if !open.contains(&short) {
                    open.push(short);
                }
            }
            x += &format!(
                r##"<StackPanel Spacing="1"><StackPanel Orientation="Horizontal" Spacing="8">{}<TextBlock Text="{}" FontSize="{{$fs13}}"/></StackPanel><TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$warn}}" TextWrapping="Wrap" Margin="16,0,0,0"/>"##,
                crate::advisor::risk_mark(f.risk, 8, crate::advisor::MID),
                ui::esc(&f.title),
                ui::esc(browser.map_or_else(|| reg.map_or("", |p| p.cost), |p| p.cost))
            );
            if reg.is_some() {
                x += &format!(r##"<TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$text3}}" TextWrapping="Wrap" Margin="16,0,0,0"/>"##, ui::esc(&if n == 1 { "1 value would be removed, after it is copied to a backup.".to_string() } else { format!("{n} values would be removed, after they are copied to a backup.") }));
            } else if files.is_empty() {
                x += r##"<TextBlock Text="Its files couldn't be read now: it will be held back." FontSize="{$fs12}" Foreground="{$text3}" Margin="16,0,0,0"/>"##;
            }
            for line in &files {
                x += &format!(r##"<TextBlock Text="{}" {} FontSize="{{$fs12}}" Foreground="{{$text3}}" TextTrimming="CharacterEllipsis" Margin="16,0,0,0" ToolTipService.ToolTip="{0}"/>"##, ui::esc(line), crate::look::NUM);
            }
            if rows > 0 {
                x += &format!(
                    r##"<TextBlock Text="At least {} row{} would go, in one transaction. The file may not get smaller." FontSize="{{$fs12}}" Foreground="{{$text3}}" Margin="16,0,0,0" TextWrapping="Wrap"/>"##,
                    rows,
                    if rows == 1 { "" } else { "s" }
                );
            }
            x += "</StackPanel>";
        }
        x += &format!(r##"<TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$text3}}" TextWrapping="Wrap"/>"##, ui::esc(sprawl_advisor::privacy::DELETED_NOTE));
        if !open.is_empty() {
            x += &format!(
                r##"<StackPanel Orientation="Horizontal" Spacing="8"><TextBlock Text="{}" FontSize="{{$fs12}}" Foreground="{{$warn}}" TextWrapping="Wrap" VerticalAlignment="Center"/><Button x:Name="AdvClCheck" Content="Check again"/></StackPanel>"##,
                ui::esc(&close_then(&open))
            );
        }
        x += &format!(r##"<CheckBox x:Name="AdvPrivOk" IsChecked="{}" Content="{}" FontSize="{{$fs13}}"/></StackPanel></Border>"##, if self.advisor.cleanup.privacy_ok { "True" } else { "False" }, PV_OK);
        x
    }
}
/// Open a run's log in Notepad, from the Windows folder (not whatever `notepad.exe` the
/// search path finds first).
pub(crate) fn open_log(p: &Path) -> std::io::Result<()> {
    let sys = sprawl_install::setup::system_dir().map_err(|e| std::io::Error::other(e.to_string()))?;
    let notepad = sys.parent().map_or_else(|| sys.join("notepad.exe"), |win| win.join("notepad.exe"));
    let notepad = if notepad.is_file() { notepad } else { sys.join("notepad.exe") };
    std::process::Command::new(notepad).arg(p).spawn().map(|_| ())
}

#[cfg(test)]
mod admin_tests {
    use super::*;
    use sprawl_advisor::finding::Source;

    #[test]
    fn recycle_bin_is_never_ticked_or_offered_as_delete() {
        let mut f = privacy_finding(Risk::Amber);
        // Use a path the second-click gate could otherwise turn into Delete.
        f.path = r"C:\Fixture\Recycle Bin".into();
        f.remedy = Remedy::Info;
        f.action = None;
        f.command = None;
        f.source = Source::Rule("fixture.info".into());
        assert!(second_try(&f, true));
        f.source = Source::Rule(clean::RECYCLE_BIN_RULE.into());
        assert!(untickable(&f, true).is_some());
        assert!(!second_try(&f, true));
        assert!(!crate::advisor::direct_delete(&f, false));
    }

    /// A privacy part as the engine makes one (cookies of a Chrome profile).
    fn privacy_finding(risk: Risk) -> Finding {
        let path = PathBuf::from(r"C:\Users\Sam\AppData\Local\Google\Chrome\User Data\Default\Network\Cookies");
        let mut f = Finding {
            path: path.clone(),
            owner: Some("Google Chrome".into()),
            bytes: 2 << 20,
            risk,
            remedy: Remedy::Delete,
            command: None,
            title: "Chrome: Cookies (Sam)".into(),
            evidence: vec![],
            confidence: 1.0,
            source: Source::Rule("privacy.chrome/cookies".into()),
            allow_protected: false,
            trusted: true,
            builtin: true,
            on_path: true,
            action: None,
            admin: false,
            carved: Vec::new(),
            gain: None,
            forced_from: None,
        };
        f.set_action(Action::Set { part: "privacy.chrome/cookies".into(), files: vec![path] }, false);
        f
    }

    /// The app's privacy wording promises nothing: the engine's word list, for every string the
    /// Privacy group, the review, the result card and Settings show.
    #[test]
    fn the_privacy_wording_promises_nothing() {
        let pref = crate::prefs::get("privacyCleaners").unwrap();
        let texts = [
            crate::cleaners::PV_HEAD.to_string(),
            crate::cleaners::PV_SUB.into(),
            crate::cleaners::PV_NONE.into(),
            crate::cleaners::PV_HELD.into(),
            PV_REVIEW_HEAD.into(),
            PV_REG_REVIEW.into(),
            PV_OK.into(),
            PV_DONE.into(),
            PV_REG_DONE.into(),
            privacy_count(1),
            privacy_count(3),
            close_then(&["Chrome".into(), "Edge".into()]),
            pref.label.into(),
            pref.help.into(),
            "Removing...".into(),
            "Removed".into(),
            "Held back: nothing was changed".into(),
            "Tick \"I understand what each of these removes\" first, or untick the privacy items.".into(),
        ];
        for t in &texts {
            let low = t.to_lowercase();
            for w in sprawl_advisor::privacy::PROMISE_WORDS {
                assert!(!low.contains(w), "{t:?} says {w:?}");
            }
        }
        assert_eq!(close_then(&["Chrome".into()]), "Close Chrome, then Check again.");
        // the program that held the set is the one named
        assert_eq!(holder(r"C:\x\Cookies: Chrome is open; nothing in this set was deleted", Some("Chrome")).as_deref(), Some("Chrome"));
        assert_eq!(holder(r"C:\x\Cookies: Windows couldn't say whether Chrome is open; nothing in this set was deleted", Some("Chrome")).as_deref(), Some("Chrome"));
        assert_eq!(holder(r"C:\x\Cookies: in use by Windows PowerShell 5.1, Notepad; nothing in this set was deleted", Some("Chrome")).as_deref(), Some("Windows PowerShell 5.1, Notepad"));
        assert_eq!(holder("no longer there, so the set changed since the scan; nothing in this set was deleted", Some("Chrome")), None);
        assert!(!"Nothing was removed.".to_lowercase().contains("for good"));
        assert_eq!(pref.default_value().as_deref(), Some("0"), "off by default");
    }
}

#[cfg(test)]
mod review_tests {
    use super::{lead_line, Fate};

    /// The lead line as the review writes it into XAML (its other cases are tested beside it,
    /// in sprawl-shell).
    #[test]
    fn the_lead_line_can_sit_in_a_xaml_attribute() {
        // it quotes a group's name: escaped, it can sit in a XAML attribute (left raw, the quote
        // ended the attribute and the whole review failed to load, so Review did nothing)
        for o in [&[Fate::Gone, Fate::Tool][..], &[Fate::Gone, Fate::Bin], &[Fate::Bin, Fate::Tool]] {
            let l = lead_line(o, 1);
            assert!(l.contains('"'), "{o:?}: the case this guards");
            assert!(!crate::ui::esc(&l).contains('"'), "{o:?}");
        }
    }
}
