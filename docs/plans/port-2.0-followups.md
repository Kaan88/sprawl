# Sprawl 2.0 port: hand checks and follow-ups

Moved here on 2026-12-11 from a session scratch file so it survives. Items were written as they came up during the port and some may be stale; check each against the code before acting on it.

## Hand checks owed before release

These need a person at the PC (UAC prompts, Explorer, a real update). Some need a release build and a published 2.0 release.

- HAND CHECK before release: delete preview-build (rounds 3-6) registry backups on test machines.
- `--from-setup` de-elevation: done in code (`main.rs` `installed_copy_steps` calls `lifecycle::drop_admin_after_setup`); still needs the hand check after a real Setup-driven update (the copy Setup starts must reopen as the user). `oUpdates` is wired (batch 22).
- Hand checks (owed after merge): 18a right-click folder+drive; 18b restart from Tree and Advisor with ticks, Always Run decline, HKLM AdminSwitches; 22b VM: 1.0.16 all-users via Setup, per-user swap + recovery folder gone, Inno /CLOSEAPPLICATIONS vs hidden window, elevated hand-off.
- Batch 12 native Explorer hand check. Use disposable files in Tree View, File View and Search. Open the row menu with Menu and Shift+F10, then try direct Shift+right-click. Cancel once, then try Rename, Delete and a Properties change. Check the totals and Search after each read, including with a filter on. Exercise the administrator permission switch and a Cut followed by a late paste.
- Batch 15 Search rename hand check. Use disposable files and folders. Try F2, Enter, Escape and the mouse buttons in the dialog. Check the stem selection and retry after a name collision. Confirm the on-scan reread and other-drive Refresh, including a case-only rename.
- PR 66 native Recycle Bin hand check before release. Use disposable files and a second fixed NTFS drive on real Windows.
  - Select a file from the other drive's index in Search. Cancel the Recycle Bin confirmation and verify the file stays in place. Confirm on the next attempt and verify Explorer lists the right original location, name, and size. Check that Search drops the recycled file. Restore it in Explorer, verify its contents at the original path, and refresh Search to find it again.
  - On the test volume, try a disabled Recycle Bin, a bin with insufficient capacity, and a file held open without delete sharing. For each, verify Sprawl reports what it left alone and the source stays in place. Restore the volume's original Recycle Bin settings after the check.
  - Verify the refusals for external folders on the Recycle Bin route and for saved-scan rows. On removable media with verifiable file IDs, cancel the explicit permanent confirmation once before confirming on a disposable file. With fixed-drive and removable files selected together, verify the Recycle Bin action leaves the removable file alone.
- All-users install (PR 49): needs a RELEASE build and a 2.0 release (before 2.0 ships, the latest release is WinUI 1.0.16). From a per-user copy, Options > Restart as Administrator > Install for all users. Expect UAC, Setup installs to Program Files, new copy opens as the user and removes the per-user copy.
- Verify batch 17 in an elevated Windows VM with a disposable volume. Cover Stop and close with leftover scratch, cleanup of a verified private mount, and the notice after an interrupted virtual disk shrink.
- Batch 10 hand checks: walk the wizard on a fresh profile, then test an upgrade with `wizard_done=1`. Verify Explorer's verb after Finish, the all-users elevation prompt on the next launch, and the update check after Finish or Skip with automatic checks enabled. The tests use fixture settings and fake registry and update actions.
- MCP (batch 21): check a mixed-integrity session on Windows with one elevated Sprawl window and an unelevated Claude Code client. With the switch off, check the published scan and refuse a fresh read with Sprawl's rights. Enable and save the switch in Settings, retry without restarting, then turn it off again. Check that Setup hands the pipe to the replacement window, and that the original reclaims it if Setup fails.
- Advisor uninstall handoff (batch 23): on Windows, check that Installed apps opens and the clipboard contains the app name. On a Steam test account, verify that Steam opens its uninstall prompt and dismiss it. Use a harmless argument-recording executable to check Settings Browse, the default No button, and the HKLM switch in an elevated window.

## Wipe and shrink follow-ups

