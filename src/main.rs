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
use std::io::{self, ErrorKind, IsTerminal, Read};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// The longest wait for input that does not yet hold what is needed.
const INPUT_DEADLINE: Duration = Duration::from_secs(1);

/// Claude Code sends a few kilobytes; this stops a writer that never ends.
const INPUT_LIMIT: usize = 1 << 20;

/// What standard input starts with, as far as it has arrived.
enum Start {
    Object(String),
    PartOfObject,
    Other,
}

fn start_of(input: &[u8]) -> Start {
    let Some(first) = input.iter().position(|b| !b" \t\r\n".contains(b)) else {
        return Start::PartOfObject;
    };
    let input = &input[first..];
    if input[0] != b'{' {
        return Start::Other;
    }

    let mut values = serde_json::Deserializer::from_slice(input).into_iter::<IgnoredAny>();
    match values.next() {
        Some(Ok(_)) => std::str::from_utf8(&input[..values.byte_offset()])
            .map_or(Start::Other, |object| Start::Object(object.to_string())),
        Some(Err(error)) if error.is_eof() => Start::PartOfObject,
        _ => Start::Other,
    }
}

/// Read standard input on another thread, so that waiting for it can be given up.
fn read_stdin_in_background() -> Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut chunk = [0; 8192];
        loop {
            match stdin.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if sender.send(chunk[..n].to_vec()).is_err() {
                        break;
                    }
                }
                // The parent may hand over a pipe that is already non-blocking.
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    });
    receiver
}

/// The JSON object that standard input starts with, returned as soon as it is
/// whole. Input that starts otherwise gives its first line, or `{}` if blank.
fn read_input() -> String {
    let chunks = read_stdin_in_background();
    let deadline = Instant::now() + INPUT_DEADLINE;
    let mut input = Vec::new();
    let mut may_be_object = true;

    while input.len() < INPUT_LIMIT {
        let wait = deadline.saturating_duration_since(Instant::now());
        // An error means the input has ended or the time is up.
        let Ok(chunk) = chunks.recv_timeout(wait) else {
            break;
        };
        input.extend_from_slice(&chunk);

        if may_be_object {
            match start_of(&input) {
                Start::Object(object) => return object,
                Start::PartOfObject => {}
                Start::Other => may_be_object = false,
            }
        }
        if !may_be_object && input.contains(&b'\n') {
            break;
        }
    }

    let line = input.split(|&b| b == b'\n').next().unwrap_or_default();
    match std::str::from_utf8(line).map(str::trim) {
        Ok(line) if !line.is_empty() => line.to_string(),
        _ => "{}".to_string(),
    }
}

fn main() -> Result<()> {
    // A terminal sends no payload, so there is nothing to wait for
    let input_json = if io::stdin().is_terminal() {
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
