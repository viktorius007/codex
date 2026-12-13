//! Observe launcher death across exec transitions that can clear PDEATHSIG.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::fd::FromRawFd;

pub(super) fn open_launcher_lifetime() -> File {
    // Capture our identity before the optional supervisors fork or exec.
    let fd = rustix::process::pidfd_open(
        rustix::process::getpid(),
        rustix::process::PidfdFlags::empty(),
    )
    .map_err(io::Error::from)
    .and_then(crate::proxy_lifecycle::move_fd_above_stdio)
    .unwrap_or_else(|err| panic!("failed to open sandbox launcher pidfd: {err}"));
    File::from(fd)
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
    child_signal: File,
    blocked: libc::sigset_t,
    child_signal_was_blocked: bool,
}

impl LauncherWatch {
    pub(super) fn new(launcher: File) -> Self {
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
            // SAFETY: signalfd returned a new owned descriptor.
            child_signal: unsafe { File::from_raw_fd(fd) },
            blocked,
            child_signal_was_blocked: unsafe { libc::sigismember(&previous, libc::SIGCHLD) } == 1,
        }
    }

    /// Return the next reaped child, or None when the launcher has exited.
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
            ];
            if unsafe { libc::poll(events.as_mut_ptr(), events.len() as libc::nfds_t, -1) } < 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                panic!("failed to observe sandbox launcher: {err}");
            }
            if events[0].revents != 0 {
                return None;
            }
            if events[1].revents != 0 {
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
