use crate::launcher::LauncherError;
use crate::process_io::{nonblocking, poll, remaining};
use std::{
    io::{self, Read},
    os::{fd::AsFd, unix::process::CommandExt},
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
/// receive a license acceptance. Merge stdout and stderr for diagnostics
/// without a second pipe that can fill up while we're reading the first.
pub(super) fn output(
    mut command: Command,
    deadline: Instant,
    failure: &'static str,
) -> Result<String, LauncherError> {
    let transport = |e: io::Error| LauncherError::Transport(e.to_string());
    remaining(deadline)?;
    let (mut reader, writer) = io::pipe().map_err(transport)?;
    nonblocking(reader.as_fd())?;
    let child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stderr(writer.try_clone().map_err(transport)?)
        .stdout(writer)
        .spawn()
        .map_err(transport)?;
    let mut child = BoundedChild(Some(child));
    drop(command);

    let mut data = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        remaining(deadline)?;
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) if data.len() + n <= MAX_OUTPUT => data.extend_from_slice(&buffer[..n]),
            Ok(_) => {
                return Err(LauncherError::Protocol(
                    "Android SDK output too large".into(),
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                poll(reader.as_fd(), libc::POLLIN, deadline)?;
            }
            Err(e) => return Err(transport(e)),
        }
    }
    loop {
        if let Some(status) = child.0.as_mut().unwrap().try_wait().map_err(transport)? {
            child.0.take(); // reaped; don't signal this PID
            return if status.success() {
                String::from_utf8(data)
                    .map_err(|_| LauncherError::Protocol("Android SDK output isn't UTF-8".into()))
            } else {
                Err(LauncherError::Provider(failure.into()))
            };
        }
        std::thread::sleep(remaining(deadline)?.min(Duration::from_millis(10)));
    }
}
