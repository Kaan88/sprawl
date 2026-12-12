//! Sprawl's release tool. Run it from the repository root, after building it on its own
//! (`cargo build --release -p sprawl-release`), so only one cargo runs at a time:
//!
//! ```text
//! target\release\sprawl-release keygen    once: make the signing key (kept outside the repo)
//! target\release\sprawl-release keygen backup   once: the backup key, to keep offline
//! target\release\sprawl-release build     build Sprawl (the port, as sprawl.exe) and its installer, sign, put it all in dist\v<version>
//! target\release\sprawl-release publish   create the GitHub release from dist\v<version> (needs gh)
//! ```
//!
//! Both `build` and `publish` want a clean working tree: `build` records the commit it was made
//! from in `dist\v<version>\commit.txt`, and `publish` tags that exact commit instead of `main`.
//! A version that is already released is refused: a copy that has it would never take it again,
//! so the patch number goes up instead.
//!
//! The signing key is `%USERPROFILE%\.sprawl-release\signing.key` (hex). Its public half must be
//! `sprawl_install::PUBLIC_KEY`, or `build` refuses: a release signed with another key would be
//! refused by every installed copy.
//!
//! Since 2.0 the program is the port (`crates/sprawl-next`, built as `sprawl.exe`). Every release
//! must still be one 1.0.16's updater takes (`check::accepted`): `build` checks that last.

use std::path::{Path, PathBuf};
use std::process::Command;

use ed25519_dalek::{Signer, SigningKey};
use sprawl_install::{sha256_hex, FileEntry, Manifest, FILES, MANIFEST, PUBLIC_KEY, REPO, SIGNATURE};

mod check;
#[cfg(test)]
pub(crate) struct TestCleanup(sprawl_core::local::OwnedDir);

#[cfg(test)]
impl TestCleanup {
    pub(crate) fn isolate(path: &mut std::path::PathBuf) -> Self {
        let name = path.file_name().expect("fixture name").to_os_string();
        let owned = sprawl_core::local::OwnedDir::create_in(&std::env::temp_dir(), "sprawl-test").unwrap();
        *path = owned.path().join(name);
        Self(owned)
    }
}

#[cfg(test)]
impl Drop for TestCleanup {
    fn drop(&mut self) {
        let _ = self.0.path();
    }
}

#[cfg(test)]
mod accept_tests;

fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("sprawl-release: {msg}");
    std::process::exit(1);
}

fn key_path() -> PathBuf {
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_else(|| fail("no %USERPROFILE%"))).join(".sprawl-release").join("signing.key")
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn load_key() -> SigningKey {
    let s = std::fs::read_to_string(key_path()).unwrap_or_else(|e| fail(format!("no signing key at {} ({e}); run `keygen` first", key_path().display())));
    let s = s.trim();
    let b: Vec<u8> = (0..s.len()).step_by(2).filter_map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect();
    let b: [u8; 32] = b.try_into().unwrap_or_else(|_| fail("the signing key file is not 32 bytes of hex"));
    SigningKey::from_bytes(&b)
}

/// The workspace version, from `[workspace.package]` in Cargo.toml.
fn version() -> String {
    let toml = std::fs::read_to_string("Cargo.toml").unwrap_or_else(|_| fail("run this from the repository root"));
    let after = toml.split("[workspace.package]").nth(1).unwrap_or_else(|| fail("no [workspace.package] in Cargo.toml"));
    let line = after.lines().find(|l| l.trim_start().starts_with("version")).unwrap_or_else(|| fail("no version in [workspace.package]"));
    let v = line.split('"').nth(1).unwrap_or_else(|| fail("can't read the version")).to_string();
    sprawl_install::parse_version(&v).unwrap_or_else(|| fail(format!("version {v} is not x.y.z")));
    v
}

/// The CHANGELOG.md section for `v` (the text under `## <v>` up to the next `## `).
fn notes(v: &str) -> String {
    let log = std::fs::read_to_string("CHANGELOG.md").unwrap_or_else(|_| fail("no CHANGELOG.md"));
    let s = section(&log, v);
    if s.is_empty() {
        fail(format!("CHANGELOG.md has no `## {v}` section; write it first"));
    }
    s
}

/// The text of `log` under `## <v>` (the version may be in brackets, a date may follow) up to
/// the next `## `, trimmed; empty when there is none.
fn section(log: &str, v: &str) -> String {
    let mut out = Vec::new();
    let mut on = false;
    for line in log.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            if on {
                break;
            }
            on = h.split_whitespace().next().is_some_and(|x| x.trim_matches(['[', ']']) == v);
            continue;
        }
        if on {
            out.push(line);
        }
    }
    out.join("\n").trim().to_string()
}

