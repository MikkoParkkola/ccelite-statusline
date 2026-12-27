//! How the binary reads the JSON that Claude Code pipes to it.

use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const MODEL: &str = r#"[{"type":"custom-text","customText":"ready"},{"type":"model"}]"#;
/// Draws what a custom command is given on its standard input.
const PAYLOAD: &str = r#"[{"type":"custom-command","id":"payload","commandPath":"/bin/cat"}]"#;
const OBJECT: &str = r#"{"model":{"display_name":"Zephyr"}}"#;

/// A home directory of its own, so that the user's settings are not read.
struct Home(PathBuf);

impl Home {
    fn new(name: &str, line: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ccstatusline-{}-{name}", std::process::id()));
        let config = dir.join(".config/ccstatusline");
        fs::create_dir_all(&config).unwrap();
        fs::write(
            config.join("settings.json"),
            format!(r#"{{"lines":[{line}]}}"#),
        )
        .unwrap();
        Home(dir)
    }

    fn spawn(&self) -> (Child, ChildStdin) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ccstatusline"))
            .env("HOME", &self.0)
            .env("COLUMNS", "500")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        (child, stdin)
    }

    /// Output for input that is written at once and then closed.
    fn draw(&self, input: &[u8]) -> String {
        let (child, mut stdin) = self.spawn();
        stdin.write_all(input).unwrap();
        drop(stdin);
        finish(child)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Wait for the program, failing if it takes 2 seconds, and return what it drew.
fn finish(mut child: Child) -> String {
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() >= Duration::from_secs(2) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("still running after 2 seconds");
        }
        thread::sleep(Duration::from_millis(5));
    }
    let status = child.wait().unwrap();
    let (mut output, mut errors) = (String::new(), String::new());
    child.stdout.unwrap().read_to_string(&mut output).unwrap();
    child.stderr.unwrap().read_to_string(&mut errors).unwrap();
    assert!(status.success(), "{status}: {errors}");
    assert_eq!(errors, "");
    output
}

#[test]
fn late_input_is_used() {
    let home = Home::new("late", MODEL);
    let (child, mut stdin) = home.spawn();
    thread::sleep(Duration::from_millis(300));
    // The program may already have given up; the assertion below says so.
    let _ = stdin.write_all(OBJECT.as_bytes());
    drop(stdin);
    assert!(finish(child).contains("Zephyr"));
}

#[test]
fn several_lines_are_used() {
    let home = Home::new("lines", MODEL);
    let input = "\n{\n  \"model\": {\n    \"display_name\": \"Zephyr\"\n  }\n}\n";
    assert!(home.draw(input.as_bytes()).contains("Zephyr"));

    // The same, arriving a line at a time.
    let (child, mut stdin) = home.spawn();
    for line in input.split_inclusive('\n') {
        let _ = stdin.write_all(line.as_bytes());
        thread::sleep(Duration::from_millis(20));
    }
    drop(stdin);
    assert!(finish(child).contains("Zephyr"));
}

#[test]
fn an_open_pipe_is_not_waited_for() {
    let home = Home::new("open", MODEL);
    let start = Instant::now();
    let (child, mut stdin) = home.spawn();
    stdin.write_all(OBJECT.as_bytes()).unwrap();
    let output = finish(child);
    // Less than the time the program allows for input that is not complete.
    assert!(start.elapsed() < Duration::from_millis(900));
    assert!(output.contains("Zephyr"));
    drop(stdin);
}

#[test]
fn a_silent_pipe_ends() {
    let home = Home::new("silent", MODEL);
    let empty = home.draw(b"");
    assert!(empty.contains("ready"));
    let (child, stdin) = home.spawn();
    assert_eq!(finish(child), empty);
    drop(stdin);
}

#[test]
fn input_without_a_whole_object_is_drawn_as_empty() {
    let home = Home::new("other", MODEL);
    let empty = home.draw(b"");
    for input in [
        &b"\n"[..],
        b"  \n  ",
        b"not json\n",
        b"[1, 2]",
        b"{\"model\":{\"display_name\":\"Zephyr\"}",
        b"{\"model\": nonsense}",
        b"{\n\"model\": {\n",
        b"text {\"model\":{\"display_name\":\"Zephyr\"}}",
        b"{\"model\":{\"display_name\":\"\xff\"}}",
    ] {
        assert_eq!(home.draw(input), empty, "{}", input.escape_ascii());
    }
}

#[test]
fn what_follows_a_whole_object_is_ignored() {
    let home = Home::new("follows", PAYLOAD);
    for tail in ["", "\n", " trailing text", "}", "\n{\"model\":{}}\n"] {
        let output = home.draw(format!("{OBJECT}{tail}").as_bytes());
        // The command is given the object and nothing after it.
        assert_eq!(output, home.draw(OBJECT.as_bytes()), "{tail:?}");
        assert!(output.contains(OBJECT), "{output:?}");
    }
}

#[test]
fn a_custom_command_is_given_the_first_line_of_other_input() {
    let home = Home::new("payload", PAYLOAD);
    let output = home.draw(b"  not json  \nsecond line\n");
    assert!(output.contains("not json"), "{output:?}");
    assert!(!output.contains("second"), "{output:?}");
}

#[test]
fn endless_input_ends() {
    let home = Home::new("endless", MODEL);
    let empty = home.draw(b"");
    for start in ["", "{\"a\":\""] {
        let (child, mut stdin) = home.spawn();
        let writer = thread::spawn(move || {
            let _ = stdin.write_all(start.as_bytes());
            while stdin.write_all(&[b'x'; 4096]).is_ok() {}
        });
        assert_eq!(finish(child), empty);
        writer.join().unwrap();
    }
}
