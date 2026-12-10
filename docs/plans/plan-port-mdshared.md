# Plan: port Sprawl to mdshared-ui, tier 1 with the redesigned pages (2026-12-09)

Written by Fable from the user's decisions of 2026-12-09. **Nothing starts until the user says go.**
The research behind it is the report "Sprawl Port Tiers"
(<https://claude.ai/artifact/WgZeBQa5n1Gjw4zW5nptBR>, source in
`docs/mockups/port-mdshared-2026-12-09/`). Its mockups are the target: screen `t1` for the
window, `adv-new` for the Advisor, `cl-new` for Cleaners, `set-new` for Settings.

All days and weeks below are my estimates for one builder with a review, not measurements.

## What was decided

| Question | Decision (user, 2026-12-09) |
| --- | --- |
| Which tier | **Tier 1, near 1:1.** Today's window, all 20 map views, all 21 Theme options. The 3D map is drawn by Direct3D as now and each frame is copied back for the toolkit to paint. |
| Pages | **The redesigned Advisor, Cleaners and Settings** replace today's pages. |
| Settings form | **Form A everywhere**: a full page, every group of a section a card, the Theme page included. |
| Where the redesigns are built | **Only in the port.** Today's WinUI Sprawl keeps its pages. |
| First step | **The toolkit jobs, with no spike**, and only after the user's go. |

Not in this plan: screen-reader work (job 8, put off by the user), tiers 2 to 4, and any change
to a cleaning rule or safety check.

## Needed before the go

1. **Where the toolkit is worked on.** No clone of `Kaan88/markdown-shared-rs` is in
   `Documents\Craft Anything`. The builders need a clone the user is happy to have branches and
   worktrees in. The copy used for the research is a temporary one in a scratch folder.
2. **The mockup folder and this plan committed**, so builders on their own branches can read
   them. Both are uncommitted today.
3. **The toolchain.** The toolkit is edition 2024 and its CI builds with Rust 1.99.1. Check that
   this PC's toolchain is that or later before Part 2.

## Rules for every part

- **Who does the work (user, 2026-12-09, for this port):** at most two Fable agents at medium
  effort and two GPT Sol agents at high effort at a time, picked by the coordinating session as it
  sees fit. That session coordinates and gives each change a light review before it merges. One
  full review comes last, in Part 5. This replaces the usual "one Claude builder, Fable review per
  change" for the port only.
- Each change is one agent on its own branch in a worktree, with a brief that stands alone:
  files, functions, the mockup state to match, done-when, the test commands and the traps.
  Fable agents take what is tricky or can do damage (jobs 1, 2 and 6, the map, everything that
  deletes); GPT Sol agents take what is clear and well specified (jobs 3, 4, 5, 7 and 9, the
  library split, screens with an exact mockup). No workflows.
- Remove a worktree when its branch is merged. Never set a cargo target folder. Never run
  `cargo fmt`. Commit, push and release only on the user's word.
- Toolkit changes follow the toolkit's own rules (`AGENTS.md`, `docs/NEW-MODULE.md`): additive,
  off by default, an entry in `docs/CHANGES.md`, a picture test in light and dark. Each job is one
  pull request there. Sprawl pins one commit of the toolkit's `main` for every `mdshared-*` crate
  and moves the pin on purpose (`docs/PORTING.md`, "Staying current").
- No shortcuts: a look is built the way the mockup shows it, and a visible flaw at review is a
  reject. Every screen is checked in dark and light, at scale 1 and 1.5, with nothing clipped and
  no scrollbar in Settings.
- Never drive the user's desktop. Screens are drawn into a bitmap and written as pictures; checks
  that need a person go on the hand-check list in Part 5.
- Anything that can delete, rename or shrink gets a standalone entry in
  `.claude/fable-review-queue.md` when it merges (commit, files, functions, what to check). The
  full review at the end works through that list first, and **nothing is released before it has**.
  Below, "goes through the safety gate" means this.

## The order, in one table

| Part | What | Where | Size |
| --- | --- | --- | --- |
| 1 | Toolkit jobs 1 to 7 and 9 | `markdown-shared-rs` | 20–26 days |
| 2 | Split Sprawl's code that doesn't touch WinUI into a library; start the new front end | Sprawl | about 1.5 weeks |
| 3 | Screens that stay as they are: window, tables, map, Search | Sprawl | 5–6.5 weeks |
| 4 | The redesigned pages: Settings, Cleaners, Advisor with the clean-up flow | Sprawl | 4.5–5.5 weeks |
| 5 | The rest, the comparison with 1.0.x and the release | Sprawl | 1.5–2 weeks |