fn run(cmd: &mut Command) {
    try_run(cmd).unwrap_or_else(|e| fail(e));
}

fn try_run(cmd: &mut Command) -> Result<(), String> {
    let what = format!("{cmd:?}");
    let ok = cmd.status().is_ok_and(|s| s.success());
    if ok { Ok(()) } else { Err(format!("failed: {what}")) }
}

/// The one line of the notes Hub shows beside the version: the first line of the CHANGELOG
/// section that has text in it, without a list marker, a heading or emphasis marks. At most 300
/// characters and 400 bytes (Hub's parser counts bytes), cut at a word with "..." when longer.
fn one_line(notes: &str) -> String {
    const FALLBACK: &str = "A new version of Sprawl.";
    let clean = |l: &str| l.trim_start_matches(['-', '*', '+']).trim().replace(['*', '`'], "").trim().to_string();
    let line = notes.lines().map(str::trim).filter(|l| !l.starts_with('#')).map(clean).find(|l| l.chars().any(char::is_alphanumeric)).unwrap_or_else(|| FALLBACK.to_string());
    if line.chars().count() <= 300 && line.len() <= 400 {
        return line;
    }
    // room for the three dots
    let mut cut = String::new();
    for c in line.chars() {
        if cut.chars().count() >= 297 || cut.len() + c.len_utf8() > 397 {
            break;
        }
        cut.push(c);
    }
    if let Some(i) = cut.rfind(' ').filter(|&i| i > cut.len() / 2) {
        cut.truncate(i);
    }
    format!("{}...", cut.trim_end())
}

/// The files list `tools/write-hub-txt.ps1` is given (`-FilesJson`): Sprawl is a setup only, run
/// silently for all users, because Hub is not elevated and cannot write to Program Files. A JSON
/// file, so no quoting crosses a command line.
fn hub_files_json(setup: &Path) -> String {
    let name = setup.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    serde_json::json!([{ "Name": name, "Path": setup.display().to_string(), "Role": "setup", "Silent": HUB_SILENT, "Scope": "machine" }]).to_string()
}

/// The silent arguments Hub runs Setup with; no restart of Sprawl (Hub starts nothing itself).
const HUB_SILENT: &str = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART";

/// The PowerShell programs `tools/write-hub-txt.ps1` runs in: Windows PowerShell 5.1 (which every
/// Windows has) first, PowerShell 7 if that is all there is. The script works in both.
const POWERSHELLS: [&str; 2] = ["powershell", "pwsh"];

/// Whether `shell` can be started.
fn have_shell(shell: &str) -> bool {
    Command::new(shell).args(["-NoProfile", "-Command", "exit 0"]).status().is_ok_and(|s| s.success())
}

/// The first of `POWERSHELLS` that starts. `build` asks first, so a missing one is found before
/// the slow work and not after it.
fn find_shell() -> Option<&'static str> {
    POWERSHELLS.into_iter().find(|s| have_shell(s))
}

/// The most of the release notes sent as `notes.md` (Hub reads at most 64 KiB of the file
/// `notes.file` names, and shows what it can read).
const NOTES_MAX: usize = 64 * 1024;

/// The notes as they go in `notes.md`: the CHANGELOG section as it is, or cut at a line end under
/// `NOTES_MAX` bytes with a closing line when longer.
fn notes_for_file(notes: &str) -> String {
    const MORE: &str = "\n\n(The rest of these notes is in CHANGELOG.md.)\n";
    if notes.len() <= NOTES_MAX {
        return notes.to_string();
    }
    let mut end = NOTES_MAX - MORE.len();
    while !notes.is_char_boundary(end) {
        end -= 1;
    }
    let head = &notes[..end];
    // back to the end of a whole line, unless there is none worth keeping
    let head = head.rfind('\n').filter(|&i| i > head.len() / 2).map_or(head, |i| &head[..i]);
    format!("{}{MORE}", head.trim_end())
}

