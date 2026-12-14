//! Observe launcher death across exec transitions that can clear PDEATHSIG.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::fd::FromRawFd;

pub(super) fn open_launcher_lifetime() -> File {
    // Capture our identity before the optional supervisors fork or exec.
    open_lifetime(rustix::process::getpid())
        .unwrap_or_else(|err| panic!("failed to open sandbox launcher pidfd: {err}"))
}

fn open_lifetime(pid: rustix::process::Pid) -> io::Result<File> {
    let fd = rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty())?;
    Ok(File::from(crate::proxy_lifecycle::move_fd_above_stdio(fd)?))
}

pub(super) fn take_launcher_lifetime(fd: libc::c_int) -> File {
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        panic!(
            "invalid sandbox launcher lifetime descriptor: {}",
            io::Error::last_os_error()
        );
    }
    // SAFETY: the launcher transferred this live descriptor, and the caller
    // checked that it is above stdio and distinct from the other handoffs.
    unsafe { File::from_raw_fd(fd) }
}

pub(super) struct LauncherWatch {
    launcher: File,
    bwrap_monitor: Option<File>,
    child_signal: File,
    blocked: libc::sigset_t,
    child_signal_was_blocked: bool,
}

impl LauncherWatch {
    pub(super) fn new(launcher: File, bwrap_monitor: Option<libc::pid_t>) -> Self {
        let bwrap_monitor = bwrap_monitor.map(|pid| {
            let pid = rustix::process::Pid::from_raw(pid)
                .unwrap_or_else(|| panic!("invalid Bubblewrap monitor PID: {pid}"));
            let lifetime = open_lifetime(pid)
                .unwrap_or_else(|err| panic!("failed to open Bubblewrap monitor pidfd: {err}"));
            // Replace Bubblewrap's immediate SIGKILL with a watch on the same
            // process so this supervisor can shut down the workload first.
            // No workload has been forked at this point.
            if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, 0) } < 0 {
                let err = io::Error::last_os_error();
                panic!("failed to clear sandbox supervisor parent-death signal: {err}");
            }
            assert_eq!(
                rustix::process::getppid(),
                Some(pid),
                "Bubblewrap monitor exited before workload startup"
            );
            lifetime
        });
        let mut blocked: libc::sigset_t = unsafe { std::mem::zeroed() };
        let mut previous: libc::sigset_t = unsafe { std::mem::zeroed() };
        // Block before forking or starting relay threads so only signalfd
        // consumes the supervisor's SIGCHLD notifications.
        unsafe {
            libc::sigemptyset(&mut blocked);
            libc::sigaddset(&mut blocked, libc::SIGCHLD);
            if libc::sigprocmask(libc::SIG_BLOCK, &blocked, &mut previous) < 0 {
                panic!(
                    "failed to block sandbox child notifications: {}",
                    io::Error::last_os_error()
                );
            }
        }
        let fd = unsafe { libc::signalfd(-1, &blocked, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK) };
        if fd < 0 {
            panic!(
                "failed to open sandbox child notifications: {}",
                io::Error::last_os_error()
            );
        }
        Self {
            launcher,
            bwrap_monitor,
            // SAFETY: signalfd returned a new owned descriptor.
            child_signal: unsafe { File::from_raw_fd(fd) },
            blocked,
            child_signal_was_blocked: unsafe { libc::sigismember(&previous, libc::SIGCHLD) } == 1,
        }
    }

    /// Return the next reaped child, or None when the launcher or monitor exits.
    pub(super) fn wait_for_child(&self) -> Option<(libc::pid_t, libc::c_int)> {
        loop {
            // Reap before blocking. Multiple children may share one SIGCHLD.
            let (pid, status) = reap_child(/*pid*/ -1, libc::WNOHANG);
            if pid > 0 {
                return Some((pid, status));
            }

            let mut events = [
                libc::pollfd {
                    fd: self.launcher.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: self.child_signal.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: self.bwrap_monitor.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            if unsafe { libc::poll(events.as_mut_ptr(), events.len() as libc::nfds_t, -1) } < 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                panic!("failed to observe sandbox lifetime: {err}");
            }
            let [launcher, child_signal, bwrap_monitor] = events;
            if launcher.revents != 0 || bwrap_monitor.revents != 0 {
                return None;
            }
            if child_signal.revents != 0 {
                let mut signal: libc::signalfd_siginfo = unsafe { std::mem::zeroed() };
                let result = unsafe {
                    libc::read(
                        self.child_signal.as_raw_fd(),
                        (&mut signal as *mut libc::signalfd_siginfo).cast(),
                        std::mem::size_of_val(&signal),
                    )
                };
                if result < 0 {
                    let err = io::Error::last_os_error();
                    if !matches!(err.raw_os_error(), Some(libc::EINTR | libc::EAGAIN)) {
                        panic!("failed to consume sandbox child notification: {err}");
                    }
                }
            }
        }
    }
}

impl Drop for LauncherWatch {
    fn drop(&mut self) {
        // Restore only SIGCHLD so the workload and the separate relay keep
        // the mask for forwarded signals selected by the caller.
        if !self.child_signal_was_blocked
            && unsafe { libc::sigprocmask(libc::SIG_UNBLOCK, &self.blocked, std::ptr::null_mut()) }
                < 0
        {
            panic!(
                "failed to restore sandbox child notifications: {}",
                io::Error::last_os_error()
            );
        }
    }
}

pub(super) fn wait_for_child(pid: libc::pid_t) -> (libc::pid_t, libc::c_int) {
    reap_child(pid, /*flags*/ 0)
}

fn reap_child(pid: libc::pid_t, flags: libc::c_int) -> (libc::pid_t, libc::c_int) {
    loop {
        let mut status = 0;
        let reaped = unsafe { libc::waitpid(pid, &mut status, flags) };
        if reaped >= 0 {
            return (reaped, status);
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::EINTR) {
            panic!("waitpid failed for child {pid}: {err}");
        }
    }
}