Parts 1 and 2 don't depend on each other and run side by side: one pair of agents in the toolkit,
one pair in Sprawl. Part 3 needs job 1 for the
map and jobs 2 to 4 for the window; Part 4 needs job 9; job 6 can trail, because a look that is
not built yet only leaves its Theme option fixed for the time being.

## Part 1: the toolkit jobs

Job 1 goes first. There is no spike, so it is the first point where the plan's riskiest number
gets measured.

| Order | Job | Size | Done when |
| --- | --- | --- | --- |
| 1 | **Job 1: a picture that changes every frame.** Show a caller's BGRA frame each tick with no rescale and no second copy, repainting only its own area (roadmap CA11). | 3–4 days | An example app shows a 2560 × 1000 frame that changes every tick; the time per frame and the CPU use are written into the pull request, at 1440p and 4K. |
| 2 | **Job 3: underline look for `segments`**, with the sliding line and count pills. | 1 day | Picture test matches `t1`'s tab row, light and dark. |
| 3 | **Job 4: an icon face** for Segoe Fluent Icons in the text engine. The drawn glyphs stay for Linux. | 1 day | Sprawl's 45 icons draw at 12, 16 and 20 px. |
| 4 | **Job 7: three rows on the window loop** (roadmap W12 to W14): a moved event, one call that cancels held presses, the dark title bar following a settings change. | 1–2 days | Each has a test or an example that shows it. |
| 5 | **Job 2: a menu bar inside the window.** Alt lights it, access keys, arrow keys, and the open menu follows the pointer along the bar. Start from `menu` and `submenu`; the stale branch `feat/classic-widgets` is a reference, not a base. | 3–4 days | Keyboard-only use of File, Options and Help with a cascade works in an example; picture test matches `t1:menu`. |
| 6 | **Job 5: a column chooser** for `table`: hide and reorder from the heading (roadmap L4). | 2–3 days | A right-click on a heading hides and shows a column, and the choice is remembered. |
| 7 | **Job 9: two columns of cards** for `settings::Form::inline`. | 1 day | A form with six groups lays out as in `set-new:cleaning`. |
| 8 | **Job 6: the looks behind the Theme page**, as nine separate changes: press feedback (4 kinds), control shapes (3), chip shapes (3), tick boxes (2), bars (3), selection (3), finish, small text, text size. Each is a parameter on a control's drawing, off by default. | 8–10 days | For each: a picture test of every kind in light and dark, compared with `docs/mockups/polish-2026-11-21/`. |

**A point where the user looks: after job 1.** If copying the frame costs too much at 4K, the
fallback is tier 2's child window, which is on the toolkit's main already. That choice is the
user's; the plan stops there and reports the numbers.

## Part 2: make room in Sprawl

The old application keeps shipping 1.0.x fixes while the new one is built. So the new front end
is a second crate in the same workspace, on `main`, and both use the same non-UI code.

1. **Library `crates/sprawl-shell`** (a working name). Move into it what the WinUI front end and
   the new one both need. A first search found no XAML and no bindings use in `win32.rs`,
   `watch.rs`, `format.rs`, `admin.rs`, `shellmenu.rs`, `coverage.rs`, `settings.rs`, `prefs.rs`,
   `bridge.rs`, `alert.rs`, `update.rs`, `gpu.rs`, `scene.rs`, `galaxy.rs`, `models.rs`,
   `search_query.rs`, `search_rename.rs` and `search_delete.rs`; the builder checks each one.
   No behaviour changes. Done when the full test suite passes and screenshot runs of 1.0.x
   before and after are identical.
2. **Pull the logic out of the mixed files**, where state and rules sit beside XAML strings:
   `cleanup.rs` (3,112 lines), `advisor.rs` (4,710), `cleaners.rs` (2,215), `tables.rs` (2,382),
   `commands.rs` (2,310), `search*.rs`, `wizard.rs` (2,342), `history.rs`, `wiping.rs`. Code is
   moved with its tests, not rewritten. **The part of `cleanup.rs` that turns ticks into what is
   deleted goes through the safety gate.**
3. **Crate `crates/sprawl-next`**: the toolkit's `app_skeleton` with Sprawl's title, size and app
   id, the toolkit pinned by commit, kept out of `default-members` until Part 5. It gets a
   `--screenshot <out.png> <folder>` run that draws into a bitmap with the same steps as today's
   `SPRAWL_SWITCH`, so every later part can be checked without a window.