/// Writes `hub.txt` into `out`, through the PowerShell script every app of the family shares
/// (run by `shell`, one of `POWERSHELLS`). `notes_file` is the name of the full notes among the
/// release's files (`notes.file` in hub.txt). The script refuses anything Hub's parser would
/// refuse, so a bad release stops here. `Err` names what failed; the list file is removed either
/// way. `-ExecutionPolicy Bypass` is for this one process: a machine policy of AllSigned would
/// otherwise refuse the unsigned copy of the script.
fn write_hub_txt(shell: &str, script: &Path, out: &Path, v: &str, notes: &str, notes_file: &str, setup: &Path) -> Result<(), String> {
    let list = out.join("hub-files.json");
    std::fs::write(&list, hub_files_json(setup)).map_err(|e| format!("hub.txt: {e}"))?;
    let mut cmd = Command::new(shell);
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(script);
    cmd.args(["-App", "sprawl", "-Repo", "sprawl", "-Version", v, "-Notes", notes, "-NotesFile", notes_file, "-Kind", "setup", "-Exe", check::PROGRAM, "-Uninstall", UNINSTALL_KEY, "-FilesJson"]);
    cmd.arg(&list).arg("-Out").arg(out.join(HUB_TXT));
    let ok = cmd.status().is_ok_and(|s| s.success());
    // the list was only an input
    let _ = std::fs::remove_file(&list);
    if ok { Ok(()) } else { Err(format!("hub.txt could not be written by tools/write-hub-txt.ps1 (its message is above; run by `{shell}`)")) }
}

/// The file Hub reads from the release.
const HUB_TXT: &str = "hub.txt";

/// The full release notes, a release asset Hub's release-notes page fetches (named in hub.txt as
/// `notes.file`, so a plain name: letters, digits and `. _ -`). It is also the GitHub release text.
const NOTES_FILE: &str = "notes.md";

/// The files `publish` uploads, from the release folder `out`.
fn release_assets(out: &Path, v: &str) -> Vec<PathBuf> {
    let mut assets: Vec<PathBuf> = FILES.iter().map(|n| out.join(n)).collect();
    assets.extend([out.join(format!("Sprawl-Setup-{v}.exe")), out.join(MANIFEST), out.join(SIGNATURE), out.join(HUB_TXT), out.join(NOTES_FILE)]);
    assets
}

/// The commit `build` was made from, written beside the files so `publish` can check that it
/// is releasing what was built.
const COMMIT: &str = "commit.txt";

fn git(args: &[&str]) -> String {
    let out = Command::new("git").args(args).output().unwrap_or_else(|e| fail(format!("git {}: {e}", args.join(" "))));
    if !out.status.success() {
        fail(format!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Whether `git status --porcelain` listed nothing.
fn clean_tree(porcelain: &str) -> bool {
    porcelain.lines().all(|l| l.trim().is_empty())
}

/// A full commit hash, as `git rev-parse HEAD` prints it.
fn valid_commit(s: &str) -> Option<&str> {
    let s = s.trim();
    (s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())).then_some(s)
}

/// What is built and what is tagged must be the same commit, so neither step runs on a tree
/// with changes in it.
fn require_clean_tree(what: &str) {
    if !clean_tree(&git(&["status", "--porcelain"])) {
        fail(format!("the working tree has changes; commit and push them before {what}"));
    }
}

fn head_commit() -> String {
    let head = git(&["rev-parse", "HEAD"]);
    valid_commit(&head).unwrap_or_else(|| fail(format!("git rev-parse HEAD said {head:?}"))).to_string()
}

/// What `gh release view` said about a tag: already released, not released yet, or a question
/// that couldn't be asked (no network, not signed in) — which is never taken for "not yet".
fn release_exists(ok: bool, stderr: &str) -> Result<bool, String> {
    if ok {
        return Ok(true);
    }
    if stderr.to_ascii_lowercase().contains("release not found") {
        return Ok(false);
    }
    Err(stderr.trim().to_string())
}

/// `keygen` makes the release key; `keygen backup` the backup key (`BACKUP_KEY`), which belongs
/// offline: it is only for signing if the release key is lost or leaked.
fn keygen(backup: bool) {
    let p = if backup { key_path().with_file_name("signing-backup.key") } else { key_path() };
    if p.exists() {
        fail(format!("{} already exists; a new key would lock out every installed copy", p.display()));
    }
    let mut seed = [0u8; 32];
    getrandom::getrandom(&mut seed).unwrap_or_else(|e| fail(e));
    let key = SigningKey::from_bytes(&seed);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap_or_else(|e| fail(e));
    std::fs::write(&p, hex(&seed)).unwrap_or_else(|e| fail(e));
    let public: Vec<String> = key.verifying_key().to_bytes().iter().map(|b| format!("0x{b:02x}")).collect();
    println!("Wrote {}. Keep it safe and out of the repository.", p.display());
    let name = if backup { "BACKUP_KEY" } else { "PUBLIC_KEY" };
    println!("Put this in crates/sprawl-install/src/lib.rs:\n\npub const {name}: [u8; 32] = [{}];", public.join(", "));
}

fn dist(v: &str) -> PathBuf {
    Path::new("dist").join(format!("v{v}"))
}

/// Where `build` makes release `v` before it is put in `dist` (outside `dist`, so a run that
/// fails leaves nothing there).
fn staging(v: &str) -> PathBuf {
    Path::new("target").join("release-staging").join(format!("v{v}"))
}

/// Whether `p` is there: only a "not found" answer means it is gone; any other failure to look
/// is an error, never taken for "gone".
fn there(p: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(p) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("could not tell whether {} is there ({e})", p.display())),
    }
}

