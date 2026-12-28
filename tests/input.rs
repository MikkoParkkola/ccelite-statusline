//! How the built program reads its standard input

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

const OBJECT: &str = r#"{"model":{"display_name":"Zebra"}}"#;

/// A home directory whose settings draw the model, then what a custom command
/// was given on its standard input
fn home(name: &str) -> PathBuf {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let config = home.join(".config").join("ccstatusline");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("settings.json"),
        r#"{"defaultPadding":"","lines":[
            [{"type":"custom-text","customText":"model="},{"type":"model"}],
            [{"type":"custom-command","id":"echo","commandPath":"cat","timeout":5000}]
        ]}"#,
    )
    .unwrap();
    home
}

fn start(name: &str) -> (Child, ChildStdin) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ccstatusline"))
        .env("HOME", home(name))
        .env("COLUMNS", "500")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdin = child.stdin.take().unwrap();
    (child, stdin)
}

/// What was drawn, without the colour codes. The program must end by itself,
/// successfully and without a word on standard error.
fn drawn(mut child: Child, limit: Duration) -> String {
    let began = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if began.elapsed() > limit {
            child.kill().unwrap();
            panic!("still running after {limit:?}");
        }
        sleep(Duration::from_millis(5));
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{:?}", output.status);
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    String::from_utf8(output.stdout)
        .unwrap()
        .replace("\x1b[0m", "")
}

/// Write `input`, close the pipe and return what was drawn
fn draw(name: &str, input: &[u8]) -> String {
    let (child, mut stdin) = start(name);
    stdin.write_all(input).unwrap();
    drop(stdin);
    drawn(child, Duration::from_secs(10))
}

fn expected(model: &str, given: &str) -> String {
    format!("model={model}\n{given}\n")
}

#[test]
fn late_input_is_used() {
    let (child, mut stdin) = start("late");
    sleep(Duration::from_millis(300));
    stdin.write_all(OBJECT.as_bytes()).unwrap();
    drop(stdin);
    assert_eq!(
        drawn(child, Duration::from_secs(10)),
        expected("Zebra", OBJECT)
    );
}

#[test]
fn several_lines_are_used() {
    let object = "{\n  \"model\": {\n    \"display_name\": \"Zebra\"\n  }\n}";
    let out = draw("lines", format!("\n{object}\n").as_bytes());
    assert_eq!(out, expected("Zebra", object));
}

#[test]
fn an_open_pipe_is_not_waited_for() {
    let (child, mut stdin) = start("open");
    stdin.write_all(OBJECT.as_bytes()).unwrap();
    // Well under the second that unfinished input is given
    let out = drawn(child, Duration::from_millis(700));
    assert_eq!(out, expected("Zebra", OBJECT));
    drop(stdin);
}

#[test]
fn a_silent_pipe_ends() {
    let empty = draw("empty", b"");
    let (child, stdin) = start("silent");
    assert_eq!(drawn(child, Duration::from_secs(2)), empty);
    drop(stdin);
}

#[test]
fn an_object_arriving_in_pieces_is_put_together() {
    let object =
        r#"{"a":[-1.5e+3,2E-2,0.5,true,false,null,"é é \" }"],"model":{"display_name":"Zebra"}}"#;
    let (child, mut stdin) = start("pieces");
    for byte in object.as_bytes() {
        // The program may not end before the last byte, so no write may fail
        stdin.write_all(&[*byte]).unwrap();
        sleep(Duration::from_millis(1));
    }
    let out = drawn(child, Duration::from_secs(10));
    assert_eq!(out, expected("Zebra", object));
    drop(stdin);
}

#[test]
fn what_follows_an_object_is_ignored() {
    for (name, rest) in [
        ("same_line", &b" trailing text"[..]),
        (
            "later_line",
            b"\nmore\n{\"model\":{\"display_name\":\"Other\"}}\n",
        ),
        ("not_utf8", b"\xff\xfe"),
    ] {
        let input = [OBJECT.as_bytes(), rest].concat();
        assert_eq!(draw(name, &input), expected("Zebra", OBJECT), "{name}");
    }
}

#[test]
fn input_without_an_object_is_drawn_as_its_first_line() {
    for (name, input, given) in [
        ("nothing", &b""[..], "{}"),
        ("blank", b"  \n \n", "{}"),
        ("text", b"hello\nworld\n", "hello"),
        ("unterminated_text", b"hello", "hello"),
        ("broken", b"{\"model\": oops}\nmore\n", "{\"model\": oops}"),
        (
            "cut_off",
            b"{\"model\":{\"display_name\":\"Zebra\"",
            "{\"model\":{\"display_name\":\"Zebra\"",
        ),
        ("cut_off_lines", b"{\n\"model\":", "{"),
        ("binary", b"\xff\xfe\n", "{}"),
    ] {
        assert_eq!(draw(name, input), expected("", given), "{name}");
    }
}

#[test]
fn an_open_pipe_with_other_input_ends() {
    for (name, input, given) in [
        ("open_text", &b"hello\n"[..], "hello"),
        ("open_half_line", b"hello", "{}"),
        ("open_half_object", b"{\"model\":", "{}"),
    ] {
        let (child, mut stdin) = start(name);
        stdin.write_all(input).unwrap();
        let out = drawn(child, Duration::from_secs(2));
        assert_eq!(out, expected("", given), "{name}");
        drop(stdin);
    }
}
