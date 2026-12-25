//! The process that is started: it runs the dock as a child and picks up after it. Whatever
//! happens to the dock, the taskbar comes back.

use crate::system::taskbar;
use std::time::{Duration, Instant};

/// Exit code by which the dock asks for a fresh start, after its settings changed.
pub const AGAIN: i32 = 10;

#[derive(Debug, PartialEq)]
pub enum Next {
    Stop,
    Start,
    StartLater,
}

/// What to do after the dock ended. `quick_deaths` counts crashes in a row soon after starting.
pub fn next(code: Option<i32>, ran: Duration, quick_deaths: &mut u32) -> Next {
    match code {
        Some(0) => Next::Stop,
        Some(AGAIN) => {
            *quick_deaths = 0;
            Next::Start
        }
        _ => {
            *quick_deaths = if ran > Duration::from_secs(60) { 1 } else { *quick_deaths + 1 };
            if *quick_deaths < 3 {
                Next::StartLater
            } else {
                Next::Stop
            }
        }
    }
}

pub fn run() {
    let Ok(exe) = std::env::current_exe() else { return };
    let mut quick_deaths = 0;
    loop {
        let started = Instant::now();
        let code = std::process::Command::new(&exe)
            .arg("--dock")
            .args(std::env::args().skip(1))
            .status()
            .ok()
            .and_then(|s| s.code());
        match next(code, started.elapsed(), &mut quick_deaths) {
            Next::Start => {}
            Next::Stop => break,
            Next::StartLater => {
                taskbar::give_back();
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
    taskbar::give_back();
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn quitting_stops_and_new_settings_restart_at_once() {
        let mut n = 2;
        assert_eq!(next(Some(0), S(5), &mut n), Next::Stop);
        assert_eq!(next(Some(AGAIN), S(1), &mut n), Next::Start);
        assert_eq!(n, 0);
    }

    #[test]
    fn gives_up_after_three_quick_crashes_only() {
        let mut n = 0;
        assert_eq!(next(Some(-1), S(1), &mut n), Next::StartLater);
        assert_eq!(next(None, S(1), &mut n), Next::StartLater);
        assert_eq!(next(Some(-1), S(1), &mut n), Next::Stop);
        let mut n = 0;
        for _ in 0..10 {
            assert_eq!(next(Some(-1), S(3600), &mut n), Next::StartLater);
        }
    }
}
