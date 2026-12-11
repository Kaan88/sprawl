<p align="center">
  <img src="assets/sprawl-256.png" width="128" height="128" alt="Sprawl logo">
</p>

<h1 align="center">Sprawl</h1>

<p align="center">
  See what fills your disk, then clear it safely.<br>
  A disk space analyser, cleaner and file search for Windows, in Rust.
</p>

<p align="center">
  <a href="https://github.com/Kaan88/sprawl/releases/latest">Download</a> ·
  <a href="CHANGELOG.md">What's new</a> ·
  <a href="#building">Build it</a>
</p>

![Sprawl: the tree, the file types and the treemap of a scan](docs/screenshots/sprawl.png)

## What it does

**Explore.** Scan a drive or a folder and see where the space went: a sortable tree, the biggest
files, a table of file types, and a treemap you can zoom into (with City and Galaxy views).
As administrator Sprawl reads the NTFS file table directly, which takes seconds for a whole
drive; otherwise it walks the folders on every core. Folders you skip (Settings > Scanning) are
left out either way. Network drives and shares can be scanned too, read only: nothing on them
is ever cleaned.

**Advisor.** What can go, and why. Each finding has a risk, what it costs to get back, and
the evidence behind it: caches, build outputs of idle projects, folders left behind by removed
applications, old installers. On a drive of games or media it lists the big things nothing has
changed in for a year, as information. Nothing is ticked for you, and you review before anything
is removed.

![The Advisor](docs/screenshots/advisor.png)

**Cleaners.** Each application with the parts it keeps that can go (caches, logs, crash dumps),
in the manner of BleachBit. The tab reads only the folders the cleaners look at, so it works
without a scan. Preview counts what the ticked parts would remove now, without removing
anything; Review lists the items before a clean-up starts. Privacy cleaners (browser cookies and
history, per profile) are off until you switch them on, and need their own consent in the review
("I understand what each of these removes"); with it, they can run in the same clean-up as the
space cleaners.

![The Cleaners tab](docs/screenshots/cleaners.png)

**Search.** File names in the scan and, when you switch them on, your other drives. Filters
under the box write the query for you; the query language covers extensions, sizes, dates,
paths and regular expressions (`ext:iso size:>1gb dm:lastmonth`). Saved and recent searches.

![Search](docs/screenshots/search.png)

**Optional AI (Sprawl 1.0; returns in 2.1, with MCP).** Off by default. With Claude, Claude
Code or an OpenAI-compatible server (a local model works), it names folders the rules don't
know and suggests what to tick. It never deletes, never ticks, and what it adds is checked
against the scan like any other finding.

## How it keeps a clean-up safe

- A never-list protects Windows, program installations, profiles, mail stores, password
  managers, messengers and browser profiles. The Advisor's and Cleaners' clean-ups never delete
  them or a folder that holds them.
- In those clean-ups every item is checked when it is found and again just before it goes.
  Anything created or changed since the scan, and anything you chose to keep, is left alone.
- A Delete you pick by hand (in the Tree, File View, Search or the map) is yours to decide.
  Sprawl first checks what is in there now; the question names what changed since the scan,
  what is on your Keep list and what Sprawl protects by name, and a yes deletes those too.
  Files another program has open, Windows' own folders and the other protected places stay.
- Links are removed as links: what they point to is not touched.
- Your own files go to the Recycle Bin (a setting, on by default). Caches are deleted, since in
  the bin they would free nothing.
- A part whose application must be closed is held back while it is open, and the result says
  which program to close.
- Sprawl is not an uninstaller: the Advisor names applications you might uninstall and leaves
  that to you. Handing one to Windows' Installed apps, to Steam or to a program you choose
  ([how it works](docs/uninstaller-handoff.md)) returns in Sprawl 2.1.
- Known limitations and open questions are listed in [the status page](docs/plans/status.md).
- The AI and community cleaner downloads aren't in 2.0; they return in 2.1, off until you turn
  them on. The daily update check is on by default: it asks GitHub for the latest release's
  details and, when there is a newer version, fetches its signed file list and signature.
  Nothing to install is downloaded until you press Update. Turn it off in Settings > AI and
  connections > Offline and downloads, or stop it with "Work offline".

## Install

