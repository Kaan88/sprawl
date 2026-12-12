//! Update discovery, shared by both front ends: looking for a newer release on GitHub, reading
//! its signed list of files, when a look is due, what a look says, and which version a user
//! has skipped. Applying an update (download, staging, Setup, restart) is the front end's.
//!
//! What is sent: a plain GET to api.github.com and GitHub's download hosts, with Sprawl's name
//! as the user agent. Nothing about the PC or its files. A release is offered only when its
//! list of files is signed by one of Sprawl's keys ([`sprawl_install::verify`]).

use std::time::{Duration, Instant};

use serde_json::Value;
use sprawl_advisor::llm::http;
use sprawl_install::{newer, verify, FileEntry, MANIFEST, PUBLIC_KEYS, REPO, SIGNATURE};

/// This version. Only debug builds accept the update-test override; production's floor is
/// always the compiled version, regardless of the process environment.
pub fn current() -> &'static str {
    #[cfg(not(debug_assertions))]
    { env!("CARGO_PKG_VERSION") }
    #[cfg(debug_assertions)]
    {
        static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        V.get_or_init(|| std::env::var("SPRAWL_PRETEND_VERSION").ok().filter(|v| sprawl_install::parse_version(v).is_some()).unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string()))
    }
}

#[cfg(all(test, not(debug_assertions)))]
#[test]
fn release_version_is_always_the_compiled_floor() {
    assert_eq!(current(), env!("CARGO_PKG_VERSION"));
}

/// Where releases and their files may come from (a download redirects to GitHub's storage).
/// The storage host has changed before, so any host under githubusercontent.com will do; the
/// signature and the hashes are what make a file trusted, not where it came from.
pub const HOSTS: [&str; 3] = ["api.github.com", "github.com", ".githubusercontent.com"];

/// How long the release's answer may take, and a file's download.
pub const LOOK_TIMEOUT: Duration = Duration::from_secs(20);
pub const FILE_TIMEOUT: Duration = Duration::from_secs(120);

/// How often a Sprawl left open looks again.
pub const AGAIN: Duration = Duration::from_secs(24 * 3600);

/// A release that is newer and signed: its version, notes, and the files and Setup it lists
/// with where to get each.
#[derive(Clone, Debug, PartialEq)]
pub struct Avail {
    pub version: String,
    pub notes: String,
    pub files: Vec<(FileEntry, String)>,
    /// The release's Setup and where to get it, when its signed list has one.
    pub setup: Option<(FileEntry, String)>,
}

/// The API answer, through the same redirect rules as a download (a renamed repository answers
/// with a redirect).
fn get_json(url: &str, permit: &mut dyn FnMut() -> Result<(), String>) -> Result<Value, String> {
    let headers = [("Accept", "application/vnd.github+json".to_string()), ("User-Agent", format!("Sprawl/{}", current()))];
    let body = http::download_checked(url, &HOSTS, &headers, 4 << 20, LOOK_TIMEOUT, permit)?;
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

/// Run `f`, turning a panic into an error, so a worker can always answer.
pub fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("something went wrong inside Sprawl".into()))
}

/// One of a release's files, at most `max` bytes.
pub fn fetch(url: &str, max: usize) -> Result<Vec<u8>, String> {
    fetch_checked(url, max, &mut || Ok(()))
}

pub fn fetch_checked(url: &str, max: usize, permit: &mut dyn FnMut() -> Result<(), String>) -> Result<Vec<u8>, String> {
    http::download_checked(url, &HOSTS, &[("User-Agent", format!("Sprawl/{}", current()))], max, FILE_TIMEOUT, permit)
}

/// Ask GitHub for the latest release; if it's newer (or `any`), fetch and check its signed
/// manifest. Blocks: run it on a worker, never on a window's thread.
pub fn check(any: bool) -> Result<Option<Avail>, String> {
    check_with_policy(any, &mut || {
        if crate::settings::Settings::load().offline() {
            return Err(sprawl_advisor::OFFLINE_MSG.into());
        }
        Ok(())
    })
}

