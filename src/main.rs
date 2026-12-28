//! ccstatusline - Ultra-fast statusline renderer for Claude Code
//!
//! A Rust implementation of ccstatusline that renders the Claude Code
//! statusline with parallel custom command execution.
//!
//! Usage:
//!   echo '{"model":{"id":"claude-opus-4"}}' | ccstatusline
//!
//! Performance target: <50ms for full render including custom commands

mod config;
mod render;
mod types;
mod widgets;

use anyhow::{Context, Result};
use serde::de::IgnoredAny;
use std::fs::File;
use std::io::{self, ErrorKind, IsTerminal, Read};
use std::os::fd::{AsFd, AsRawFd};
use std::time::{Duration, Instant};

/// The longest wait for the input, counted from the first attempt to read it
const INPUT_WAIT: Duration = Duration::from_secs(1);

/// What the bytes read so far start with
enum Start<'a> {
    /// A whole JSON object
    Object(&'a str),
    /// Nothing yet, or an object that more bytes may complete
    Unfinished,
    /// Something that no further bytes can turn into an object
    Other,
}

fn start_of(bytes: &[u8]) -> Start<'_> {
    let Some(at) = bytes.iter().position(|b| !b" \t\r\n".contains(b)) else {
        return Start::Unfinished;
    };
    let bytes = &bytes[at..];
    if bytes[0] != b'{' {
        return Start::Other;
    }

    let mut values = serde_json::Deserializer::from_slice(bytes).into_iter::<IgnoredAny>();
    match values.next() {
        Some(Ok(_)) => {
            std::str::from_utf8(&bytes[..values.byte_offset()]).map_or(Start::Other, Start::Object)
        }
        // A number cut off after its sign, point or exponent mark is reported
        // as invalid rather than as an early end
        Some(Err(e))
            if e.is_eof() || matches!(bytes.last(), Some(b'-' | b'+' | b'.' | b'e' | b'E')) =>
        {
            Start::Unfinished
        }
        _ => Start::Other,
    }
}

/// Read once from `input`, giving up at `deadline`
fn read_before(input: &mut File, deadline: Instant, chunk: &mut [u8]) -> io::Result<usize> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(ErrorKind::TimedOut.into());
    }

    let mut fds = libc::pollfd {
        fd: input.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `fds` is one valid pollfd, and the count passed is 1
    match unsafe { libc::poll(&mut fds, 1, left.as_millis() as libc::c_int + 1) } {
        0 => Err(ErrorKind::TimedOut.into()),
        n if n < 0 => Err(io::Error::last_os_error()),
        _ => input.read(chunk),
    }
}

/// Read the payload from standard input.
///
/// Returns the JSON object the input starts with as soon as it is whole, without
/// waiting for the pipe to close. Input that does not start with one yields its
/// first line, or `{}` if there is no complete, non-blank first line.
fn read_input() -> String {
    let empty = || "{}".to_string();
    // A duplicate of the descriptor reads without a buffer, so `poll` sees
    // every byte not yet read
    let Ok(fd) = io::stdin().as_fd().try_clone_to_owned() else {
        return empty();
    };
    let mut input = File::from(fd);

    let deadline = Instant::now() + INPUT_WAIT;
    let mut bytes = Vec::new();
    let mut chunk = [0; 8192];
    let mut other = false;
    let mut ended = false;

    // Other input is needed only as far as the end of its first line
    while !(other && bytes.contains(&b'\n')) {
        match read_before(&mut input, deadline, &mut chunk) {
            Ok(0) => {
                ended = true;
                break;
            }
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => {
                continue;
            }
            Err(_) => break,
        }
        if !other {
            match start_of(&bytes) {
                Start::Object(object) => return object.to_string(),
                Start::Unfinished => {}
                Start::Other => other = true,
            }
        }
    }

    let line = match bytes.iter().position(|&b| b == b'\n') {
        Some(newline) => &bytes[..newline],
        None if ended => &bytes[..],
        None => return empty(),
    };
    match std::str::from_utf8(line).map(str::trim) {
        Ok(line) if !line.is_empty() => line.to_string(),
        _ => empty(),
    }
}

fn main() -> Result<()> {
    let input_json = if io::stdin().is_terminal() {
        // No pipe, use empty defaults
        "{}".to_string()
    } else {
        read_input()
    };

    // Parse input JSON
    let input: types::StatusInput = serde_json::from_str(&input_json).unwrap_or_default();

    // Load settings
    let settings = config::load_settings().context("Failed to load settings")?;

    // Render the statusline
    render::render_statusline(&settings, &input, &input_json);

    Ok(())
}
