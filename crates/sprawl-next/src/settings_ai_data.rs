//! Local AI data actions. These do not go through the provider or its credentials.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action { OpenLog, ClearLog, Forget }

type Log = Option<(PathBuf, u64)>;

#[derive(Clone, Copy)]
pub struct LogIo {
    read: fn() -> std::io::Result<Log>,
    open: fn(&Path) -> std::io::Result<()>,
    clear: fn() -> std::io::Result<()>,
}

impl LogIo {
    pub const SYSTEM: Self = Self {
        read: read_log,
        open: crate::clean_flow::open_log,
        clear: sprawl_advisor::llm::clear_request_log,
    };

    #[cfg(test)]
    pub const FIXTURE: Self = Self {
        read: || Ok(None), open: |_| Ok(()), clear: || Ok(()),
    };

    pub fn describe(self) -> String {
        match (self.read)() {
            Ok(Some((_, bytes))) => crate::listing::size(bytes),
            Ok(None) => "The AI request log is empty.".into(),
            Err(e) => format!("Couldn't read the AI request log ({e})."),
        }
    }

    pub fn open(self) -> Result<String, String> {
        let opened = (self.read)().and_then(|file| {
            let Some((path, _)) = file else { return Ok(false); };
            (self.open)(&path)?;
            Ok(true)
        });
        match opened {
            Ok(true) => Ok("Opened the AI request log.".into()),
            Ok(false) => Ok("The AI request log is empty.".into()),
            Err(e) => Err(format!("Couldn't open the AI request log ({e}).")),
        }
    }

    pub fn clear(self) -> Result<String, String> {
        (self.clear)().map(|()| "Cleared the AI request log.".into())
            .map_err(|e| format!("Couldn't clear the AI request log ({e})."))
    }
}

fn read_log() -> std::io::Result<Log> {
    let path = sprawl_advisor::llm::request_log_path().ok_or_else(|| std::io::Error::other("the Advisor folder is unavailable"))?;
    match sprawl_core::local::file(&path, u64::MAX) {
        Ok(log) => Ok(Some((path, log.file.metadata()?.len()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub const UNAVAILABLE: &str = "AI data is unavailable in this run.";

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static OPENED: Cell<bool> = const { Cell::new(false) };
        static PRESENT: Cell<bool> = const { Cell::new(true) };
    }

    #[test]
    fn opening_and_clearing_the_log_use_only_the_local_data_operations() {
        let io = LogIo {
            read: || Ok(PRESENT.get().then(|| (PathBuf::from(r"C:\Fixture\requests.log"), 129))),
            open: |path| {
                assert_eq!(path, Path::new(r"C:\Fixture\requests.log"));
                OPENED.set(true);
                Ok(())
            },
            clear: || { PRESENT.set(false); Ok(()) },
        };
        assert!(io.open().unwrap().contains("Opened"));
        assert!(OPENED.get());
        assert!(io.clear().unwrap().contains("Cleared"));
        assert!(io.describe().contains("empty"));
        OPENED.set(false);
        assert!(io.open().unwrap().contains("empty"));
        assert!(!OPENED.get());
    }

    #[test]
    fn log_failures_are_reported_as_failures() {
        let io = LogIo {
            read: || Ok(Some((PathBuf::from(r"C:\Fixture\requests.log"), 129))),
            open: |_| Err(std::io::Error::other("editor unavailable")),
            clear: || Err(std::io::Error::other("file is in use")),
        };
        assert!(io.open().unwrap_err().contains("editor unavailable"));
        assert!(io.clear().unwrap_err().contains("file is in use"));
    }
}
