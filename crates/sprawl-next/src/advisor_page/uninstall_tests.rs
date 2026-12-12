use super::*;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use sprawl_advisor::facts::{App, AppKind, Uninstall};
use sprawl_core::local;

#[derive(Debug, PartialEq)]
enum Call {
    Setting,
    Permission(String),
    Ask(Option<isize>, String, String, String),
    Open(String),
    Copy(String),
    Launch(PathBuf, Vec<String>),
}

#[derive(Default)]
enum DuringQuestion {
    #[default]
    Nothing,
    RevokePermission,
    ReplaceSetting(PathBuf),
    CheckHold(PathBuf),
    RedirectReopen(PathBuf),
}

#[derive(Default)]
struct Fake {
    calls: Vec<Call>,
    setting: String,
    elevated: Option<bool>,
    permission: bool,
    yes: bool,
    change: DuringQuestion,
    reopen_as: Option<PathBuf>,
    fail_launch: bool,
}

thread_local! {
    static FAKE: RefCell<Fake> = RefCell::new(Fake::default());
}

fn recording<T>(f: impl FnOnce(&mut Fake) -> T) -> T {
    FAKE.with(|state| f(&mut state.borrow_mut()))
}

fn take_calls() -> Vec<Call> {
    recording(|f| std::mem::take(&mut f.calls))
}

fn assert_held(path: &Path) {
    const SHARING_VIOLATION: i32 = 32;
    let write = std::fs::OpenOptions::new().write(true).open(path).unwrap_err();
    let delete = std::fs::OpenOptions::new().access_mode(local::DELETE).open(path).unwrap_err();
    assert_eq!(write.raw_os_error(), Some(SHARING_VIOLATION), "write access");
    assert_eq!(delete.raw_os_error(), Some(SHARING_VIOLATION), "delete access");
}

fn question(owner: Option<isize>, title: &str, text: &str, action: &str) -> bool {
    recording(|f| {
        f.calls.push(Call::Ask(owner, title.into(), text.into(), action.into()));
        match std::mem::take(&mut f.change) {
            DuringQuestion::Nothing => {}
            DuringQuestion::RevokePermission => f.permission = false,
            DuringQuestion::ReplaceSetting(path) => f.setting = path.display().to_string(),
            DuringQuestion::CheckHold(path) => assert_held(&path),
            DuringQuestion::RedirectReopen(path) => f.reopen_as = Some(path),
        }
        f.yes
    })
}

const IO: advisor_uninstall::Io = advisor_uninstall::Io {
    setting: || recording(|f| {
        f.calls.push(Call::Setting);
        f.setting.clone()
    }),
    elevated: || recording(|f| f.elevated.ok_or_else(|| io::Error::other("no token"))),
    permission: |key| recording(|f| {
        f.calls.push(Call::Permission(key.into()));
        f.permission
    }),
    open: |target: &Uninstall| recording(|f| {
        f.calls.push(Call::Open(target.address()));
        Ok(())
    }),
    copy: |name| recording(|f| {
        f.calls.push(Call::Copy(name.into()));
        true
    }),
    hold: |path| {
        let redirect = recording(|f| f.reopen_as.clone());
        advisor_uninstall::HeldExecutable::open(redirect.as_deref().unwrap_or(path))
    },
    launch: |path, arguments| recording(|f| {
        assert_held(path);
        f.calls.push(Call::Launch(path.to_path_buf(), arguments.to_vec()));
        if f.fail_launch { Err(io::Error::other("fixture launch failure")) } else { Ok(()) }
    }),
};

const APP: &str = "-old \"Deluxe\" & Tools";

