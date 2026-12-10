use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use sprawl_shell::search_query::{history_load_at, history_update_at};

struct BackgroundWindow(Child);

impl Drop for BackgroundWindow {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn presented_recovers_interrupted_history_opt_out() {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().join("target/round6/fixtures");
    std::fs::create_dir_all(&target).unwrap();
    let fixture = sprawl_core::local::OwnedDir::create_in(&target, "presented").unwrap();
    let roaming = fixture.path().join("roaming");
    let profile = roaming.join("Sprawl");
    let local = fixture.path().join("local");
    let scan = fixture.path().join("scan");
    for dir in [&profile, &local, &scan] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(profile.join("settings.ini"), "searchHistory=0\r\n").unwrap();
    let history = profile.join("searches.txt");
    history_update_at(&history, |h| {
        h.pin("pin");
        h.note("first");
        h.note("second");
    }).unwrap();

    let mut app = BackgroundWindow(Command::new(env!("CARGO_BIN_EXE_sprawl-next"))
        .env("APPDATA", &roaming)
        .env("LOCALAPPDATA", &local)
        .env("MDSHARED_BACKGROUND", "1")
        .arg(&scan)
        .spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let disk = history_load_at(&history);
        if disk.recent.is_empty() && disk.pinned == ["pin"] {
            break;
        }
        assert_eq!(app.0.try_wait().unwrap(), None, "background Sprawl exited before recovery");
        assert!(Instant::now() < deadline, "presented did not clear recents: {disk:?}");
        std::thread::sleep(Duration::from_millis(40));
    }
}
