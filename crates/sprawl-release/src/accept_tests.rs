//! 1.0.16's acceptance as a test: what this tool writes, run through the code 1.0.16's updater
//! runs on a release.
//!
//! 1.0.16's own `check` (`crates/sprawl/src/update.rs` at `v1.0.16`) is a private function of the
//! WinUI program that asks GitHub itself, so it can't be called from here. Everything it and the
//! steps after it do is callable, though:
//!
//! - `sprawl_install::verify`, `setup::preflight` and `setup::swap_in` are 1.0.16's own code: that
//!   crate's non-test source is the same as at `v1.0.16` (`sprawl_install_is_1_0_16s_own_code`);
//! - `sprawl_shell::update_logic::offer` is 1.0.16's `check` after its request to GitHub, and
//!   `update_apply::stage` and `fetch_setup` are 1.0.16's `stage` and `fetch_setup`, moved line
//!   for line (PR 45), with the download handed in. The fetch here keeps 1.0.16's limits: a file
//!   larger than the most `offer` or `stage` asks for is refused, as its download refuses it.
//!
//! What can't run here is GitHub's side: that `releases/latest` returns the release (published,
//! not a draft or a prerelease), and the 4 MB limit on its answer.

use std::path::{Path, PathBuf};

use ed25519_dalek::SigningKey;
use serde_json::{json, Value};
use sprawl_install::{setup_name, FileEntry, Manifest, FILES, MANIFEST, REPO, SIGNATURE};
use sprawl_shell::update_apply;
use sprawl_shell::update_logic::{offer, Avail};

use super::{check, entry, hex, release_assets, write_manifest, HUB_TXT, NOTES_FILE};

/// The release version: the workspace's, which `build` reads from Cargo.toml.
const V: &str = env!("CARGO_PKG_VERSION");

fn test_key() -> SigningKey {
    SigningKey::from_bytes(&[42u8; 32])
}

fn test_keys() -> [[u8; 32]; 1] {
    [test_key().verifying_key().to_bytes()]
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sprawl-release-accept-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // temp_dir() can be an 8.3 short name (as on a runner), while staged files are opened by
    // their long path: say it the long way
    sprawl_core::canonical_root(&dir)
}

/// The bytes of each released file of a release made in a test.
fn content(name: &str) -> Vec<u8> {
    format!("{name} of the release, {V}").into_bytes()
}

/// A release folder as `build` makes it, through its own `entry` and `write_manifest`, with
/// stand-in bytes for the program, the DLL and Setup, signed with the test key.
fn release_folder(dir: &Path) -> PathBuf {
    let out = dir.join("dist");
    std::fs::create_dir_all(&out).unwrap();
    let mut files = Vec::new();
    for name in FILES {
        std::fs::write(out.join(name), content(name)).unwrap();
        files.push(entry(name, &content(name)));
    }
    let setup = out.join(setup_name(V));
    std::fs::write(&setup, content(&setup_name(V))).unwrap();
    write_manifest(&out, V, files, &setup, &test_key(), &test_keys()).unwrap();
    std::fs::write(out.join(NOTES_FILE), "- notes").unwrap();
    std::fs::write(out.join(HUB_TXT), "hub").unwrap();
    out
}

/// GitHub's answer for `releases/latest` once `publish` has made the release: the tag `v<V>` and
/// every asset `publish` uploads.
fn github_release(out: &Path, v: &str) -> Value {
    let assets: Vec<Value> = release_assets(out, v)
        .iter()
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            json!({"name": name, "browser_download_url": format!("https://github.com/{REPO}/releases/download/v{v}/{name}")})
        })
        .collect();
    json!({"tag_name": format!("v{v}"), "body": "- notes", "assets": assets})
}

/// GitHub serving the release's assets from `out`: at most `max` bytes, as 1.0.16's download.
fn served(out: &Path) -> impl FnMut(&str, usize) -> Result<Vec<u8>, String> + '_ {
    move |url, max| {
        let name = url.rsplit('/').next().unwrap_or_default();
        let bytes = std::fs::read(out.join(name)).map_err(|e| format!("404 {name}: {e}"))?;
        if bytes.len() > max {
            return Err(format!("{name}: more than {max} bytes"));
        }
        Ok(bytes)
    }
}