/// `dir` gone, or why not. `commit.txt` goes first: with it gone, nothing left of an earlier
/// build can be published.
fn clear(dir: &Path) -> Result<(), String> {
    let commit = dir.join(COMMIT);
    if there(&commit)? {
        std::fs::remove_file(&commit).map_err(|e| format!("{} could not be removed ({e})", commit.display()))?;
    }
    let _ = std::fs::remove_dir_all(dir);
    if there(dir)? {
        return Err(format!("{} could not be emptied (a program may hold a file in it); close it and build again", dir.display()));
    }
    Ok(())
}

/// The finished release in `stage` becomes `out`, replacing an earlier build of the version.
fn put_in_place(stage: &Path, out: &Path) -> Result<(), String> {
    clear(out)?;
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::rename(stage, out).map_err(|e| format!("{} could not be moved to {} ({e})", stage.display(), out.display()))
}

/// A failed build after the release folder was started: it goes, so nothing built or signed in
/// this run stays.
fn bail(stage: &Path, e: impl std::fmt::Display) -> ! {
    if let Some(left) = remove_stage(stage) {
        eprintln!("sprawl-release: {left}");
    }
    fail(e)
}

/// `stage` removed; what to say when it couldn't be (it is outside dist\, so nothing in it can
/// be published, but it should not be left unsaid).
fn remove_stage(stage: &Path) -> Option<String> {
    let removed = std::fs::remove_dir_all(stage);
    match (there(stage), removed) {
        (Ok(false), _) => None,
        (Ok(true), Err(e)) => Some(format!("{} could not be removed ({e}); delete it before building again", stage.display())),
        (Ok(true), Ok(())) => Some(format!("{} is still there; delete it before building again", stage.display())),
        (Err(e), _) => Some(e),
    }
}

/// The notes.md `build` makes for version `v` from CHANGELOG.md's section, and the one line Hub
/// shows from it.
fn release_notes(v: &str) -> (String, String) {
    let section = notes(v);
    (notes_for_file(&section), one_line(&section))
}

/// What `gh release create` is run with: the tag on the commit that was built, the notes, the
/// files, and `--latest`, so `releases/latest`, the only release 1.0.16 looks at, is this one;
/// never a draft or a prerelease.
fn release_create_args(tag: &str, built: &str, v: &str, notes: &Path, assets: &[PathBuf]) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = ["release", "create", tag, "--repo", REPO, "--target", built, "--title", &format!("Sprawl {v}"), "--latest", "--notes-file"].iter().map(Into::into).collect();
    args.push(notes.into());
    args.extend(assets.iter().map(Into::into));
    args
}

/// What `publish` uploads from `out`, once [`check::verify_release`] has checked those very
/// files again: a folder changed or damaged since `build` is refused.
fn publish_checks(out: &Path, v: &str, keys: &[[u8; 32]], notes: &(String, String)) -> Result<Vec<PathBuf>, String> {
    if !out.join(SIGNATURE).exists() {
        return Err(format!("{} is not built; run `build` first", out.display()));
    }
    if !out.join(HUB_TXT).exists() {
        return Err(format!("{} has no {HUB_TXT} (built before Hub support); run `build` again", out.display()));
    }
    if !out.join(NOTES_FILE).exists() {
        return Err(format!("{} has no {NOTES_FILE}; run `build` again", out.display()));
    }
    let assets = release_assets(out, v);
    check::verify_release(out, v, keys, &assets, &release_check(notes)).map_err(|e| format!("{} can't be published: {e}; run `build` again", out.display()))?;
    Ok(assets)
}

/// What `check::verify_release` compares notes.md and hub.txt with: the notes (notes.md, Hub's
/// one line) and what this tool hands the hub.txt script.
fn release_check(notes: &(String, String)) -> check::Expected<'_> {
    check::Expected { notes_md: &notes.0, hub_line: &notes.1, notes_file: NOTES_FILE, hub_silent: HUB_SILENT, hub_txt: HUB_TXT, exe: check::PROGRAM, uninstall: UNINSTALL_KEY }
}

/// The Apps entry Setup makes (`AppId=Sprawl`), which Hub uninstalls by.
const UNINSTALL_KEY: &str = "Sprawl_is1";