- PR 61 H2. Protect shrink-record publication against a different process replacing the validated file after its handle is released and before the replace-enabled rename. Cover both publication and retirement of an individual entry.
- PR 61 M1. Verify the durability of shrink-record publication across power loss. The staged file is flushed before rename. Establish what guarantees the published name survives, then test recovery on a disposable VM volume.
- PR 61 WinUI parity. Deliver private mount detach errors to the legacy wipe result when cleanup finishes after the worker has already returned.

## PR 67 Search rename follow-ups for 2.1

- Close the narrow race between the final folder-contents check and the rename. Windows can require releasing descendant handles before moving the folder, which leaves time for another process to change what moves with it.
- Review theoretical file-ID reuse. The recorded volume and file ID protect against ordinary replacement. A reused ID on the same volume could make a later item look like the one scanned.
- Reconcile overlapping Search indexes whose root paths differ in case. Keep exact item spellings on case-sensitive volumes while recognizing root aliases that name the same folder.

## Setup wizard follow-ups

- Batch 10 and 20 hand check: enable and disable an alert from the wizard's History step and verify the limited Windows task is registered and removed. The wizard uses the same scheduler as Settings.
- Batch 23: bring the wizard's `wizardAiProvider` and `aiWebLookup` choices into the reviewed provider editor. Wire provider discovery, requests, and model and credential setup through the reviewed provider and offline checks.
- Batch 23 hand check: Finish Setup with community downloads enabled, verify that the first eligible Advisor or Cleaners check honors the choice, and verify that Work offline prevents requests and new cleaners stay disabled until approved.

## Release checks (batch 24)

Done on `port/release-2.0` (batch 24). The requirements came from PR 45's body and its "Review round 1" comment; each was checked against 1.0.16's code (`crates/sprawl/src/update.rs` at `v1.0.16`, `sprawl-install`).

- [x] The port's program is `sprawl.exe` (`crates/sprawl-next`, `[[bin]] name = "sprawl"`); WinUI's is `sprawl-winui.exe`, still built and tested. `default-members` has both.
- [x] `sprawl-release build` builds `-p sprawl-next --bin sprawl`. The `MddBootstrapInitialize` check is replaced by `check::check_program`: the version block says `sprawl.exe`, `InternalName` `sprawl-next`, and the release version; no WinUI start-up in it.
- [x] Bootstrap DLL kept in the manifest, the assets and Setup, taken from `sdk\` and pinned to the file 1.0.16 shipped (SHA-256 `280275d5...`). Needed because `sprawl_install::FILES` names it: a per-user swap (1.0.16's or 2.0's) pins it before changing anything and records it in the recovery copy.
- [x] Lowercase SHA-256, `sprawl.exe` exactly, the `setup` entry and asset, manifest at most 1 MiB, `.sig` at most 4 KiB, files at most 512 MiB, version newer than 1.0.16 and equal to the tag: `check::accepted`, the last step of `build`.
- [x] 1.0.16's acceptance as a test: `crates/sprawl-release/src/accept_tests.rs` runs `verify`, `offer` (1.0.16's `check`), `fetch_setup`, `stage`, `preflight` and `swap_in` on a release the tool writes; `sprawl_install_is_1_0_16s_own_code` compares that crate with the `v1.0.16` tag. After a real build: `cargo test -p sprawl-release -- --ignored`.
- [x] Setup keeps `AppId=Sprawl` (`Sprawl_is1`), `CloseApplications=yes`, `{autopf}\Sprawl` and the `[Run]` entries (`setup_keeps_what_1_0_16_counts_on`); the App Runtime sentence is gone from its welcome page (Setup never installed it; nothing removes it).
- [x] Version 2.0.0; `newer("2.0.0", "1.0.16")`. CHANGELOG `## 2.0.0` section; README describes 2.0.
- [x] CI: `cargo test --workspace` and `clippy --workspace` already covered the port, WinUI and the release tool. Round 2 added two steps: fetching only the `v1.0.16` tag (for the drift tests) and a "Coverage note" that says in the run's summary what the elevated runner can't exercise.
- [x] Round 3 (PR 53 re-check): Back to Sprawl's own is a full Theme reset again (only Restore keeps the 2.1 options); a program-folders Save remakes the Advisor's report; WinUI's reference build still clears its own Setup downloads; `build` clears `dist\v<version>` first; only "not found" counts as gone; two cargo programs named `sprawl` are refused; `verify_release` checks hub.txt and notes.md; `publish` passes `--latest`; the acceptance tests name the step that refused.
- [x] Round 2 (PR 53 reviews): `publish` re-checks `dist` (`check::verify_release`); `build` works in `target\release-staging` and moves the release into `dist` only when every check passed; the program's path comes from cargo's JSON; `check_program` reads the PE header (x64); CI fetches the `v1.0.16` tag and notes what its elevated runner can't cover; WinUI (`sprawl-winui.exe`) never clears or swaps the port's folder; the port loads `programFolders`; Restore keeps the 2.1 Theme options.