Download `Sprawl-Setup-<version>.exe` from the
[latest release](https://github.com/Kaan88/sprawl/releases/latest) and run it. It installs for
all users of the PC, in `Program Files\Sprawl`, with a Start menu entry and an entry in
Settings > Apps for uninstalling; Windows asks for administrator rights. Sprawl 2.0 doesn't need
the Windows App Runtime that 1.0 used. Setup doesn't remove it, since other programs may use it.

Sprawl looks for a new version when it starts (and once a day while open) and asks before
updating (Help > Check for Updates; Help > Check for Updates Automatically, or Settings > AI and
connections > Offline and downloads, turns the automatic check off). Updates
are signed: a copy only takes a release whose file list carries Sprawl's Ed25519 signature, and
only files that match it. A copy in Program Files updates by running the release's Setup,
checked against that list first; Windows asks for administrator rights. A Sprawl running as
administrator hands the update to a copy of itself started without them.

A copy outside Program Files (Sprawl 1.0.4 and before installed per user) updates itself without
administrator rights. It needs `Microsoft.WindowsAppRuntime.Bootstrap.dll` beside `sprawl.exe`:
2.0 doesn't load it, but the update keeps it with the program, so a `sprawl.exe` copied out on
its own can't update itself. Before replacing files, it closes other Sprawl processes from this
exact installation under your Windows account, and keeps the complete previous program in a
`.sprawl-recovery` folder inside the installation's folder. If such an update is interrupted,
open `sprawl.exe` inside that folder, then reinstall with Sprawl Setup. The recovery copy is
removed once a matching, complete version starts; unknown files in that folder are kept.

## Building

Requirements: Rust (MSVC toolchain) and Visual Studio Build Tools with the Windows SDK (its
`rc.exe` gives the program its icon and version). The first build fetches the
[mdshared-ui](https://github.com/Kaan88/markdown-shared-rs) toolkit the window is built on.

```powershell
cargo build --release -p sprawl-next   # the app: target\release\sprawl.exe
.\target\release\sprawl.exe [folder]
```

`tools\setup.ps1` fetches the Windows App SDK 1.8 packages into `sdk\`. The app doesn't need
them; the 1.0 front end (`crates/sprawl`) builds against them, and a release ships their
bootstrap DLL (see Releasing). Plain `cargo build` builds both front ends.

Tests (what CI runs). First, a warning: they delete nothing outside temporary folders, call no
AI provider and download nothing, but some still touch your account. Unless `APPDATA` and
`LOCALAPPDATA` point at a scratch folder, some read your real settings and write clean-up logs
into your real `%LOCALAPPDATA%\Sprawl\Cleanup logs`, which keeps only its newest 50, so they
can push your own older logs out; the registry-cleaning tests create and remove keys under
`HKCU\Software\SprawlTest-*`. Point both variables at a scratch folder first:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\setup.ps1   # once
cargo test --workspace
```

`sprawl.exe --screenshot out.png [folder]` draws the window into a picture, with no window on
screen, and exits: handy for checking the look without clicking around (the other options are
at the top of `crates/sprawl-next/src/main.rs`).

## Layout

```
crates/
  sprawl-core/      no UI: scanning (MFT and folder walk), the tree, file-type stats, the treemap
                    layout, the filter, the search index and query language (query.rs, compact.rs)
  sprawl-advisor/   no UI: what can go and how it goes
    rules.rs, rules/builtin.toml   the built-in rules and cleaners
    cleaners.rs, chromium.rs, leftovers.rs, projects.rs, stale.rs, facts.rs   what is found, and what it belongs to
    safety.rs       the never-list and the checks every finding passes
    clean.rs, recycle.rs, privacy.rs, regclean.rs   the clean-up itself: delete, Recycle Bin, privacy file sets, registry parts
    memory.rs, community.rs        your choices, your own and downloaded cleaner definitions
    history.rs, growth.rs, snapshot.rs   scan history
    llm/, mcp.rs    the optional AI: providers, its tools, the MCP server (back in 2.1)
  sprawl-shell/     no window: what both front ends share. Settings and preferences, Search's
                    queries and places, the Advisor's and Cleaners' logic, the clean-up flow,
                    manual Delete, updates (update_logic.rs, update_apply.rs), the Explorer menu,
                    running as administrator, 1.0's command line (legacy_args.rs)
  sprawl-map/       the map with no window: the Direct3D 11 renderer, the treemap, City, Galaxy
                    and the other views
  sprawl-next/      the app since 2.0, on the mdshared-ui toolkit; builds sprawl.exe
    main.rs, page.rs, menus.rs, rowmenu.rs   start-up and the command line, the window, its menus
    tree_view.rs, file_view.rs, search_ui.rs, map.rs, map_host.rs   the views, Search, the map
    advisor_page.rs, cleaners_page.rs, clean_flow.rs   the Advisor and Cleaners tabs, the review and the run
    settings_page.rs, settings_rows.rs, settings_data.rs   Settings
    deleting.rs, updates.rs, update_steps.rs   manual Delete; looking for and applying updates
  sprawl/           the 1.0 WinUI 3 app: no longer released, kept building and tested as the
                    reference for how things behaved; builds sprawl-winui.exe
    bindings.rs     generated WinUI projection: do not edit by hand
  sprawl-install/   signed release manifest, swapping an update in, the Apps entry
  sprawl-release/   builds, checks, signs and publishes a release
  bindgen/          regenerates the 1.0 app's bindings.rs from the SDK metadata
tools/              setup.ps1 (fetch the SDK packages), probe.ps1 (check the build environment)
installer/          the Inno Setup script
docs/               plans, audits, the uninstaller hand-off, screenshots
```

## Releasing

1. Once per machine: `tools\setup.ps1` (the bootstrap DLL every release ships comes from
   `sdk\`), Inno Setup 6, and the signing key (below).
2. Raise `version` in `Cargo.toml` (`[workspace.package]`) and add a `## <version> — <date>`
   section to `CHANGELOG.md`; its first line is the one-line note Hub shows. Commit and push:
   `build` and `publish` both want a clean tree.
3. Build the release tool on its own and run its tests, then let it build, check the result,
   and publish, from a shell without administrator rights:

```powershell
cargo build --release -p sprawl-release
cargo test -p sprawl-release               # the tool's own checks, and 1.0.16's updater on a release it writes
.\target\release\sprawl-release build     # scan-speed check, builds Sprawl and its Setup (Inno Setup 6), then signs both, fills dist\v<version>
cargo test -p sprawl-release -- --ignored  # 1.0.16's updater steps on dist\v<version> (refuses to run elevated)
.\target\release\sprawl-release publish   # checks dist\v<version> again, then creates the GitHub release as the latest (needs gh)
```

`build` builds the app (`-p sprawl-next`, `sprawl.exe`) and checks that its version block names
the app and this version. Each release also ships `Microsoft.WindowsAppRuntime.Bootstrap.dll`,
taken from `sdk\` (run `tools\setup.ps1` first) and checked to be the file 1.0.16 shipped: the
updater's swap and recovery copy expect it beside `sprawl.exe`, though 2.0 doesn't load it. Last,
`build` checks the release folder by the rules of 1.0.16's updater, which users of 1.0.16 run to
get 2.0: the signed list, `sprawl.exe` by that exact name, lowercase SHA-256 hashes, the Setup
entry, the size limits; and that notes.md and hub.txt are this release's. `publish` checks all of
it again, then creates the release with `--latest`, not as a draft or a prerelease: the latest
release is the only one 1.0.16 looks at.

`build` first runs `crates/sprawl-core/tests/speed_guard.rs`: Sprawl's folder inventory against a
plain listing of deep disposable folders. A slowdown like 1.0's (27x there) stops the release.

`build` also writes `hub.txt` beside the rest (through `tools/write-hub-txt.ps1`, a copy of the
one in the Hub launcher's repository), and `publish` uploads it: it is how Hub finds, checks and
updates Sprawl. It lists Setup only, run silently for all users, and names `notes.md` (the full
CHANGELOG section of the version, at most 64 KiB) as its `notes.file`: Hub's release-notes page
fetches it. `notes.md` is a release asset too, and the text of the GitHub release. The script runs
in Windows PowerShell 5.1 or PowerShell 7, whichever is there.

The signing key is `%USERPROFILE%\.sprawl-release\signing.key`, made once with
`sprawl-release keygen`. It never goes in the repository. Its public half is `PUBLIC_KEY` in
`crates/sprawl-install/src/lib.rs`. Installed copies also take a release signed with the backup
key (`sprawl-release keygen backup`, `signing-backup.key`, kept offline; its public half is
`BACKUP_KEY`), so a lost or leaked release key doesn't strand them. This tool signs only with the
key that matches `PUBLIC_KEY`, so signing with the backup means changing that check first. Lose
both keys and installed copies can't take updates any more (they would need a new installer).

To try an update on a debug build that is already current, start it with
`SPRAWL_PRETEND_VERSION=0.0.1`; it then sees the latest release as new. Production builds
ignore this override and always require a version newer than the compiled version.

## Not built, and what is planned

Not built on purpose: an uninstaller and scheduled cleaning. Registry cleaning is in Cleaners,
with a backup you can put back. Overwrite and delete and Wipe free space were in 1.0 and return
in Sprawl 2.1, with the AI, the setup wizard and the alerts ([CHANGELOG](CHANGELOG.md)).

Design notes and further ideas: [feature plans](docs/plans/future-features.md) and
[where the Advisor could go next](docs/plans/advisor-next.md). These documents also retain
the implementation plans for features already available in Sprawl.
The audit behind version 0.3.0 is in [docs/plans](docs/plans).

## Licence

MIT.