/// The manifest's entry for a file of `bytes`: its size and lowercase SHA-256.
fn entry(name: &str, bytes: &[u8]) -> FileEntry {
    FileEntry { name: name.to_string(), sha256: sha256_hex(bytes), size: bytes.len() as u64 }
}

/// The signed list of release `v`, written into `out`: `files` (the program's files, already in
/// `out`) and the Setup at `setup`, signed with `key` and checked against `keys` the way an
/// installed copy checks it. Returns the manifest's bytes.
fn write_manifest(out: &Path, v: &str, files: Vec<FileEntry>, setup: &Path, key: &SigningKey, keys: &[[u8; 32]]) -> Result<Vec<u8>, String> {
    // Setup is signed with the program's files: a copy installed for all users updates by
    // running it, after checking it against this list
    let setup_bytes = std::fs::read(setup).map_err(|e| format!("{}: {e}", setup.display()))?;
    let setup_entry = entry(&sprawl_install::setup_name(v), &setup_bytes);
    let manifest = serde_json::to_vec_pretty(&Manifest { version: v.to_string(), files, setup: Some(setup_entry) }).map_err(|e| e.to_string())?;
    let sig = hex(&key.sign(&manifest).to_bytes());
    // check it the way an installed copy will
    sprawl_install::verify(&manifest, sig.as_bytes(), keys)?;
    std::fs::write(out.join(MANIFEST), &manifest).map_err(|e| e.to_string())?;
    std::fs::write(out.join(SIGNATURE), &sig).map_err(|e| e.to_string())?;
    Ok(manifest)
}

