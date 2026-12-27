//! What the binary draws for the input it is given on stdin.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

const MODEL: &str = "Testmodel";
const INPUT: &str = r#"{"model":{"display_name":"Testmodel"}}"#;

/// Start the binary with a home of its own, whose settings show the model.
fn start(test: &str) -> (Child, ChildStdin) {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    let config = home.join(".config").join("ccstatusline");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("settings.json"),
        r#"{"lines":[[{"type":"custom-text","customText":"status"},{"type":"model"}]]}"#,
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_ccstatusline"))
        .env("HOME", home)
        .env("COLUMNS", "200")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take().unwrap();
    (child, stdin)
}

/// Wait for the binary to end by itself, and check that it reported no error.
fn finish(mut child: Child) -> String {
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(10) {
            child.kill().unwrap();
            panic!("the binary did not end");
        }
        sleep(Duration::from_millis(5));
    }
    let Output {
        status,
        stdout,
        stderr,
    } = child.wait_with_output().unwrap();
    assert!(status.success(), "{status}");
    assert_eq!(String::from_utf8_lossy(&stderr), "");
    String::from_utf8(stdout).unwrap()
}

/// What is drawn when `input` is written and the pipe is then closed.
fn draw(test: &str, input: &[u8]) -> String {
    let (child, mut stdin) = start(test);
    stdin.write_all(input).unwrap();
    drop(stdin);
    finish(child)
}

#[test]
fn late_input_is_used() {
    let (child, mut stdin) = start("late");
    sleep(Duration::from_millis(300));
    stdin.write_all(INPUT.as_bytes()).unwrap();
    drop(stdin);
    assert!(finish(child).contains(MODEL));
}

#[test]
fn several_lines_are_used() {
    let (child, mut stdin) = start("lines");
    for line in [
        "{\n",
        "  \"model\": {\n",
        "    \"display_name\": \"Testmodel\"\n",
        "  }\n",
        "}\n",
    ] {
        stdin.write_all(line.as_bytes()).unwrap();
        sleep(Duration::from_millis(20));
    }
    drop(stdin);
    assert!(finish(child).contains(MODEL));
}

#[test]
fn an_open_pipe_is_not_waited_for() {
    let started = Instant::now();
    let (child, mut stdin) = start("open");
    stdin.write_all(INPUT.as_bytes()).unwrap();
    let output = finish(child);
    // Less than the time the binary gives input that is not yet whole.
    assert!(started.elapsed() < Duration::from_millis(900));
    assert!(output.contains(MODEL));
    drop(stdin);
}

#[test]
fn a_silent_pipe_ends() {
    let empty = draw("silent-empty", b"");
    let started = Instant::now();
    let (child, stdin) = start("silent");
    let output = finish(child);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(output, empty);
    drop(stdin);
}

#[test]
fn what_is_not_json_is_drawn_as_empty_input() {
    let empty = draw("other-empty", b"{}");
    assert!(empty.contains("status"));
    for input in [
        &b""[..],
        b"\n",
        b"not json\n",
        b"not json\nover two lines\n",
        b"{\"model\":{\"display_name\":\"Testmodel\"",
        b"{\"model\":{\"display_name\":\"Testmodel\"}} and more",
        b"\xff\xfe\n",
    ] {
        assert_eq!(draw("other", input), empty, "{input:?}");
    }
}

#[test]
fn a_first_line_of_json_is_used_whatever_follows() {
    let input = format!("{INPUT}\nnot json\n");
    assert!(draw("first-line", input.as_bytes()).contains(MODEL));
}
