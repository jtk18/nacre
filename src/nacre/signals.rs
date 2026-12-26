//! Stopping when asked to. Tests run in process groups of their own, so that
//! a timeout can end everything one started; but then Ctrl-C reaches only
//! nacre. While a [`Watch`] is held, the first SIGINT, SIGTERM or SIGHUP is
//! remembered instead of ending nacre, and the test runner passes it on.

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

const SIGNALS: [i32; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

static CAUGHT: AtomicI32 = AtomicI32::new(0);
static TIMES: AtomicUsize = AtomicUsize::new(0);

extern "C" fn note(sig: i32) {
    let _ = CAUGHT.compare_exchange(0, sig, Ordering::SeqCst, Ordering::SeqCst);
    TIMES.fetch_add(1, Ordering::SeqCst);
}

/// The signal that asked nacre to stop, if one has.
pub fn caught() -> Option<i32> {
    Some(CAUGHT.load(Ordering::SeqCst)).filter(|s| *s != 0)
}

/// Stop as if by this signal, which nacre noticed in some other way.
pub fn stop(sig: i32) {
    let _ = CAUGHT.compare_exchange(0, sig, Ordering::SeqCst, Ordering::SeqCst);
}

/// What people call a signal.
pub fn name(sig: i32) -> String {
    let known = [
        (libc::SIGHUP, "SIGHUP"),
        (libc::SIGINT, "SIGINT"),
        (libc::SIGQUIT, "SIGQUIT"),
        (libc::SIGILL, "SIGILL"),
        (libc::SIGTRAP, "SIGTRAP"),
        (libc::SIGABRT, "SIGABRT"),
        (libc::SIGBUS, "SIGBUS"),
        (libc::SIGFPE, "SIGFPE"),
        (libc::SIGKILL, "SIGKILL"),
        (libc::SIGSEGV, "SIGSEGV"),
        (libc::SIGPIPE, "SIGPIPE"),
        (libc::SIGALRM, "SIGALRM"),
        (libc::SIGTERM, "SIGTERM"),
        (libc::SIGUSR1, "SIGUSR1"),
        (libc::SIGUSR2, "SIGUSR2"),
        (libc::SIGXCPU, "SIGXCPU"),
    ];
    match known.iter().find(|(n, _)| *n == sig) {
        Some((_, name)) => name.to_string(),
        None => format!("signal {sig}"),
    }
}

/// Asked more than once: don't wait for anything.
pub fn insisted() -> bool {
    TIMES.load(Ordering::SeqCst) > 1
}

/// Puts the previous handlers back when dropped.
pub struct Watch(Vec<(i32, libc::sigaction)>);

pub fn watch() -> Watch {
    let mut old = Vec::new();
    for sig in SIGNALS {
        // SAFETY: the handler only touches atomics; the structs are plain
        // data that sigaction fills in or reads.
        unsafe {
            let mut was: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(sig, std::ptr::null(), &mut was) != 0
                || was.sa_sigaction == libc::SIG_IGN
            {
                continue; // ignored on purpose, by nohup say
            }
            let mut new: libc::sigaction = std::mem::zeroed();
            new.sa_sigaction = note as extern "C" fn(i32) as libc::sighandler_t;
            new.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut new.sa_mask);
            if libc::sigaction(sig, &new, std::ptr::null_mut()) == 0 {
                old.push((sig, was));
            }
        }
    }
    Watch(old)
}

impl Drop for Watch {
    fn drop(&mut self) {
        for (sig, was) in &self.0 {
            // SAFETY: `was` came from sigaction.
            unsafe { libc::sigaction(*sig, was, std::ptr::null_mut()) };
        }
    }
}

/// End nacre by the signal it caught, so that a shell or a CI system sees
/// what happened.
pub fn die(sig: i32) -> ! {
    // SAFETY: plain calls on our own process.
    unsafe {
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
    std::process::exit(128 + sig)
}

/// Print to stdout. When nobody reads that any more (`nacre test | head`),
/// stop as other programs do, but not before the tests have been stopped.
pub fn print(what: std::fmt::Arguments) {
    use std::io::Write;
    match std::io::stdout().write_fmt(what) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => stop(libc::SIGPIPE),
        Err(e) => panic!("failed printing to stdout: {e}"),
    }
}

/// `println!`, by way of [`print`].
#[macro_export]
macro_rules! say {
    ($($arg:tt)*) => {
        $crate::signals::print(format_args!("{}\n", format_args!($($arg)*)))
    };
}