pub fn check_with_policy(any: bool, permit: &mut dyn FnMut() -> Result<(), String>) -> Result<Option<Avail>, String> {
    let rel = get_json(&format!("https://api.github.com/repos/{REPO}/releases/latest"), permit)?;
    offer(&rel, current(), any, &PUBLIC_KEYS, &mut |url, max| fetch_checked(url, max, permit))
}

/// How a release's files are fetched: a URL and the most bytes to take.
pub type Fetcher<'a> = dyn FnMut(&str, usize) -> Result<Vec<u8>, String> + 'a;

/// What release `rel` (GitHub's answer) offers someone on `current`: None when it is not newer
/// (and not `any`), else the release once its manifest, fetched with `fetch`, verifies against
/// `keys` and says the release's own version.
pub fn offer(rel: &Value, current: &str, any: bool, keys: &[[u8; 32]], fetch: &mut Fetcher<'_>) -> Result<Option<Avail>, String> {
    let tag = rel["tag_name"].as_str().ok_or("the release has no version")?;
    let version = tag.trim_start_matches('v').to_string();
    if !newer(&version, current) && !(any && sprawl_install::parse_version(&version).is_some()) {
        return Ok(None);
    }
    let assets: Vec<(String, String)> = rel["assets"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| Some((x["name"].as_str()?.to_string(), x["browser_download_url"].as_str()?.to_string()))).collect())
        .unwrap_or_default();
    let url = |name: &str| assets.iter().find(|(n, _)| n == name).map(|(_, u)| u.clone()).ok_or(format!("the release has no {name}"));
    let manifest = fetch(&url(MANIFEST)?, 1 << 20)?;
    let sig = fetch(&url(SIGNATURE)?, 4 << 10)?;
    let m = verify(&manifest, &sig, keys)?;
    if m.version != version {
        return Err(format!("the release says {version} but its files say {}", m.version));
    }
    let files = m.files.into_iter().map(|f| url(&f.name).map(|u| (f, u))).collect::<Result<Vec<_>, _>>()?;
    let setup = match m.setup {
        Some(f) => Some((f.clone(), url(&f.name)?)),
        None => None,
    };
    let notes = rel["body"].as_str().unwrap_or("").to_string();
    Ok(Some(Avail { version, notes, files, setup }))
}