4. **The look**: `tokens.rs` and `look.rs` become the toolkit's tokens and appearance, with
   Sprawl's Ink surfaces in dark and light. Done when a sample card matches the Theme page's
   preview in both.

## Part 3: the screens that stay as they are

Each step ends with pictures beside 1.0.16's, dark and light.

1. **Window** (1.5 weeks): title row, menu bar with every command and shortcut from `commands.rs`
   and `menu.rs`, the three header cards, the tab row, the filter box, the footer, the row menu
   with "Windows menu..." through `shellmenu.rs`.
2. **Tree View and File View** (1–1.5 weeks): `outline` and `table` over Sprawl's own model, the
   percent cell, the types table, picking several rows, rename in place, the column chooser.
3. **The first measurement.** With steps 1 and 2 on a real scan of 1.2 million files, measure
   against 1.0.16: time to the first painted frame, scrolling the tree, resizing the window.
   First launch and time to paint come first; the numbers go to the user before more is built.
4. **Map** (1.5–2 weeks): `gpu.rs` draws offscreen and the frame is handed to job 1's picture;
   the map bar; all 20 views; the legend, folder names, tooltip, scan panel and History panel
   drawn by the toolkit over the frame. Measure the map during a scan, which is when it changes
   most.
5. **Search** (1–1.5 weeks): the box shows at once, the chip row, results with picks, delete and
   rename from results. Delete and rename go through the safety gate.

## Part 4: the redesigned pages

The mockups are the specification, state by state. Texts about risk, the groups of the review and
the red button's wording are today's and don't change.

1. **Settings, form A** (1.5 weeks): a page of the window with the nine sections in a rail, the
   open section's groups under it, every group a card in two columns, Find a setting, Save and
   Cancel kept (Sprawl holds a draft; the toolkit's form applies at once), lists that act at once
   say so. The Theme page with its preview, presets as pictures and all 21 options. The welcome
   wizard. Done when all nine sections fit at 1360 × 860 with no scrollbar, and the smallest
   window Sprawl allows still shows every setting.
2. **Cleaners** (1 week, wiping included): summary bar, rail of kinds, the outline of
   applications and parts, the details pane, privacy cleaners and the sources of cleaners as rail
   entries, the shared bar.
3. **Advisor and the clean-up flow** (2–3 weeks): summary, rail, list with group tick boxes, the
   pane with Details and Ask the AI, the bar with its three steps, the review as a sheet, the
   running and result states. **Everything from the review sheet to the result goes through the
   safety gate**, and the outside review sees the clean-up dialogs again.
   From the reviews of pull request 14: `plan_run` checks no consent, so the new glue must keep
   `cleanup_start`'s gates in their order (own-files and privacy consent, elevated-tool admin
   check, Keep refresh) before it plans, or take consent into `plan_run`; and `Cleanup`'s
   `running`, `done` and `measured` are still public fields, to be put behind setters then.

## Part 5: the rest, the comparison and the release

1. **The rest** (0.5–1 week): the dialogs, the update bar, About, low-space and growth alerts,
   files on the clipboard, the MCP bridge, running as administrator and the relaunch.
2. **The full review**: everything since the port began, the review queue first, then the rest
   by part. Its findings are fixed by the agent that wrote the code, or a fresh one with the
   same brief.
3. **Side by side** (1 week with the test runs): every screen of the new application beside
   1.0.x, dark and light, scale 1 and 1.5, looked at by the user. The speed numbers from Part 3
   again on the finished application.
4. **Hand checks**, by a person: a real clean-up on a fixture, the VM free-space wipe, a live
   shrink, the Delete dialogs, a normal start with "Always run as administrator", an update from
   1.0.x to the new version.
5. **Release as 2.0.0**: the installer no longer installs the Windows App Runtime, the WinUI
   crate, `bindings.rs` and `crates/bindgen` are removed, `sprawl-next` becomes `sprawl`, the
   CHANGELOG says what changed for the user.

## Risks

- **No spike.** The frame copy at 4K and CPU drawing of a million-row window are first measured
  in Part 1 job 1 and Part 3 step 3. Both are early, and both stop for the user's look.
- **A toolkit that moves about a hundred commits a day.** The pin protects Sprawl; each move of
  the pin is its own change with the checks run again.
- **Two front ends for three to four months.** Every 1.0.x fix to a mixed file has to land in the
  shared library too, which is the reason Part 2 comes before any screen.
- **The size of the rewrite.** About 30,000 lines of new UI code. The scanner and the rules don't
  change, but the clean-up flow is new code around them.
- **Screen readers.** WinUI's controls are tested with Narrator; the toolkit's are not, and that
  work is put off.
