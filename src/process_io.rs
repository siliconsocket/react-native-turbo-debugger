//! Deadline-bound I/O for local provider subprocesses.

use crate::launcher::LauncherError;
use std::{
    io::{self, Read},
    os::fd::{AsFd, AsRawFd, BorrowedFd},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn transport(error: io::Error) -> LauncherError {
    LauncherError::Transport(error.to_string())
}

pub(crate) fn nonblocking(fd: BorrowedFd<'_>) -> Result<(), LauncherError> {
    // SAFETY: both fcntl commands use an open, borrowed descriptor and the
    // appropriate argument types.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
    {
        return Err(transport(io::Error::last_os_error()));
    }
    Ok(())
}

pub(crate) fn remaining(deadline: Instant) -> Result<Duration, LauncherError> {
    let duration = deadline.saturating_duration_since(Instant::now());
    if duration.is_zero() {
        Err(LauncherError::Timeout)
    } else {
        Ok(duration)
    }
}

pub(crate) fn poll(
    fd: BorrowedFd<'_>,
    events: libc::c_short,
    deadline: Instant,
) -> Result<(), LauncherError> {
    let mut entries = [libc::pollfd {
        fd: fd.as_raw_fd(),
        events,
        revents: 0,
    }];
    poll_fds(&mut entries, deadline)
}

pub(crate) fn poll_fds(
    entries: &mut [libc::pollfd],
    deadline: Instant,
) -> Result<(), LauncherError> {
    loop {
        let ms = remaining(deadline)?.as_millis().clamp(1, i32::MAX as u128) as i32;
        // SAFETY: `entries` is an initialized, writable array of pollfds.
        let result = unsafe { libc::poll(entries.as_mut_ptr(), entries.len() as libc::nfds_t, ms) };
        if result > 0 {
            return Ok(());
        }
        if result < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(transport(error));
            }
        }
    }
}

// Only the direct command is owned here. Do not signal simulators or other
// processes it may already have launched.
struct DirectChild(Child);

impl Drop for DirectChild {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(crate) fn output(
    command: &mut Command,
    timeout: Duration,
    max_bytes: usize,
    purpose: &str,
) -> Result<Vec<u8>, LauncherError> {
    let deadline = Instant::now() + timeout;
    let transport = |error: io::Error| LauncherError::Transport(format!("{purpose}: {error}"));
    let mut child = DirectChild(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(transport)?,
    );
    let mut stdout = child.0.stdout.take().expect("piped stdout");
    nonblocking(stdout.as_fd())?;
    let mut output = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        remaining(deadline)?;
        match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(size) if output.len() + size <= max_bytes => {
                output.extend_from_slice(&chunk[..size])
            }
            Ok(_) => {
                return Err(LauncherError::Protocol(format!(
                    "{purpose}: output exceeded limit"
                )));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                poll(stdout.as_fd(), libc::POLLIN, deadline)?;
            }
            Err(error) => return Err(transport(error)),
        }
    }
    loop {
        let wait = remaining(deadline)?;
        if let Some(status) = child.0.try_wait().map_err(transport)? {
            return if status.success() {
                Ok(output)
            } else {
                Err(LauncherError::Provider(format!(
                    "{purpose} exited with {status}"
                )))
            };
        }
        std::thread::sleep(wait.min(Duration::from_millis(10)));
    }
}
