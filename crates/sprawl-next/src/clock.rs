//! When this process was created, as Windows recorded it: the zero of `--time-first-paint`.
//!
//! The same clock as the WinUI front end's benchmark (`crates/sprawl/src/bench.rs`, `born`), so
//! the two numbers can be compared: both count the loader, the runtime's start and everything
//! before `main`, not only the program's own code.

use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[repr(C)]
#[derive(Default)]
struct FileTime {
    lo: u32,
    hi: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> isize;
    fn GetProcessTimes(p: isize, created: *mut FileTime, exited: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
}

/// The process's creation time (GetProcessTimes), as an `Instant` of this process's clock. When
/// Windows does not answer, the first call's own time (a start that then reads too short, and
/// [`known`] says so).
pub fn born() -> Instant {
    state().0
}

/// Whether [`born`] is the creation time Windows recorded.
pub fn known() -> bool {
    state().1
}

fn state() -> (Instant, bool) {
    static BORN: OnceLock<(Instant, bool)> = OnceLock::new();
    *BORN.get_or_init(|| {
        let now = Instant::now();
        let (mut c, mut e, mut k, mut u) = (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
        // SAFETY: the pseudo handle of this process is always valid, and the four pointers are
        // to locals of the size the call writes.
        if unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) } == 0 {
            return (now, false);
        }
        let created = (u64::from(c.hi) << 32) | u64::from(c.lo);
        // SystemTime::now is GetSystemTimePreciseAsFileTime: the same clock as the creation time
        let unix = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let now_ft = unix.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
        let age = Duration::from_nanos(now_ft.saturating_sub(created) * 100);
        (now.checked_sub(age).unwrap_or(now), true)
    })
}

/// Milliseconds from the process's creation to `at`.
pub fn ms(at: Instant) -> f64 {
    at.saturating_duration_since(born()).as_secs_f64() * 1000.0
}