fn advisor(kind: AppKind, configured: Option<&Path>) -> AdvisorPage {
    let mut finding = green("unused");
    finding.remedy = Remedy::Uninstall;
    finding.owner = Some(APP.into());
    finding.action = None;
    let mut pg = page(vec![finding]);
    let app = App {
        name: APP.into(),
        publisher: Some("--publisher value".into()),
        kind,
        locations: vec![r"C:\Program Files\App\".into(), r"D:\Steam\steamapps\shadercache\421".into()],
        last_used: None,
        how_to_remove: String::new(),
    };
    let report = pg.report.as_mut().unwrap();
    report.apps.push(app.name.clone());
    report.uninstall.push(app.uninstall());
    report.handoff.push(app.handoff_args());
    pg.sel = pg.pick_of(Row::Finding(0));
    pg.owner = Some(42);
    pg.question = question;
    pg.uninstall_io = IO;
    let mut settings = Settings::default();
    if let Some(path) = configured {
        settings.set("uninstaller", path.display());
    }
    pg.apply_settings(&settings);
    recording(|f| *f = Fake { setting: pg.uninstaller.clone(), ..Fake::default() });
    pg
}

fn press_action(pg: &mut AdvisorPage) {
    let hit = Hit::Uninstall(pg.sel.clone().unwrap(), pg.uninstall_action().unwrap());
    drawn(pg, 1360.0, 860.0, false);
    let button = hit_rect(pg, &hit).expect("button drawn in the finding's details");
    press_at(pg, button, 1);
    release_at(pg, button);
}

#[test]
fn installed_apps_opens_and_copies_only_the_app_name() {
    let mut pg = advisor(AppKind::Installed, None);
    assert_eq!(pg.uninstall_action().unwrap().label(), "Open Installed apps…");
    press_action(&mut pg);
    assert_eq!(take_calls(), [Call::Open("ms-settings:appsfeatures".into()), Call::Copy(APP.into())]);
    assert!(pg.note.unwrap().contains("the name is copied"));
}

#[test]
fn steam_opens_its_uninstall_screen_without_copying_or_running_a_program() {
    let mut pg = advisor(AppKind::Steam, Some(Path::new("relative.exe")));
    assert_eq!(pg.uninstall_action().unwrap().label(), "Open Steam's uninstall…");
    press_action(&mut pg);
    assert_eq!(take_calls(), [Call::Open("steam://uninstall/421".into())]);
    assert!(pg.note.unwrap().contains("Steam asks before uninstalling"));
}

#[test]
fn a_configured_uninstaller_takes_precedence_and_receives_separate_arguments_after_yes() {
    let scratch = Scratch::new("uninstaller-args");
    let exe = scratch.file("My uninstaller.exe", b"fixture only");
    let mut pg = advisor(AppKind::Steam, Some(&exe));
    assert_eq!(pg.uninstall_action().unwrap().label(), "Hand to My uninstaller…");
    recording(|f| {
        f.elevated = Some(true);
        f.permission = true;
        f.yes = true;
        f.change = DuringQuestion::CheckHold(exe.clone());
    });
    press_action(&mut pg);
    assert_eq!(take_calls(), [
        Call::Setting,
        Call::Permission("adminHandOff".into()),
        Call::Ask(Some(42), "Uninstall".into(), format!("Hand {APP} to this program?\n\n{}", exe.display()), "Hand it over".into()),
        Call::Setting,
        Call::Permission("adminHandOff".into()),
        Call::Launch(exe, [
            "--sprawl-uninstall",
            "--name=-old \"Deluxe\" & Tools",
            "--kind=steam",
            "--publisher=--publisher value",
            "--steam-id=421",
            r"--folder=C:\Program Files\App\",
            r"--folder=D:\Steam\steamapps\shadercache\421",
        ].map(String::from).to_vec()),
    ]);
    assert!(pg.note.unwrap().ends_with("is handed to My uninstaller."));
}

#[test]
fn the_permission_must_be_on_if_elevated_or_unknown_and_no_cancels() {
    let scratch = Scratch::new("uninstaller-elevation");
    let exe = scratch.file("uninstaller.exe", b"fixture only");
    let mut pg = advisor(AppKind::Epic, Some(&exe));
    for elevated in [None, Some(true)] {
        recording(|f| f.elevated = elevated);
        press_action(&mut pg);
        assert_eq!(take_calls(), [Call::Setting, Call::Permission("adminHandOff".into())]);
        assert!(pg.note.as_deref().unwrap().contains("Settings under Scanning"));
    }
    recording(|f| f.elevated = Some(false));
    press_action(&mut pg);
    assert!(matches!(take_calls().as_slice(), [Call::Setting, Call::Permission(_), Call::Ask(..)]));
    assert!(pg.note.is_none());

    recording(|f| {
        f.yes = true;
        f.fail_launch = true;
    });
    press_action(&mut pg);
    assert!(matches!(take_calls().last(), Some(Call::Launch(path, _)) if path == &exe));
    assert!(pg.note.unwrap().contains("Your uninstaller didn't start: fixture launch failure"));
}

#[test]
fn permission_and_setting_changes_during_confirmation_prevent_launch() {
    let scratch = Scratch::new("uninstaller-recheck");
    let exe = scratch.file("uninstaller.exe", b"fixture only");
    let other = scratch.file("other.exe", b"fixture only");
    for (change, checked_permission) in [
        (DuringQuestion::RevokePermission, true),
        (DuringQuestion::ReplaceSetting(other), false),
    ] {
        let mut pg = advisor(AppKind::Installed, Some(&exe));
        recording(|f| {
            f.permission = true;
            f.yes = true;
            f.change = change;
        });
        press_action(&mut pg);
        let calls = take_calls();
        assert!(matches!(&calls[..4], [Call::Setting, Call::Permission(_), Call::Ask(..), Call::Setting]));
        let after_path = if checked_permission { vec![Call::Permission("adminHandOff".into())] } else { vec![] };
        assert_eq!(&calls[4..], after_path);
        assert!(pg.note.is_some());
    }
}

#[test]
fn a_different_file_resolved_at_recheck_prevents_launch() {
    let scratch = Scratch::new("uninstaller-replaced");
    let exe = scratch.file("uninstaller.exe", b"original");
    let replacement = scratch.file("replacement.exe", b"replacement");
    let mut pg = advisor(AppKind::Installed, Some(&exe));
    // Simulate a name resolving to a different file after the question. The original
    // file is held, so replacing it directly would fail with a sharing violation.
    recording(|f| {
        f.permission = true;
        f.yes = true;
        f.change = DuringQuestion::RedirectReopen(replacement);
    });
    press_action(&mut pg);
    assert!(matches!(take_calls().as_slice(), [Call::Setting, Call::Permission(_), Call::Ask(..), Call::Setting]));
    assert_eq!(pg.note.as_deref(), Some("The uninstaller changed while the question was open."));
}

#[test]
fn a_failed_open_before_or_after_confirmation_prevents_launch() {
    let scratch = Scratch::new("uninstaller-open");
    let exe = scratch.file("uninstaller.exe", b"fixture only");
    let mut pg = advisor(AppKind::Installed, Some(&exe));
    recording(|f| {
        f.permission = true;
        f.yes = true;
    });
    let writer = std::fs::OpenOptions::new().write(true).open(&exe).unwrap();
    press_action(&mut pg);
    assert_eq!(take_calls(), [Call::Setting, Call::Permission("adminHandOff".into())]);
    assert!(pg.note.as_deref().unwrap().starts_with("Couldn't verify the uninstaller."));
    drop(writer);

    recording(|f| f.change = DuringQuestion::RedirectReopen(exe.with_file_name("missing.exe")));
    press_action(&mut pg);
    assert!(matches!(take_calls().as_slice(), [Call::Setting, Call::Permission(_), Call::Ask(..), Call::Setting]));
    assert_eq!(pg.note.as_deref(), Some("The uninstaller changed while the question was open."));
}

#[test]
fn only_an_uninstall_finding_offers_handoff_and_missing_app_arguments_prevent_launch() {
    let scratch = Scratch::new("uninstaller-finding");
    let exe = scratch.file("uninstaller.exe", b"fixture only");
    let mut pg = advisor(AppKind::Epic, None);
    assert!(pg.uninstall_action().is_none(), "Epic has no built-in destination");
    let mut settings = Settings::default();
    settings.set("uninstaller", exe.display());
    pg.apply_settings(&settings);
    recording(|f| {
        f.setting = exe.display().to_string();
        f.elevated = Some(false);
        f.yes = true;
    });
    pg.report.as_mut().unwrap().handoff.clear();
    press_action(&mut pg);
    assert!(matches!(take_calls().last(), Some(Call::Permission(_))));
    pg.report.as_mut().unwrap().findings[0].remedy = Remedy::Info;
    assert!(pg.uninstall_action().is_none(), "an ordinary finding owned by the app");
}
