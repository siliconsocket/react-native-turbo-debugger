use crate::launcher::LauncherError;
use crate::process_io::{nonblocking, poll_fds, remaining};
use std::{
    io::{self, Read},
    os::{
        fd::{AsFd, AsRawFd},
        unix::process::CommandExt,
    },
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const MAX_OUTPUT: usize = 2 * 1024 * 1024;

struct BoundedChild(Option<Child>);

impl Drop for BoundedChild {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            // Each bounded command has its own group. The direct child hasn't
            // been reaped, so its group ID cannot have been reused.
            unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
            let _ = child.wait();
        }
    }
}

/// Direct command, no terminal or input. In particular, sdkmanager can't
/// receive a license acceptance. Keep stderr in the output for callers that
/// check SDK warnings or require an exact console reply.
pub(super) fn output(
    command: Command,
    deadline: Instant,
    failure: &'static str,
) -> Result<String, LauncherError> {
    bounded_output(command, deadline, failure, false)
}

/// Only list-device has a stdout-only protocol. Its stderr may contain SDK
/// diagnostics even on success; drain it within the same bounds but don't parse it.
pub(super) fn list_device_output(
    mut command: Command,
    deadline: Instant,
) -> Result<String, LauncherError> {
    command.args(["list", "device"]);
    bounded_output(
        command,
        deadline,
        "Android hardware profile listing failed",
        true,
    )
}

fn bounded_output(
    mut command: Command,
    deadline: Instant,
    failure: &'static str,
    split_stderr: bool,
) -> Result<String, LauncherError> {
    let transport = |e: io::Error| LauncherError::Transport(e.to_string());
    remaining(deadline)?;
    let (stdout, stdout_writer) = io::pipe().map_err(transport)?;
    nonblocking(stdout.as_fd())?;
    let (stderr, stderr_writer) = if split_stderr {
        let (reader, writer) = io::pipe().map_err(transport)?;
        nonblocking(reader.as_fd())?;
        (Some(reader), writer)
    } else {
        (None, stdout_writer.try_clone().map_err(transport)?)
    };
    let child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stderr(stderr_writer)
        .stdout(stdout_writer)
        .spawn()
        .map_err(transport)?;
    let mut child = BoundedChild(Some(child));
    drop(command);

    let mut readers = [Some(stdout), stderr];
    let mut entries = readers.each_ref().map(|reader| libc::pollfd {
        fd: reader.as_ref().map_or(-1, AsRawFd::as_raw_fd),
        events: libc::POLLIN,
        revents: 0,
    });
    let mut retained = Vec::new();
    let mut bytes_read = 0;
    let mut buffer = [0; 8192];
    while entries.iter().any(|entry| entry.fd >= 0) {
        poll_fds(&mut entries, deadline)?;
        // One bounded read per ready stream each round, even if one is chatty.
        for (index, (reader, entry)) in readers.iter_mut().zip(&mut entries).enumerate() {
            if entry.revents == 0 {
                continue;
            }
            let reader = reader.as_mut().expect("polled output pipe");
            match reader.read(&mut buffer) {
                Ok(0) => entry.fd = -1, // stop polling this pipe after EOF
                Ok(n) => {
                    bytes_read += n;
                    if bytes_read > MAX_OUTPUT {
                        return Err(LauncherError::Protocol(
                            "Android SDK output too large".into(),
                        ));
                    }
                    if index == 0 {
                        retained.extend_from_slice(&buffer[..n]);
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) => {}
                Err(e) => return Err(transport(e)),
            }
        }
    }
    // Until every pipe reaches EOF, a descendant may still hold a writer.
    // Keep the group leader unreaped so error/timeout cleanup can signal safely.
    loop {
        let wait = remaining(deadline)?;
        if let Some(status) = child.0.as_mut().unwrap().try_wait().map_err(transport)? {
            child.0.take(); // reaped; don't signal this PID
            return if status.success() {
                String::from_utf8(retained)
                    .map_err(|_| LauncherError::Protocol("Android SDK output isn't UTF-8".into()))
            } else {
                Err(LauncherError::Provider(failure.into()))
            };
        }
        std::thread::sleep(wait.min(Duration::from_millis(10)));
    }
}