/// Whether this process may run the steps 1.0.16 runs only without administrator rights
/// (staging, the swap, Setup's download): they refuse otherwise, as on an elevated runner.
fn unelevated() -> bool {
    let ok = sprawl_install::setup::per_user_only().is_ok();
    if !ok {
        eprintln!("elevated: 1.0.16's staging, swap and Setup download refuse here; only the offer was checked");
    }
    ok
}

/// What 1.0.16 does with the release in `out` (GitHub's answer `rel`), signed for `keys`:
/// offers it to a copy of 1.0.16; a per-user copy (in `dir\app`, holding 1.0.16's files) stages
/// every file, checks the stage and swaps it in; a copy for all users downloads Setup and holds
/// it checked. Err: what 1.0.16 would say, and nothing after it ran.
fn one_oh_sixteen_takes(rel: &Value, out: &Path, dir: &Path, keys: &[[u8; 32]]) -> Result<Avail, String> {
    let mut fetch = served(out);
    let avail = offer(rel, check::FLOOR, false, keys, &mut fetch)?.ok_or("not offered: not newer than 1.0.16")?;
    if !unelevated() {
        return Ok(avail);
    }
    // a copy installed for all users: Setup, checked and held
    let held = update_apply::fetch_setup(&avail, Some(&dir.join("local")), &mut fetch, &|_| {})?;
    let setup = avail.setup.as_ref().unwrap();
    assert_eq!(std::fs::read(held.path()).unwrap(), std::fs::read(out.join(&setup.0.name)).unwrap());
    drop(held);
    // a per-user copy of 1.0.16: its own files, then the update staged and swapped in
    let app = dir.join("app");
    std::fs::create_dir_all(&app).unwrap();
    for name in FILES {
        std::fs::write(app.join(name), format!("1.0.16's {name}")).unwrap();
    }
    let staged = update_apply::stage(&avail, &app, &mut fetch, &|_| {})?;
    sprawl_install::setup::preflight(&app, &staged)?;
    sprawl_install::setup::swap_in(&app, &avail.version, &staged)?;
    for (f, _) in &avail.files {
        assert_eq!(std::fs::read(app.join(&f.name)).unwrap(), std::fs::read(out.join(&f.name)).unwrap(), "{} swapped in", f.name);
    }
    assert!(app.join(sprawl_install::recovery::DIRECTORY).join("sprawl.exe").exists(), "1.0.16's own copy kept for recovery");
    Ok(avail)
}

