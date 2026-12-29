//! Text with letters of more than one byte, as drawn by the built program

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// Held while a script is written and while a program is started. A process
/// forked while a script is open for writing holds it open for a moment, and
/// running the script then fails as busy.
static STARTING: Mutex<()> = Mutex::new(());

/// Run the program with one widget and a `git` that prints `branch`, and return
/// what it drew. It must succeed without a word on standard error.
fn drawn(name: &str, widget: &str, branch: &str) -> String {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("letters")
        .join(name);
    let config = home.join(".config").join("ccstatusline");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("settings.json"),
        format!(r#"{{"defaultPadding":"","lines":[[{widget}]]}}"#),
    )
    .unwrap();

    let child = {
        let _starting = STARTING.lock().unwrap_or_else(|e| e.into_inner());
        let git = home.join("git");
        fs::write(&git, format!("#!/bin/sh\nprintf '%s\\n' '{branch}'\n")).unwrap();
        fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var("PATH").unwrap();
        Command::new(env!("CARGO_BIN_EXE_ccstatusline"))
            .env("HOME", &home)
            .env("PATH", format!("{}:{path}", home.display()))
            .env("COLUMNS", "500")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{name}: {:?}", output.status);
    assert_eq!(String::from_utf8_lossy(&output.stderr), "", "{name}");
    String::from_utf8(output.stdout).unwrap()
}

fn branch_drawn(name: &str, branch: &str) -> String {
    drawn(name, r#"{"type":"git-branch"}"#, branch).replace("\x1b[0m", "")
}

fn text_drawn(name: &str, key: &str, colour: &str) -> String {
    let widget = format!(r#"{{"type":"custom-text","customText":"Zebra","{key}":"{colour}"}}"#);
    drawn(name, &widget, "main").replace("\x1b[0m", "")
}

#[test]
fn a_long_branch_name_is_cut_between_letters() {
    assert_eq!(
        branch_drawn("long", "feature/sivupohjä-uudistus"),
        "feature/sivupohjä...\n"
    );
}

#[test]
fn a_branch_name_is_measured_in_letters() {
    for (name, branch, shown) in [
        // 20 letters, 40 bytes
        ("whole", "ä".repeat(20), "ä".repeat(20)),
        ("cut", "ä".repeat(21), "ä".repeat(17) + "..."),
        ("ascii_whole", "a".repeat(20), "a".repeat(20)),
        ("ascii_cut", "a".repeat(21), "a".repeat(17) + "..."),
    ] {
        assert_eq!(branch_drawn(name, &branch), shown + "\n", "{name}");
    }
}

#[test]
fn a_colour_that_is_no_number_does_not_end_the_program() {
    assert_eq!(text_drawn("accent", "color", "hex:féd00"), "Zebra\n");
}

#[test]
fn only_six_hexadecimal_digits_make_a_colour() {
    for (at, colour) in [
        "hex:aébcd",
        "hex:abcdé",
        "hex:ééé",
        "hex:+f+f+f",
        "hex:zzzzzz",
    ]
    .into_iter()
    .enumerate()
    {
        for key in ["color", "backgroundColor"] {
            let name = format!("unusable_{key}_{at}");
            assert_eq!(text_drawn(&name, key, colour), "Zebra\n", "{colour}");
        }
    }
    assert_eq!(
        text_drawn("usable_fg", "color", "hex:0aF9ff"),
        "\x1b[38;2;10;249;255mZebra\n"
    );
    assert_eq!(
        text_drawn("usable_bg", "backgroundColor", "hex:0aF9ff"),
        "\x1b[48;2;10;249;255mZebra\n"
    );
}