Still needs hands:

- [ ] The hand checks above (18a, 18b, 22b on a VM, PR 49's all-users install).
- [x] The publish: Sprawl 2.0.0 was published on 2026-12-11 from `main` at `ab0a29a` (latest, not a draft or prerelease). All 28 `sprawl-release` tests, `--ignored` included, passed unelevated on that build first.
- [ ] A live update test once 2.0.0 is published: 1.0.16 for all users (Setup) and per user (swap, then `.sprawl-recovery` gone at the next start) to 2.0.0, and 2.0.0's own Check for Updates.
- [ ] README's screenshots (`docs/screenshots`) are of 1.0: take 2.0's.

## Performance reports on 2.0.0 (owner, 2026-12-11, to verify)

Measure 2.0.0 against 1.0.16 on the same scan before changing anything.

- [ ] The Advisor and Cleaners seem to take longer to finish. Measure each one's analysis time.
- [ ] While any task with a progress bar runs, or while deleting, the rest of the app feels sluggish. Measure frame times and input lag during a running job, and check whether that work holds the window's thread.
- [ ] Lists such as the Advisor's feel low-fps when scrolled. Measure the frame rate while scrolling a long list.

## Follow-ups and notes (mostly 2.1)

- Batch 23a hand check before release. Open AI settings in a 1.0.16 test profile with an Anthropic key and OpenAI-compatible keys on two ports. Verify each key is recognised, Test connection works with a test credential, and forgetting one host leaves the other alone. Automated tests inject credentials and transport.
- Batch 23b hand check before release. With a disposable Windows profile, check streaming replies, web consent and Stop on a hosted provider, plus the in-app Claude Code snapshot tools and the report-only fallback. Verify approved rules appear after a fresh check and the request log opens in Notepad. Automated tests use fixture replies and temporary data.
- Batch 23 follow-ups implemented. Advisor reuses the same root’s saved **Find more** result for up to 30 days and checks each claim against the new scan and current rules and Keeps. Replay uses local data and leaves the AI findings unticked. Completed replies to a finding or cleaner part appear in that item’s details.
- Advisor review’s **Scan again** is implemented. It closes the current review, clears its picks and confirmation, and rereads the displayed drive or folder. Choose items from the refreshed findings and open a new review to clean them. Uninstaller handoff still has the Windows hand checks above.
- PR 69 follow-up. Work offline or Stop can change in the narrow window between the final request gate and Windows starting the request. Review whether request startup and cancellation can be coordinated across that boundary.
- Batches 14–16 can call `Next::reread_after_mutation` in `crates/sprawl-next/src/mutation_reread.rs` after a mutation. Pass the original scan ID, scan branches with their original `RowPath` volume identities, every known affected area, and whether the scan coverage leaves an uncertain outcome. Pass an empty branch list for an operation on an other-place Search result. Capture `Page::search_selection` before an asynchronous check or prompt and use `Page::search_mutation_refusal` before preparing and committing the mutation. For scan-only routes use `Rereads::scan_refusal` along with the route's own scan identity check. The window owns both read rounds, filter publication, Search indexing, and scan replacement. A scan or overlapping drive Refresh that started before the final round can miss a delayed shell effect and remains stale. Saved or startup search indexes can be replaced for mutation purposes by scanning the folder. Mixed scan methods and standalone file rereads can make totals approximate. Explorer extensions and a later paste can affect paths outside the bounded branch.
- Batch 14 requires a fresh scan and reselection for rows from History. Snapshots lack the original volume and item IDs. Revisit saved-scan Delete if History starts retaining those IDs. Moving an external Search folder to the Recycle Bin is held because a new entry can arrive between an inventory and a folder rename.
- PR 57 follow-up. Real reread patches restore surviving Tree View and File View selections, expanded folders and scroll anchors. Repeated branch replacements still accumulate detached nodes in the scan's backing storage. Measure that growth and compact when warranted, preserving node references held by the index, treemap and asynchronous readers.
- Toolkit: on Apple Silicon a settled animated filled selector may not draw like the static one (342's old test). Find the differing pixels. (land/341-347 changed the test to compare within each path.)
- Sprawl 25: headless map tests bypass outer App callbacks/native routing; default page reads reduced-motion; CI runs WinUI tests that spawn cmd/children without CREATE_NO_WINDOW.
- Sprawl 26: dc: test reader reads real exclusions; fixture walks query backing volume; --seconds picker check.
- Sprawl 27 -> port: clean_flow.rs Spare literal needs plan_roots: None once port/base reaches port-advisor-page; port per-item clean::preview judges items alone.
- Sprawl 27 r5 -> port (when port/base reaches the port's shell): review_size/measured_now take bin_on; Cleanup::measure gone (measure_to); PrevItem.counted; port count producers (clean_flow.rs:134/335-343, cleaners_page.rs:1215) -> count_plan(bin_on).job(f).preview(...); promotion calls tick_promoted; hold_plain takes the part's files; wof::Done.refused.
- Sprawl 26: native InvokeCommand use of invoke_checked untested end to end. Junction redirect (D:\Work -> E:\Work) not taken: same file.
- Sprawl 27: flaky external_tool::stopped_nvm_fixture_waits_for_native_child_before_releasing_settings (~1/6 at base and head).
- Sprawl 24: 18 regclean tests write HKCU\Software\SprawlTest-*; move to in-memory KeyIo.
- Sprawl 26: date reads (dc:) should carry scan identity, unverifiable -> unknown; startup folder unknown identity dropped by inventory; route tests use test-side RowRun dispatcher.
- Sprawl 27 WinUI-only display (out of scope, WinUI deprecated): Advisor headline/subtotals, Tick enough, AI suggestion, Cleaners tab/app totals, Preview card sum, registry confirmation cached count.
- Sprawl 27 r8 follow-ups: WinUI finding row uses report-wide coverage (port rows need covered_by_ticked); item 8 caller-only second read escapes test.
- Sprawl 26 merge: Ctrl+E/Ctrl+P with no row under a Cleaners note sets page.said instead of self.refuse (old note stays); restore refuse at main.rs ~2567.
- Sprawl flaky: sprawl-advisor timing tests stopped_nvm_fixture_waits_for_native_child_before_releasing_settings and a_stalled_gui_permission_gate_releases_the_pipe_and_grants_no_late_access (2/7 runs).
- Sprawl footer: "1 items searched" plural (seen in batch 4 pictures; base code). Fixed in PR 52 (`format::plural`).
- Sprawl 24 follow-ups (r6 reviews): Cleaners note covers close-cancel reason (cleaners_page.rs:1604); round-5 records lack part + record-only backups not in retention (regclean.rs:1302,1514); test dispatching Msg::Prepared via host; stray Shortcuts-journal holds with no reason named.
- Sprawl port footer still says "Preview of the port: the map, Advisor and Cleaners come next" and Settings "Show treemap: not available here" though the map is in (seen in batch 1 pictures).
- Sprawl flaky?: sprawl-advisor history::concurrent_same_second_saves_keep_every_snapshot hit "Local metadata is busy" under load (27 r11 run), 3/3 alone.
- Sprawl PR 29 follow-up: Show in Explorer groups windows by parent spelling (D:\Work + D:\WORK\one.txt -> two windows); cross-volume alias first in pick order refuses a valid file.
- Sprawl PR 30 follow-up: last-tab across two windows: a Settings draft (staged.set sees lastTab in its opening snapshot) or the Search-scope edit can acknowledge a tab revision it never wrote; stage lastTab explicitly in draft, batch and Search-scope writes (main.rs:769, 828, 674; settings.rs:447).
- Sprawl 27 follow-ups (r12 reviews): live check sorts picked roots by tail rule only (clean.rs:440,469) - use root decision on root iteration (owner may want it); changed scan-warned vault inside a waived Keep folder not named as changed (clean.rs:446); test a link at a side-file name; check Keep list lacks unnamed/named_more (wording); Cleaners Preview card lacks Preview::sides; Preview uses path_hit vs run root_protected; side file appearing after confirmation not named.
- Sprawl 24 follow-ups (r9 reviews): WinUI foot taller than window pushes rows on AdvMsg (send Put back words to FootLeft/row, cap foot in ScrollViewer); WinUI AdvRun opens review_one under a shown result (close result when a review opens); bar_under_result call site untested; GetMessageTime non-advancing could refuse Put back forever (bound the went-back rule); registry_said grows unbounded; stale clipboard note above rows.
- Sprawl 31 follow-ups (r2 Opus review): network drive cards refuse (no identity; PR 28 scan_stamp should fix); network roots dedup by exact spelling only (local.rs:82-90); Welcome reloads on every inventory even hidden (main.rs:1232, wakes HDDs); recent folders on removable drives dropped; mapped rows in combined scan refuse Open; same folder twice -> one-child [Multiple]; compact header "Drives: -" for combined; Previous/More buttons not pictured.
- Sprawl batch 7 (Clear History): a save in flight can publish after History is turned off or cleared; store should re-check enabled under .save.lock.
- Sprawl 28: Ctrl+C check-before-OpenClipboard order held by review only (no test pins it vs GlobalAlloc).
- Sprawl tests: sprawl-next tests write to the real profile when APPDATA/LOCALAPPDATA are not overridden (empty "(stopped)" Cleanup logs in %LOCALAPPDATA%\Sprawl\Cleanup logs at 03:38 and 07:10 on 2026-12-11; same root as the 3 "privacy on" failures). Fix: test harness sets both to a temp folder once (e.g. a shared test init), so a builder forgetting cannot touch the profile.
- Sprawl flaky?: sprawl-next history_walk::history_sequence_walk failed once in a full parallel run (history_walk.rs:192), passed alone (81 s) - PR 32 r2.
- Sprawl test isolation note: three sprawl-advisor never-list tests (builtin_parts_are_outside_the_never_list, hand_edited_packs_are_checked_at_load, packs_imports_and_models_cannot_make_privacy_parts_or_carve_outs) fail when LOCALAPPDATA is under Temp (never-list matches ?:\Users\*\AppData\Local); a default temp profile for tests must use a fake Users\x\AppData\Local path under temp.
- GLM H1 hand check: with disposable WSL and Docker images on an elevated Windows test machine, verify that Mount-DiskImage and diskpart accept Sprawl's no-delete-share image handle through shutdown, compact and detach. A Windows sharing refusal leaves the image alone.
- GLM M6 hand check: on a disposable ReFS volume, verify rename and compression behavior for entries whose directory listing cannot supply an ID to the current scan format. The synthetic regression covers different high halves with identical low halves.
- Sprawl 24: Advisor and Cleaners pages' own "Show in Explorer" for a finding is a plain /select, launch with no drive re-check (read-only).
- Sprawl flaky?: sprawl-advisor mcp::tests::a_stalled_gui_permission_gate_releases_the_pipe_and_grants_no_late_access Timeout at mcp.rs:1161 on CI (PR 31 run 48714722805, code untouched by 31).
- Sprawl: F1 card lacks a row for Search Ctrl+C (copy results as files): PR 28 base-merge report claimed Action::CopyFiles in table_keys.rs but it is handled only in search_key (KeyName::Char(c)); add it to the single list (fix in the post-24 follow-up PR).
- Sprawl CI: run 48713364258 (PR 32) had 5 sprawl-advisor external-tool tests time out on a slow runner (1573 s run); the limit is monotonic (tool_job.rs Instant), but the message rounds a short test limit up to "1 hours" (clean.rs finish_tool) - say the real limit when under an hour; consider longer test limits for CI.
- PR 34 (24 follow-ups): Put back message cap drops the oldest line regardless of part; keep one line per part (replace that part's earlier line).
- WinUI Put back: a press queued behind a UI stall of 10 s or more is not held (PUT_BACK_LATE bound); accepted.
- PR 34: a multi-line Uncompress error is split at its last line in the box/footer (advisor_page.rs stay-open path); cosmetic.
- PR 34: the Cleaners box under a result grows by one line per distinct alternating refusal until a press; skip any line it already holds.
- Rings centre label cuts the root path (e.g. "C:\Use") with no ellipsis, touching the inner ring at 1.5x (pre-existing, seen in PR 35 pictures).
- Activity pill at 900 px: spinner only, no tooltip (port has no tooltips); faint spinner still frame in light 1x.
- Clear History leaves last.txt: covered_by_recent then skips saving a subfolder scan within a day of a cleared drive scan (pre-existing, from PR 37 review).
- Flaky CI test: sprawl-advisor mcp::tests::a_stalled_gui_permission_gate_releases_the_pipe_and_grants_no_late_access waits 2 s for `ready` (mcp.rs:1161); timed out on a slow runner (PR 35 CI 48726577643). Widen it.
- 2.1: a running manual Delete does not show in the activity pill (1.0.16 did not list it either).
- Settings paging rows (Keep list, backups, program folders, drives): "Next" is put at the right edge through `.dropdown_label("")` with no menu, a side effect of the toolkit's Controls layout (PR 37). A test pins the line-up. 2.1: a real `RowControls` right-edge option in the toolkit, and Previous as a right-edge button too.
- PR 52 (2.0 blockers), for 2.1:
  - The Tree View and File View inline rename editor can have its own PR if the owner still wants it.
  - Extend Restore preference defaults to Search's column switches when they are wired. The configured uninstaller and eligible elevated handoff permission now reset through Settings.
  - Settings > Search's column switches are left out of 2.0 (`settings_data::left_out`): bring them back over the results table's own columns (`page::TABLE_KEY`), not 1.0.16's `searchColsHidden`.
  - The cleanup receipt log's lines have no singular ("freed 1 bytes, 1 files", "left 1 items ...": `cleanup_logic.rs` ~3164-3215). Use `format::plural`.
  - `commands_logic::paths_copied_note` is used nowhere: remove it.
- 2.1, PR 65 (low). In `sprawl-advisor/src/overwrite.rs`, the final `same_streams` inventory compares names and count. A replacement under the same stream name between that check and `mark_posix_delete` can escape detection. Verify stream identity through deletion and leave the file alone if continuity cannot be established.
- 2.1, PR 65 test gaps.
  - Exercise a real concurrent writer between the checked handle closing and the data handle being released.
  - Exercise replacement of an NTFS alternate data stream under the same name.
  - Exercise WinUI native close, Escape and explicit overwrite report acknowledgment in one integration test.
  - Deliver a delayed WinUI close-confirmation callback after another operation starts.
  - Measure reconciliation of a large batch of siblings.
- 2.1, PR 64 (low). `remove_single_keys` in `sprawl-advisor/src/config.rs` (~509–525) can repeat a successful legacy credential delete on retry after a partial failure. Keep track of which deletion succeeded so the retry only attempts the remaining work.
- PR 53 (batch 24) reviews, for 2.1:
  - The full review of the whole port, moved to 2.1 by the owner.
    - **Elevated Setup timeout.** Inherited from 1.0.16. After `SETUP_WAIT` (30 minutes), `close_when_ended` drops the `HeldSetup` file and folder hold even if elevated Setup is still running. The updater treats that timeout as completion and exits. Consider keeping the hold until the Setup process exits or staging Setup in a folder the launching user cannot write to. [Setup wait](../../crates/sprawl-shell/src/update_apply.rs#L489) · [Updater result handling](../../crates/sprawl-next/src/update_steps.rs#L431)
    - **Alert task removal under another administrator account.** The uninstaller gets the SID from `whoami` and removes the task for the account running uninstall. Uninstalling with another administrator's credentials leaves the original user's `Sprawl low-space check <SID>` task behind. [Uninstaller task cleanup](../../installer/sprawl.iss#L130) · [Alert task registration](../../crates/sprawl-next/src/alert_task.rs#L138)
  - Check that the files inside Setup (its embedded payload) are the same bytes as the standalone `sprawl.exe` and DLL the manifest lists (`sprawl-release build` hashes the standalone copies only).
  - A per-user copy that has `sprawl.exe` but no bootstrap DLL stops the other Sprawl windows before `recovery::prepare` finds the DLL missing and refuses: check the folder first.
  - The VC++ runtime: the port is built without `crt-static`; check on the clean-VM hand check that it starts without the redistributable, or link it statically.
  - `tools/fetch-pkg.ps1` reuses an extracted package folder that is already there, even a damaged one: check it (or its hash) before reusing.
  - The 14 Theme options are live. Restore preference defaults resets them on Save, per the owner's decision on 2026-12-12.
- PR 53 round 3, for 2.1 (release tool):
  - A private publication snapshot: copy `dist\v<version>` somewhere only the tool writes, check that copy, and upload from it, so the uploaded bytes are the checked bytes even if `dist` changes during `publish`.
  - A lock on `build` and `publish`, and a staging folder unique to each build (`target\release-staging\v<version>` is shared by two runs at once).
  - A release receipt tying the commit to the manifest's digest (today `commit.txt` holds the commit alone).
  - `check_program`: parse the PE resource directory and import table properly, instead of searching the bytes for the version strings and `MddBootstrapInitialize`.
  - Tests: give the clean-up log its own folder in tests (a seam over `cleanup_logic`'s log directory), so no test can write or prune the real `%LOCALAPPDATA%\Sprawl\Cleanup logs`.
- Batch 20 release verification. In a disposable Windows account, upgrade a 1.0.16 install that already has alerts enabled and verify that its existing task still launches `sprawl.exe --check`. Verify click, dismissal and timeout of the Windows notification, then turn off both alerts and confirm the task is removed. Automated tests inject task registration and notification display.
- Batch 23 rule approvals. Wire the separate management of imported and approved rule definitions, including forgetting them. The community catalogue uses its existing per-definition enablement and its own pack switches.
- PR 76 review (ChatGPT Pro, low): tick keys are now case-exact, so a lowercased key carried across an administrator restart by an older build no longer matches. It fails safe and selects nothing, but there is no notice that the selection could not be restored. Report unmatched carried keys, and never migrate one when case-only siblings exist. Also: the volume stamp is serial plus DOS device mapping, not a GUID (cloned volumes); ReFS ids with a nonzero upper half are refused by WOF and rename checks.
- VM hand checks 2026-12-12/13 (main a1a3655d build), small items for 2.1:
  - Swapped-stick refusal ("The drive U:\ has changed") comes only after Yes on the confirmation; refuse before asking.
  - Free-space wipe Stop: "temporary files left" text shows even when EFSTMPWP holds 0 MB.
  - Unsigned local builds show "unknown publisher" in UAC (expected; release is signed).
  - Recycle Bin off refusal reads "turned off on T:; left as it is": stray ";".
  - ReFS rename refusal says "Scan its folder before renaming it", but rescanning can't help when the file ID has a nonzero upper half; say it can't be renamed safely on this drive.
  - MCP: elevated window's scan_report says "couldn't be read (no administrator rights)"; with the switch off, a refused scan_path says "isn't a plain local folder ... Access is denied" instead of naming the missing rights.
  - Settings clipping (feedback: no clipped rows): Scanning > Administrator permissions intro "...ask Sp..." and MCP subtitle "...only an a..."; Cleaning > Idle applications labels "(da...", "unused...", "for (...".
  - Options menu offers "Restart as Administrator" in an already elevated window.
  - Sprawl's own row menu stays open behind the Windows menu while that is open.