/// Plain text from the release notes (Markdown): bullets as dots, headings and emphasis bare.
pub fn plain(md: &str) -> String {
    md.lines()
        .map(|l| {
            let t = l.trim_end();
            let t = t.trim_start_matches('#').trim_start();
            let t = if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) { format!("\u{2022} {r}") } else { t.to_string() };
            t.replace("**", "").replace('`', "")
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// Whether the automatic update check may go out: only once the setup wizard has been
/// finished or skipped, so the welcome's "nothing that sends data is on unless you choose it"
/// holds until the user has seen the Network page (Astra R06). Help > Check for updates is
/// the user's own choice and isn't held.
pub fn auto_allowed(wizard_done: bool) -> bool {
    wizard_done
}

/// Whether an offered `version` stays quiet: the user skipped it, and this look was not asked
/// for from the Help menu.
pub fn skipped(skip: Option<&str>, version: &str, manual: bool) -> bool {
    !manual && skip == Some(version)
}

/// When looks are due: at start, once the setup wizard lets them, and a day after the last.
#[derive(Debug, Default)]
pub struct Schedule {
    /// When a Sprawl left open looks again (a day after the last look).
    next: Option<Instant>,
    /// The first start's automatic check waits for the setup wizard (whose Network page has
    /// the switch) to be finished or skipped: nothing goes out before the user has seen it.
    held: bool,
}

impl Schedule {
    /// The app has started: every start looks (a release since yesterday's look is offered at
    /// once), and the next look is a day on.
    pub fn start(&mut self, now: Instant) {
        self.next = Some(now + AGAIN);
    }

    /// At start, when no look is already being made for another reason (an update handed
    /// over): whether the automatic look goes now (`auto`: the switch is on, not offline).
    /// When it doesn't because the wizard is not done, it is held until the wizard is.
    pub fn first_look(&mut self, auto: bool, wizard_done: bool) -> bool {
        if auto {
            true
        } else {
            if !auto_allowed(wizard_done) {
                self.held = true;
            }
            false
        }
    }

    /// The wizard was finished or skipped: the held first look is due now.
    pub fn release(&mut self, now: Instant, wizard_done: bool) {
        if self.held && auto_allowed(wizard_done) {
            self.held = false;
            self.next = Some(now);
        }
    }

    /// A day after the last look, unless a release is already offered or a look is running
    /// (`idle` false): whether a look is due. The next one is a day on either way.
    pub fn due(&mut self, now: Instant, idle: bool) -> bool {
        if idle && self.next.is_some_and(|t| now >= t) {
            self.next = Some(now + AGAIN);
            return true;
        }
        false
    }

    pub fn held(&self) -> bool {
        self.held
    }

    /// When the next look is due, for a timer.
    pub fn next(&self) -> Option<Instant> {
        self.next
    }
}

/// Where releases are listed, for a message that sends the user there.
pub fn releases_page() -> String {
    format!("github.com/{REPO}/releases")
}

/// What the footer says while a look the user asked for runs.
pub const LOOKING: &str = "Looking for a newer Sprawl...";

/// What the footer says when a look the user asked for finds nothing newer.
pub fn latest_words(current: &str) -> String {
    format!("Sprawl {current} is the latest version.")
}

/// What the footer says when a look the user asked for fails.
pub fn manual_failed_words(why: &str) -> String {
    format!("Couldn't look for updates: {why}")
}

/// How many daily looks in a row may fail before Sprawl says so.
pub const QUIET_FAILS: u32 = 3;

/// What the footer says when the daily look has failed `fails` times (counted in the settings
/// file's `update_fails`): quiet once or twice (offline), then it says so.
pub fn daily_failed_words(fails: u32, why: &str) -> Option<String> {
    (fails >= QUIET_FAILS).then(|| format!("Sprawl couldn't look for updates the last {fails} times ({why}). Help > Check for Updates tries again."))
}

/// The offer's two heading lines: what is out, and what the user has.
pub fn offer_title(version: &str) -> String {
    format!("Sprawl {version} is out")
}

pub fn offer_sub(current: &str) -> String {
    format!("You have {current}. What's new:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::json;

    fn key() -> SigningKey {
        SigningKey::from_bytes(&[9u8; 32])
    }

    fn manifest(version: &str, with_setup: bool) -> String {
        let zeros = "0".repeat(64);
        let setup = if with_setup { format!(r#","setup":{{"name":"Sprawl-Setup-{version}.exe","sha256":"{zeros}","size":3}}"#) } else { String::new() };
        format!(r#"{{"version":"{version}","files":[{{"name":"sprawl.exe","sha256":"{zeros}","size":1}}]{setup}}}"#)
    }

    fn sign(m: &str) -> String {
        key().sign(m.as_bytes()).to_bytes().iter().map(|b| format!("{b:02x}")).collect()
    }

    fn release(tag: &str, with_setup: bool) -> Value {
        let mut assets = vec![
            json!({"name": MANIFEST, "browser_download_url": "https://github.com/x/sprawl-update.json"}),
            json!({"name": SIGNATURE, "browser_download_url": "https://github.com/x/sprawl-update.json.sig"}),
            json!({"name": "sprawl.exe", "browser_download_url": "https://github.com/x/sprawl.exe"}),
        ];
        if with_setup {
            let v = tag.trim_start_matches('v');
            assets.push(json!({"name": format!("Sprawl-Setup-{v}.exe"), "browser_download_url": "https://github.com/x/setup.exe"}));
        }
        json!({"tag_name": tag, "body": "## What's new\n- **Faster** scans\n- `Search` fix", "assets": assets})
    }

    /// The release's files as GitHub would serve them: `manifest` signed by `key()`.
    fn serve(m: String) -> impl FnMut(&str, usize) -> Result<Vec<u8>, String> {
        move |url, _| {
            if url.ends_with("sprawl-update.json") {
                Ok(m.clone().into_bytes())
            } else if url.ends_with(".sig") {
                Ok(sign(&m).into_bytes())
            } else {
                Err(format!("unexpected fetch of {url}"))
            }
        }
    }

    fn keys() -> [[u8; 32]; 1] {
        [key().verifying_key().to_bytes()]
    }

    #[test]
    fn a_newer_signed_release_is_offered_with_its_notes_and_files() {
        let m = manifest("2.0.0", true);
        let got = offer(&release("v2.0.0", true), "1.0.16", false, &keys(), &mut serve(m)).unwrap().unwrap();
        assert_eq!(got.version, "2.0.0");
        assert_eq!(plain(&got.notes), "What's new\n\u{2022} Faster scans\n\u{2022} Search fix");
        assert_eq!(got.files.len(), 1);
        assert_eq!(got.files[0].1, "https://github.com/x/sprawl.exe");
        assert_eq!(got.setup.unwrap().1, "https://github.com/x/setup.exe");
    }

    #[test]
    fn an_old_or_equal_release_is_not_offered_and_nothing_is_fetched() {
        let never = &mut |_: &str, _: usize| -> Result<Vec<u8>, String> { panic!("fetched for a release that is not newer") };
        for (tag, current) in [("v1.0.16", "1.0.16"), ("v1.0.15", "1.0.16"), ("v2.0.0", "2.0.0"), ("v1.0.16", "2.0.0")] {
            assert_eq!(offer(&release(tag, false), current, false, &keys(), never), Ok(None), "{tag} against {current}");
        }
    }

    #[test]
    fn a_two_oh_build_is_never_offered_one_oh_sixteen() {
        // 1.0.16 is what latest says until 2.0 is published; the port's own version is higher
        let never = &mut |_: &str, _: usize| -> Result<Vec<u8>, String> { panic!("fetched") };
        assert_eq!(offer(&release("v1.0.16", false), "2.0.0", false, &keys(), never), Ok(None));
        assert!(newer("2.0.0", "1.0.16"), "and 1.0.16 is offered 2.0.0");
    }

    #[test]
    fn any_takes_the_latest_even_when_it_is_this_version() {
        let m = manifest("1.0.16", false);
        let got = offer(&release("v1.0.16", false), "1.0.16", true, &keys(), &mut serve(m)).unwrap();
        assert_eq!(got.unwrap().version, "1.0.16");
        // but a tag that is no version is still refused
        let never = &mut |_: &str, _: usize| -> Result<Vec<u8>, String> { panic!("fetched") };
        assert_eq!(offer(&release("nightly", false), "1.0.16", true, &keys(), never), Ok(None));
    }

    #[test]
    fn a_release_not_signed_by_a_known_key_is_never_offered() {
        let m = manifest("2.0.0", false);
        let other = [[1u8; 32]];
        let err = offer(&release("v2.0.0", false), "1.0.16", false, &other, &mut serve(m)).unwrap_err();
        assert!(err.contains("signature"), "{err}");
    }

    #[test]
    fn a_manifest_changed_after_signing_is_never_offered() {
        let signed = manifest("2.0.0", false);
        let sig = sign(&signed);
        let changed = signed.replace("\"size\":1", "\"size\":2").into_bytes();
        let mut fetch = move |url: &str, _| if url.ends_with(".sig") { Ok(sig.clone().into_bytes()) } else { Ok(changed.clone()) };
        assert!(offer(&release("v2.0.0", false), "1.0.16", false, &keys(), &mut fetch).is_err());
    }

    #[test]
    fn a_release_whose_files_say_another_version_is_refused() {
        let m = manifest("1.9.0", false);
        let err = offer(&release("v2.0.0", false), "1.0.16", false, &keys(), &mut serve(m)).unwrap_err();
        assert_eq!(err, "the release says 2.0.0 but its files say 1.9.0");
    }

    #[test]
    fn a_release_missing_its_manifest_or_a_listed_file_is_refused() {
        let mut rel = release("v2.0.0", false);
        rel["assets"].as_array_mut().unwrap().retain(|a| a["name"] != "sprawl.exe");
        let err = offer(&rel, "1.0.16", false, &keys(), &mut serve(manifest("2.0.0", false))).unwrap_err();
        assert_eq!(err, "the release has no sprawl.exe");
        let mut rel = release("v2.0.0", false);
        rel["assets"].as_array_mut().unwrap().retain(|a| a["name"] != MANIFEST);
        let err = offer(&rel, "1.0.16", false, &keys(), &mut serve(manifest("2.0.0", false))).unwrap_err();
        assert_eq!(err, format!("the release has no {MANIFEST}"));
        assert_eq!(offer(&json!({"assets": []}), "1.0.16", false, &keys(), &mut serve(String::new())).unwrap_err(), "the release has no version");
    }

    #[test]
    fn a_fetch_failure_is_the_answer() {
        let mut down = |_: &str, _: usize| -> Result<Vec<u8>, String> { Err("the server answered 503".into()) };
        assert_eq!(offer(&release("v2.0.0", false), "1.0.16", false, &keys(), &mut down), Err("the server answered 503".into()));
    }

    #[test]
    fn a_skipped_version_stays_quiet_unless_asked_for() {
        assert!(skipped(Some("2.0.0"), "2.0.0", false));
        assert!(!skipped(Some("2.0.0"), "2.0.0", true), "Help > Check for Updates shows it again");
        assert!(!skipped(Some("2.0.0"), "2.0.1", false), "a newer version is offered again");
        assert!(!skipped(None, "2.0.0", false));
    }

    #[test]
    fn the_wizard_holds_the_first_look_and_its_end_lets_it_go() {
        assert!(!auto_allowed(false));
        assert!(auto_allowed(true));
        let t0 = Instant::now();
        let mut s = Schedule::default();
        s.start(t0);
        // the switch is on but the wizard is not done: auto is false (the caller asks both)
        assert!(!s.first_look(false, false));
        assert!(s.held());
        s.release(t0, false);
        assert!(s.held(), "still held while the wizard is not done");
        let later = t0 + Duration::from_secs(5);
        s.release(later, true);
        assert!(!s.held());
        assert_eq!(s.next(), Some(later), "the first look is due now");
        assert!(s.due(later, true));
    }

    #[test]
    fn a_switch_that_is_off_with_the_wizard_done_holds_nothing() {
        let mut s = Schedule::default();
        s.start(Instant::now());
        assert!(!s.first_look(false, true));
        assert!(!s.held());
        assert!(s.first_look(true, true));
    }

    #[test]
    fn a_look_is_due_a_day_after_the_last_and_not_while_busy() {
        let t0 = Instant::now();
        let mut s = Schedule::default();
        assert!(!s.due(t0 + AGAIN * 2, true), "nothing is due before the start");
        s.start(t0);
        assert!(!s.due(t0 + AGAIN - Duration::from_secs(1), true));
        assert!(!s.due(t0 + AGAIN, false), "a look running or a release offered holds it");
        assert!(s.due(t0 + AGAIN, true));
        assert_eq!(s.next(), Some(t0 + AGAIN * 2), "the next is a day on");
        assert!(!s.due(t0 + AGAIN, true));
    }

    #[test]
    fn the_daily_look_stays_quiet_twice_then_says_so() {
        assert_eq!(daily_failed_words(1, "x"), None);
        assert_eq!(daily_failed_words(2, "x"), None);
        assert_eq!(
            daily_failed_words(3, "offline").unwrap(),
            "Sprawl couldn't look for updates the last 3 times (offline). Help > Check for Updates tries again."
        );
    }

    #[test]
    fn the_words_are_1_0_16s() {
        assert_eq!(latest_words("1.0.16"), "Sprawl 1.0.16 is the latest version.");
        assert_eq!(manual_failed_words("no"), "Couldn't look for updates: no");
        assert_eq!(offer_title("2.0.0"), "Sprawl 2.0.0 is out");
        assert_eq!(offer_sub("1.0.16"), "You have 1.0.16. What's new:");
        assert_eq!(LOOKING, "Looking for a newer Sprawl...");
        assert_eq!(AGAIN, Duration::from_secs(86_400));
        assert_eq!(LOOK_TIMEOUT, Duration::from_secs(20));
    }

    #[test]
    fn a_panic_in_a_look_is_an_answer() {
        assert_eq!(guarded::<()>(|| panic!("x")), Err("something went wrong inside Sprawl".into()));
    }
}
