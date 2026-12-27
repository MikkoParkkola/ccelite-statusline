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
use std::io::{self, IsTerminal, Read};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// How long input that is not yet whole is waited for.
const INPUT_DEADLINE: Duration = Duration::from_secs(1);

/// Read the input until it holds a whole JSON object, the pipe closes, or
/// `INPUT_DEADLINE` passes. Input that is no object gives its first line, and
/// no input gives `{}`.
fn read_input(mut source: impl Read + Send + 'static) -> String {
    // A read cannot be given a time limit, so another thread does the reading.
    // A pipe that stays open leaves it blocked until the process exits.
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut chunk = [0; 8192];
        loop {
            match source.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if sender.send(chunk[..n].to_vec()).is_err() {
                        break;
                    }
                }
                // The pipe may have been handed over as non-blocking
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    });

    let deadline = Instant::now() + INPUT_DEADLINE;
    let mut input = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let Ok(chunk) = receiver.recv_timeout(left) else {
            break;
        };
        input.extend_from_slice(&chunk);
        match serde_json::from_slice::<serde_json::Value>(&input) {
            Ok(value) if value.is_object() => {
                return String::from_utf8_lossy(&input).trim().to_string();
            }
            // More input cannot mend this, so one whole line of it is enough
            Err(e) if !e.is_eof() && input.contains(&b'\n') => break,
            _ => {}
        }
    }

    let first_line = input.split(|&b| b == b'\n').next().unwrap_or_default();
    match std::str::from_utf8(first_line).map(str::trim) {
        Ok(line) if !line.is_empty() => line.to_string(),
        _ => "{}".to_string(),
    }
}

fn main() -> Result<()> {
    let input_json = if io::stdin().is_terminal() {
        // No pipe, use empty defaults
        "{}".to_string()
    } else {
        read_input(io::stdin())
    };

    // Parse input JSON
    let input: types::StatusInput = serde_json::from_str(&input_json).unwrap_or_default();

    // Load settings
    let settings = config::load_settings().context("Failed to load settings")?;

    // Render the statusline
    render::render_statusline(&settings, &input, &input_json);

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives one byte at each read, so the input is cut at every place.
    struct ByteByByte(io::Cursor<&'static [u8]>);

    impl Read for ByteByByte {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(&mut buf[..1])
        }
    }

    #[test]
    fn input_cut_anywhere_is_read_whole() {
        let json =
            "{\n\"a\": [-1.5e+3, true, false, null],\n\"b\": \"é \\u00e9 \\ud83d\\ude00 \\n\"\n}";
        let source = ByteByByte(io::Cursor::new(json.as_bytes()));
        assert_eq!(read_input(source), json);
    }
}