fn build() {
    let v = version();
    // An earlier build of this version goes first, its commit.txt above all, before anything
    // else can fail: a failed attempt at the same commit then leaves nothing publishable.
    let out = dist(&v);
    clear(&out).unwrap_or_else(|e| fail(e));
    let notes = notes(&v);
    let shell = find_shell().unwrap_or_else(|| fail("PowerShell (`powershell` or `pwsh`) is not available: it writes hub.txt (tools/write-hub-txt.ps1)"));
    // the release is tied to one commit: it is recorded here and checked again at publish
    require_clean_tree("building");
    let commit = head_commit();
    let key = load_key();
    if key.verifying_key().to_bytes() != PUBLIC_KEY {
        fail("the signing key doesn't match sprawl_install::PUBLIC_KEY (rebuild this tool after changing it)");
    }
    // Source paths end up in panic messages; a release names no folder of the machine it was
    // built on (the user name is in them). Separate target folder, so this doesn't throw away
    // the everyday build.
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(".cargo"));
    let root = std::env::current_dir().unwrap_or_else(|e| fail(e));
    let mut flags = vec![format!("--remap-path-prefix={}=cargo", home.display()), format!("--remap-path-prefix={}=sprawl", root.display())];
    if let Some(p) = std::env::var_os("USERPROFILE") {
        flags.push(format!("--remap-path-prefix={}=user", PathBuf::from(p).display()));
    }
    // CARGO_ENCODED_RUSTFLAGS replaces .cargo/config.toml's rustflags, so the static C runtime
    // has to be asked for here too: a clean Windows has no VC++ redistributable
    flags.push("-Ctarget-feature=+crt-static".to_string());
    let flags = flags.join("\u{1f}");
    // A scan slowdown like 1.0's (15-55x on folder scans) must not ship again: a timing check
    // on disposable data, in release mode, before anything is built or signed.
    run(Command::new("cargo").args(["test", "--release", "-p", "sprawl-core", "--test", "speed_guard", "--", "--ignored"]));
    // one cargo at a time
    // the port's program (sprawl.exe), not WinUI's (sprawl-winui.exe, never released again);
    // where it is, cargo says (its JSON messages on stdout; its diagnostics still on stderr)
    let built = Command::new("cargo")
        .args(["build", "--release", "-p", check::PORT_PACKAGE, "--bin", "sprawl", "--target-dir", "target/dist", "--message-format=json-render-diagnostics"])
        .env("CARGO_ENCODED_RUSTFLAGS", &flags)
        .stderr(std::process::Stdio::inherit())
        .output()
        .unwrap_or_else(|e| fail(format!("cargo: {e}")));
    if !built.status.success() {
        fail("cargo build of the port failed (its message is above)");
    }
    let program = check::exe_from_cargo(&String::from_utf8_lossy(&built.stdout), "sprawl").unwrap_or_else(|e| fail(e));
    // this one is made outside dist\ and moved there only once every check has passed
    let stage = staging(&v);
    clear(&stage).unwrap_or_else(|e| fail(e));
    std::fs::create_dir_all(&stage).unwrap_or_else(|e| fail(e));
    let mut files = Vec::new();
    for name in FILES {
        // the program from the build, the bootstrap DLL from sdk\ (tools\setup.ps1); each
        // checked: the port at this version, and the DLL 1.0.16 shipped
        let from = check::source(name, &program, &root).unwrap_or_else(|e| bail(&stage, e));
        let bytes = check::read_source(name, &from).unwrap_or_else(|e| bail(&stage, e));
        check::check_file(name, &bytes, &v).unwrap_or_else(|e| bail(&stage, e));
        files.push(entry(name, &bytes));
        std::fs::write(stage.join(name), &bytes).unwrap_or_else(|e| bail(&stage, e));
    }
    // the installer: Inno Setup 6 (what GitHub's runners have) (installer/sprawl.iss), from the same files
    let iscc = std::env::var_os("SPRAWL_ISCC").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Inno Setup 6\ISCC.exe"));
    if !iscc.is_file() {
        bail(&stage, format!("Inno Setup 6 not found at {} (set SPRAWL_ISCC)", iscc.display()));
    }
    try_run(Command::new(&iscc)
        .arg("/Q")
        .arg(format!("/DAppVersion={v}"))
        // the files just hashed (the copies in the release folder), not the build folder
        .arg(format!("/DSourceDir={}", root.join(&stage).display()))
        .arg(format!("/O{}", root.join(&stage).display()))
        .arg(root.join("installer").join("sprawl.iss")))
    .unwrap_or_else(|e| bail(&stage, e));
    let setup = stage.join(format!("Sprawl-Setup-{v}.exe"));
    if !setup.is_file() {
        bail(&stage, format!("Inno Setup didn't make {}", setup.display()));
    }
    write_manifest(&stage, &v, files, &setup, &key, &sprawl_install::PUBLIC_KEYS).unwrap_or_else(|e| bail(&stage, e));
    // hub.txt: what the Hub launcher reads to find this release (tools/write-hub-txt.ps1)
    // the full notes go first: hub.txt names them, and they are uploaded with it
    std::fs::write(stage.join(NOTES_FILE), notes_for_file(&notes)).unwrap_or_else(|e| bail(&stage, e));
    write_hub_txt(shell, &Path::new("tools").join("write-hub-txt.ps1"), &stage, &v, &one_line(&notes), NOTES_FILE, &setup).unwrap_or_else(|e| bail(&stage, e));
    // last: the whole folder, as 1.0.16's updater will take it from the release, and every file
    let made = (notes_for_file(&notes), one_line(&notes));
    check::verify_release(&stage, &v, &sprawl_install::PUBLIC_KEYS, &release_assets(&stage, &v), &release_check(&made)).unwrap_or_else(|e| bail(&stage, format!("this release can't go out: {e}")));
    std::fs::write(stage.join(COMMIT), &commit).unwrap_or_else(|e| bail(&stage, e));
    put_in_place(&stage, &out).unwrap_or_else(|e| bail(&stage, e));
    // a copy next to the builds, for trying it out
    let _ = std::fs::copy(out.join(format!("Sprawl-Setup-{v}.exe")), Path::new("target").join(format!("Sprawl-Setup-{v}.exe")));
    println!("Sprawl {v} is ready in {} (commit {commit})", out.display());
}

