//! Actions offered on an Advisor uninstall finding, as in 1.0.16.

use std::{fs::OpenOptions, io};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use sprawl_advisor::{facts::Uninstall, Finding, Remedy};
use sprawl_core::local;
use sprawl_shell::{advisor_report::Report, settings::Settings};

pub const PERMISSION: &str = "adminHandOff";

#[derive(Clone, Debug, PartialEq)]
pub struct Handoff {
    app: String,
    destination: Destination,
}

#[derive(Clone, Debug, PartialEq)]
enum Destination {
    BuiltIn(Uninstall),
    Configured(PathBuf),
}

/// At runtime the release accepts an absolute path to an existing file. Settings uses
/// wizard_logic::uninstaller_path to validate new edits as .exe files.
fn configured_path(value: &str) -> Option<PathBuf> {
    let path = Path::new(value.trim());
    (path.is_absolute() && path.is_file()).then(|| path.to_path_buf())
}

fn program_name(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

pub(super) struct HeldExecutable {
    _file: local::LocalFile,
    identity: (u64, u128),
}

impl HeldExecutable {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        // Command can append an extension or route a batch file to a shell.
        if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) {
            return Err(io::Error::other("Expected an .exe file"));
        }
        // Hold the file without write/delete sharing and pin its plain local parent chain.
        let file = local::file(path, u64::MAX)?;
        let identity = local::full_identity(&file.file)?;
        // Check the exact spelling passed to Command as well as the pinned path.
        let named = OpenOptions::new().read(true).share_mode(local::SHARE_READ).open(path)?;
        if local::full_identity(&named)? != identity {
            return Err(io::Error::other("The launch path resolved to a different file"));
        }
        Ok(Self { _file: file, identity })
    }
}

impl Handoff {
    pub fn for_finding(finding: &Finding, report: &Report, configured: &str) -> Option<Self> {
        if finding.remedy != Remedy::Uninstall {
            return None;
        }
        let app = finding.owner.as_ref()?;
        let destination = if let Some(path) = configured_path(configured) {
            Destination::Configured(path)
        } else {
            let index = report.apps.iter().position(|name| name == app)?;
            Destination::BuiltIn(report.uninstall.get(index)?.clone()?)
        };
        Some(Self { app: app.clone(), destination })
    }

    pub fn label(&self) -> String {
        match &self.destination {
            Destination::BuiltIn(Uninstall::Settings) => "Open Installed apps…".into(),
            Destination::BuiltIn(Uninstall::Steam(_)) => "Open Steam's uninstall…".into(),
            Destination::Configured(path) => format!("Hand to {}…", program_name(path)),
        }
    }

    pub fn run(&self, report: &Report, owner: Option<isize>, ask: fn(Option<isize>, &str, &str, &str) -> bool, io: Io) -> Option<String> {
        let app = &self.app;
        let path = match &self.destination {
            Destination::BuiltIn(how) => return Some(open_destination(how, app, io)),
            Destination::Configured(path) => path,
        };
        if configured_path(&(io.setting)()).as_ref() != Some(path) {
            return Some("The uninstaller changed. Open the finding again to check it.".into());
        }
        if !io.allowed() {
            return Some(REFUSED.into());
        }
        let Ok(executable) = (io.hold)(path) else {
            return Some("Couldn't verify the uninstaller. Choose a local .exe file in Settings.".into());
        };
        let text = format!("Hand {app} to this program?\n\n{}", path.display());
        if !ask(owner, "Uninstall", &text, "Hand it over") {
            return None;
        }
        // The file, the saved path and the HKLM switch can change while the question is open.
        if configured_path(&(io.setting)()).as_ref() != Some(path) {
            return Some(CHANGED.into());
        }
        let Ok(current) = (io.hold)(path) else {
            return Some(CHANGED.into());
        };
        if current.identity != executable.identity {
            return Some(CHANGED.into());
        }
        if !io.allowed() {
            return Some(REFUSED.into());
        }
        let index = report.apps.iter().position(|name| name == app)?;
        let args = report.handoff.get(index).filter(|args| !args.is_empty())?;
        let launched = (io.launch)(path, args);
        drop((executable, current));
        Some(match launched {
            Ok(()) => format!("{app} is handed to {}.", program_name(path)),
            Err(e) => format!("Your uninstaller didn't start: {e}"),
        })
    }
}

const REFUSED: &str = "To hand an app over while Sprawl runs as administrator, allow it in Settings under Scanning. Or open your uninstaller yourself.";
const CHANGED: &str = "The uninstaller changed while the question was open.";

fn open_destination(how: &Uninstall, app: &str, io: Io) -> String {
    let opened = (io.open)(how);
    match how {
        Uninstall::Settings => {
            let copied = (io.copy)(app);
            match (opened, copied) {
                (Ok(()), true) => format!("Installed apps is open. Search for {app} (the name is copied)."),
                (Ok(()), false) => format!("Installed apps is open. Type {app} in search. Sprawl couldn't copy the name."),
                (Err(e), true) => format!("Couldn't open Installed apps: {e}. The app name is copied."),
                (Err(e), false) => format!("Couldn't open Installed apps: {e}. Search for {app} in Windows Settings."),
            }
        }
        Uninstall::Steam(_) => match opened {
            Ok(()) => format!("Steam asks before uninstalling {app}."),
            Err(e) => format!("Couldn't open Steam's uninstall screen: {e}"),
        },
    }
}

#[derive(Clone, Copy)]
pub struct Io {
    pub setting: fn() -> String,
    pub elevated: fn() -> io::Result<bool>,
    pub permission: fn(&str) -> bool,
    pub open: fn(&Uninstall) -> io::Result<()>,
    pub copy: fn(&str) -> bool,
    pub(super) hold: fn(&Path) -> io::Result<HeldExecutable>,
    pub launch: fn(&Path, &[String]) -> io::Result<()>,
}

impl Io {
    pub const SYSTEM: Self = Self {
        setting: || Settings::load().get("uninstaller").unwrap_or_default().to_owned(),
        elevated: sprawl_core::elevation,
        permission: sprawl_shell::admin_store::get,
        open: open_in_explorer,
        copy: mdshared_ui::platform::set_clipboard_text,
        hold: HeldExecutable::open,
        launch: |path, args| Command::new(path).args(args).spawn().map(|_| ()),
    };

    fn allowed(self) -> bool {
        let elevated = (self.elevated)().unwrap_or(true);
        let allowed = (self.permission)(PERMISSION);
        !elevated || allowed
    }
}

fn open_in_explorer(how: &Uninstall) -> io::Result<()> {
    // The raw argument is a fixed settings address or a Steam address ending in digits.
    if let Uninstall::Steam(id) = how {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid Steam app ID"));
        }
    }
    Command::new(crate::explorer()).raw_arg(how.address()).spawn().map(|_| ())
}