#[test]
fn a_release_this_tool_writes_is_taken_by_1_0_16s_updater() {
    let dir = scratch("good");
    let out = release_folder(&dir);
    let rel = github_release(&out, V);
    let avail = one_oh_sixteen_takes(&rel, &out, &dir, &test_keys()).unwrap();
    assert_eq!(avail.version, V);
    let names: Vec<&str> = avail.files.iter().map(|(f, _)| f.name.as_str()).collect();
    assert_eq!(names, FILES, "the program and the bootstrap DLL");
    assert_eq!(avail.setup.as_ref().unwrap().0.name, setup_name(V));
    // and the build's own last check agrees
    let m = check::accepted(&out, V, &test_keys(), &release_assets(&out, V)).unwrap();
    assert_eq!(m.version, V);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A manifest of `V` with `files` and `setup`, signed with the test key, put in `out` (over the
/// one `build` wrote).
fn resign(out: &Path, m: &Manifest) {
    use ed25519_dalek::Signer;
    let bytes = serde_json::to_vec_pretty(m).unwrap();
    std::fs::write(out.join(MANIFEST), &bytes).unwrap();
    std::fs::write(out.join(SIGNATURE), hex(&test_key().sign(&bytes).to_bytes())).unwrap();
}

#[test]
fn what_1_0_16_refuses_the_build_refuses_too() {
    type Change = fn(&Path, &mut Manifest, &mut Value);
    let upper: Change = |_, m, _| m.files[0].sha256 = m.files[0].sha256.to_ascii_uppercase();
    let capital: Change = |out, m, rel| {
        // (the same file on disk: Windows' names don't care about case, 1.0.16's check does)
        m.files[0].name = "Sprawl.exe".into();
        let _ = out;
        rel["assets"].as_array_mut().unwrap().push(json!({"name": "Sprawl.exe", "browser_download_url": "https://github.com/x/Sprawl.exe"}));
    };
    let no_setup: Change = |_, m, _| m.setup = None;
    let setup_not_uploaded: Change = |out, _, rel| {
        std::fs::remove_file(out.join(setup_name(V))).unwrap();
        rel["assets"].as_array_mut().unwrap().retain(|a| a["name"] != setup_name(V).as_str());
    };
    let other_version: Change = |_, m, _| {
        m.version = "9.9.9".into();
        m.setup.as_mut().unwrap().name = setup_name("9.9.9");
    };
    let wrong_size: Change = |_, m, _| m.files[0].size += 1;
    let huge: Change = |out, _, _| {
        // the same signed list, padded past 1 MiB (JSON allows the spaces)
        let mut bytes = std::fs::read(out.join(MANIFEST)).unwrap();
        bytes.extend(std::iter::repeat_n(b' ', 1 << 20));
        std::fs::write(out.join(MANIFEST), &bytes).unwrap();
        use ed25519_dalek::Signer;
        std::fs::write(out.join(SIGNATURE), hex(&test_key().sign(&bytes).to_bytes())).unwrap();
    };
    let cases: [(&str, Change, bool); 7] = [
        ("an uppercase hash", upper, true),
        ("Sprawl.exe, not sprawl.exe", capital, false),
        ("no Setup entry", no_setup, true),
        ("Setup not uploaded", setup_not_uploaded, false),
        ("a manifest of another version", other_version, false),
        ("a size that doesn't match", wrong_size, true),
        ("a manifest over 1 MiB", huge, false),
    ];
    for (what, change, needs_unelevated) in cases {
        let dir = scratch("bad");
        let out = release_folder(&dir);
        let mut m: Manifest = serde_json::from_slice(&std::fs::read(out.join(MANIFEST)).unwrap()).unwrap();
        let mut rel = github_release(&out, V);
        let before = m.clone();
        change(&out, &mut m, &mut rel);
        if m != before {
            resign(&out, &m);
        }
        let assets: Vec<PathBuf> = rel["assets"].as_array().unwrap().iter().map(|a| out.join(a["name"].as_str().unwrap())).collect();
        assert!(check::accepted(&out, V, &test_keys(), &assets).is_err(), "the build took {what}");
        // 1.0.16's refusals of these come at staging or Setup's download, which an elevated run
        // never reaches
        if !needs_unelevated || unelevated() {
            assert!(one_oh_sixteen_takes(&rel, &out, &dir, &test_keys()).is_err(), "1.0.16 took {what}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_release_not_newer_than_1_0_16_is_never_offered() {
    let dir = scratch("old");
    let out = release_folder(&dir);
    let mut m: Manifest = serde_json::from_slice(&std::fs::read(out.join(MANIFEST)).unwrap()).unwrap();
    m.version = check::FLOOR.into();
    m.setup = Some(FileEntry { name: setup_name(check::FLOOR), ..m.setup.clone().unwrap() });
    resign(&out, &m);
    let rel = github_release(&out, check::FLOOR);
    assert!(offer(&rel, check::FLOOR, false, &test_keys(), &mut served(&out)).unwrap().is_none());
    assert!(check::accepted(&out, check::FLOOR, &test_keys(), &release_assets(&out, check::FLOOR)).unwrap_err().contains("not newer"));
    // and this release is newer, as 1.0.16 compares versions
    assert!(sprawl_install::newer(V, check::FLOOR));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The release `build` made, in `dist\v<version>`, taken by 1.0.16's updater with the real keys.
/// Run after `sprawl-release build`: `cargo test -p sprawl-release -- --ignored`.
#[test]
#[ignore]
fn the_built_release_is_taken_by_1_0_16s_updater() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let out = root.join("dist").join(format!("v{V}"));
    assert!(out.join(MANIFEST).is_file(), "no release in {}: run `sprawl-release build` first", out.display());
    let m = check::accepted(&out, V, &sprawl_install::PUBLIC_KEYS, &release_assets(&out, V)).unwrap();
    let program = std::fs::read(out.join(check::PROGRAM)).unwrap();
    check::check_program(&program, V).unwrap();
    let dir = scratch("built");
    let avail = one_oh_sixteen_takes(&github_release(&out, V), &out, &dir, &sprawl_install::PUBLIC_KEYS).unwrap();
    assert_eq!(avail.files.iter().map(|(f, _)| f.clone()).collect::<Vec<_>>(), m.files);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `verify`, `preflight` and `swap_in` above are 1.0.16's own: the non-test code of the files
/// that hold them is the same as at the `v1.0.16` tag (line endings aside). Needs git and the
/// tag (not in a shallow CI checkout, where it says so and passes).
#[test]
fn sprawl_install_is_1_0_16s_own_code() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let code = |s: &str| s.replace("\r\n", "\n").split("#[cfg(test)]").next().unwrap_or_default().to_string();
    for file in ["manifest.rs", "setup.rs", "recovery.rs"] {
        let path = format!("crates/sprawl-install/src/{file}");
        let then = std::process::Command::new("git").current_dir(&root).args(["show", &format!("v1.0.16:{path}")]).output();
        let then = match then {
            Ok(o) if o.status.success() => String::from_utf8(o.stdout).unwrap(),
            _ => {
                eprintln!("no v1.0.16 tag here (a shallow checkout?); {path} was not compared");
                return;
            }
        };
        let now = std::fs::read_to_string(root.join(&path)).unwrap();
        assert!(code(&now) == code(&then), "{path} changed since 1.0.16: the acceptance test above no longer runs 1.0.16's own code");
    }
}

/// Setup (`installer/sprawl.iss`) keeps what installed copies of 1.0.16 count on when they run
/// it to update: the same AppId (so the same installation and Apps entry, `Sprawl_is1`), the
/// same folder right inside Program Files (what makes a copy "for all users"), closing the
/// running copies, every program file, the name the manifest's Setup entry has, and starting
/// `sprawl.exe --from-setup` as the user after a silent update with `/RESTARTSPRAWL`.
#[test]
fn setup_keeps_what_1_0_16_counts_on() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let iss = std::fs::read_to_string(root.join("installer").join("sprawl.iss")).unwrap().replace("\r\n", "\n");
    let lines: Vec<&str> = iss.lines().map(str::trim).collect();
    for want in ["AppId=Sprawl", r"DefaultDirName={autopf}\Sprawl", "UsePreviousAppDir=no", "CloseApplications=yes", "PrivilegesRequired=admin", "OutputBaseFilename=Sprawl-Setup-{#AppVersion}"] {
        assert!(lines.contains(&want), "sprawl.iss lost {want}");
    }
    assert_eq!(setup_name("2.0.0"), "Sprawl-Setup-2.0.0.exe", "the manifest's Setup is the file Inno makes");
    for name in FILES {
        let source = format!(r#"Source: "{{#SourceDir}}\{name}"; DestDir: "{{app}}"; Flags: ignoreversion"#);
        assert!(lines.contains(&source.as_str()), "sprawl.iss doesn't install {name}");
    }
    let restart = r#"Filename: "{app}\sprawl.exe"; Parameters: "--from-setup"; Flags: nowait runasoriginaluser; Check: RestartWanted"#;
    assert!(lines.contains(&restart), "the restart after an update");
    assert!(iss.contains("Pos('/RESTARTSPRAWL', Uppercase(GetCmdTail))"));
    // the arguments an update runs Setup with (1.0.16's and 2.0's)
    for arg in ["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS", "/RESTARTSPRAWL"] {
        assert!(update_apply::SETUP_ARGS.split(' ').any(|a| a == arg), "{arg}");
    }
    assert!(!iss.contains("Windows App Runtime 1.8"), "2.0 needs no App Runtime: Setup doesn't speak of it");
}