fn publish() {
    let v = version();
    let out = dist(&v);
    let notes = release_notes(&v);
    publish_checks(&out, &v, &sprawl_install::PUBLIC_KEYS, &notes).unwrap_or_else(|e| fail(e));
    let tag = format!("v{v}");
    // A copy that already has this version never takes it again (an update has to be strictly
    // newer), so a release is never replaced: the version goes up instead.
    let view = Command::new("gh").args(["release", "view", &tag, "--repo", REPO, "--json", "tagName"]).output().unwrap_or_else(|e| fail(format!("gh: {e}")));
    match release_exists(view.status.success(), &String::from_utf8_lossy(&view.stderr)) {
        Ok(true) => fail(format!(
            "{tag} is already published, and copies that already have {v} would never see a second one: bump the patch number in Cargo.toml, write its CHANGELOG.md section, and build again"
        )),
        Ok(false) => {}
        Err(e) => fail(format!("could not ask GitHub whether {tag} is published ({e})")),
    }
    require_clean_tree("publishing");
    let built = std::fs::read_to_string(out.join(COMMIT)).unwrap_or_else(|_| fail(format!("{} doesn't say which commit it was built from; run `build` again", out.display())));
    let built = valid_commit(&built).unwrap_or_else(|| fail(format!("{} is not a commit hash", out.join(COMMIT).display()))).to_string();
    let head = head_commit();
    if built != head {
        fail(format!("{} was built from {built}, but HEAD is now {head}; check out that commit or run `build` again", out.display()));
    }
    // the files about to be uploaded, checked again right before the upload
    let assets = publish_checks(&out, &v, &sprawl_install::PUBLIC_KEYS, &notes).unwrap_or_else(|e| fail(e));
    // the tag goes on the commit that was built, not on whatever main points at
    run(Command::new("gh").args(release_create_args(&tag, &built, &v, &out.join(NOTES_FILE), &assets)));
    println!("Published Sprawl {v} from {built}.");
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("keygen") => keygen(std::env::args().nth(2).as_deref() == Some("backup")),
        Some("build") => build(),
        Some("publish") => publish(),
        _ => fail("usage: sprawl-release keygen | build | publish"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn a_tree_is_clean_only_when_git_listed_nothing() {
        assert!(clean_tree(""));
        assert!(clean_tree("\n \n"));
        assert!(!clean_tree(" M crates/sprawl/src/main.rs\n"));
        assert!(!clean_tree("?? installer/sprawl.iss"));
    }

    #[test]
    fn only_a_full_commit_hash_is_taken() {
        assert_eq!(valid_commit(&format!("{HASH}\n")), Some(HASH));
        assert_eq!(valid_commit("fc2d97c"), None);
        assert_eq!(valid_commit(&HASH.replace('0', "z")), None);
        assert_eq!(valid_commit(""), None);
    }

    #[test]
    fn a_published_version_is_told_apart_from_an_unpublished_one() {
        assert_eq!(release_exists(true, ""), Ok(true));
        assert_eq!(release_exists(false, "release not found\n"), Ok(false));
        // anything else is a question that couldn't be asked, never a free pass
        assert!(release_exists(false, "could not connect to api.github.com").is_err());
        assert!(release_exists(false, "gh auth login required").is_err());
    }

    #[test]
    fn this_version_has_its_changelog_section_and_a_one_line_summary() {
        let v = env!("CARGO_PKG_VERSION");
        let log = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("CHANGELOG.md")).unwrap();
        let notes = section(&log, v);
        assert!(!notes.is_empty(), "CHANGELOG.md has no `## {v}` section");
        assert!(!notes.contains("\n## "), "the section stops at the next version");
        // Hub's line: the section's first line, whole (not cut), and a sentence
        let line = one_line(&notes);
        assert_eq!(line, notes.lines().next().unwrap().trim());
        assert!(line.ends_with('.') && !line.ends_with("..."), "{line}");
        assert!(notes_for_file(&notes) == notes, "the notes fit notes.md whole");
        // the heading's own forms
        assert_eq!(section("## [1.2.3] — 2026-01-01\n\n- a\n## 1.2.2\n- b", "1.2.3"), "- a");
        assert_eq!(section("## Unreleased\n- a\n", "1.2.3"), "");
    }

    #[test]
    fn hub_notes_are_the_first_text_line_of_the_section() {
        assert_eq!(one_line("- Faster **scans** of `D:`.\n- Other."), "Faster scans of D:.");
        assert_eq!(one_line("### Fixed\n\n* The map opens.\n"), "The map opens.");
        assert_eq!(one_line("  \n\n"), "A new version of Sprawl.");
        // lines with no text in them are skipped
        assert_eq!(one_line("---\n```\n**\n- Real."), "Real.");
        assert_eq!(one_line("---\n"), "A new version of Sprawl.");
        // long: cut at a word, with dots, inside the limits
        let long = one_line(&"word ".repeat(100));
        assert!(long.ends_with("word..."), "{long}");
        assert!(long.chars().count() <= 300);
        let wide = one_line(&"\u{1D538}".repeat(300));
        assert!(wide.len() <= 400 && wide.ends_with("..."), "{}", wide.len());
    }

    #[test]
    fn hub_txt_is_written_by_the_real_script() {
        // the runner (and a PowerShell-launched build) hands this process a PSModulePath that
        // belongs to another PowerShell, and then Windows PowerShell 5.1 can't find its own
        // modules (Get-FileHash). Left without the variable, each PowerShell falls back to its
        // own module folders; what was here is put back when the test ends.
        struct ModulePath(Option<String>);
        impl Drop for ModulePath {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => std::env::set_var("PSModulePath", v),
                    None => std::env::remove_var("PSModulePath"),
                }
            }
        }
        let module_path = ModulePath(std::env::var("PSModulePath").ok());
        std::env::remove_var("PSModulePath");
        let shells: Vec<&str> = POWERSHELLS.into_iter().filter(|s| have_shell(s)).collect();
        if shells.is_empty() {
            eprintln!("no PowerShell found; skipped");
            return;
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let script = root.join("tools").join("write-hub-txt.ps1");
        // every PowerShell there is: the list has one file, which Windows PowerShell 5.1 read as
        // nothing before the script was fixed
        for shell in shells {
            let mut dir = std::env::temp_dir().join(format!("sprawl-hub-test-{}-{shell}", std::process::id()));
            let _cleanup = crate::TestCleanup::isolate(&mut dir);
            std::fs::create_dir_all(&dir).unwrap();
            let setup = dir.join("Sprawl-Setup-9.9.9.exe");
            std::fs::write(&setup, vec![7u8; 5000]).unwrap();
            write_hub_txt(shell, &script, &dir, "9.9.9", "A note.", NOTES_FILE, &setup).unwrap();
            let txt = std::fs::read_to_string(dir.join(HUB_TXT)).unwrap();
            assert!(!dir.join("hub-files.json").exists());
            for want in ["sprawl", "9.9.9", "setup", "sprawl.exe", "Sprawl_is1", "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART", "machine", "A note.", "notes.file: notes.md\n"] {
                assert!(txt.contains(want), "{shell}: {want} missing from:\n{txt}");
            }
            // what the script wrote is what verify_release's hub.txt check wants
            let bytes = std::fs::read(&setup).unwrap();
            let setup_entry = entry(&sprawl_install::setup_name("9.9.9"), &bytes);
            let notes = (String::new(), "A note.".to_string());
            assert_eq!(check::check_hub(&txt, "9.9.9", &setup_entry, &release_check(&notes)), Ok(()), "{shell}:\n{txt}");
            // a notes file name Hub would refuse stops the release, and the list file is still removed
            assert!(write_hub_txt(shell, &script, &dir, "9.9.9", "x", "my notes.md", &setup).is_err());
            assert!(!dir.join("hub-files.json").exists());
            // a wrong script: the error comes back and the list file is still removed
            assert!(write_hub_txt(shell, &dir.join("missing.ps1"), &dir, "9.9.9", "x", NOTES_FILE, &setup).is_err());
            assert!(!dir.join("hub-files.json").exists());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn the_notes_file_is_a_plain_name_and_a_release_asset() {
        // the script's own rule for notes.file
        assert!(NOTES_FILE.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) && !NOTES_FILE.starts_with('.'));
        let assets = release_assets(Path::new("dist/v1.0.8"), "1.0.8");
        assert!(assets.contains(&Path::new("dist/v1.0.8").join(NOTES_FILE)));
        assert!(assets.contains(&Path::new("dist/v1.0.8").join(HUB_TXT)));
    }

    #[test]
    fn long_notes_are_cut_under_the_limit_at_a_line() {
        // a short one is left alone
        assert_eq!(notes_for_file("- Faster.\n- More."), "- Faster.\n- More.");
        let at_limit = "a".repeat(NOTES_MAX);
        assert_eq!(notes_for_file(&at_limit), at_limit);
        // a long one: lines of 2-byte characters, so a byte cut could fall inside one
        let line = "- \u{e9}\u{e9}\u{e9}\u{e9}\u{e9} a line of the notes";
        let long = format!("{line}\n").repeat(5000);
        assert!(long.len() > NOTES_MAX);
        let cut = notes_for_file(&long);
        assert!(cut.len() <= NOTES_MAX, "{}", cut.len());
        assert!(cut.ends_with("(The rest of these notes is in CHANGELOG.md.)\n"));
        let body = cut.split("\n\n(The rest").next().unwrap();
        assert!(body.lines().all(|l| l == line), "cut inside a line");
        // no line breaks to cut at: still under the limit, on a character boundary
        let one = "\u{1D538}".repeat(NOTES_MAX);
        assert!(notes_for_file(&one).len() <= NOTES_MAX);
    }

    #[test]
    fn hub_gets_the_setup_run_silently_for_all_users() {
        let v: serde_json::Value = serde_json::from_str(&hub_files_json(Path::new("dist/v1.0.6/Sprawl-Setup-1.0.6.exe"))).unwrap();
        let f = &v[0];
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(f["Name"], "Sprawl-Setup-1.0.6.exe");
        assert_eq!(f["Role"], "setup");
        assert_eq!(f["Scope"], "machine");
        assert_eq!(f["Silent"], "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART");
        // Setup's own [Run] starts Sprawl only when not silent, so the silent run starts nothing
        assert!(!f["Silent"].as_str().unwrap().contains("RESTARTSPRAWL"));
    }
}
