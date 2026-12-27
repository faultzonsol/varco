//! The program that decodes videos closes itself in before it reads the first byte
//! (video/lock-in.h): someone who took it over cannot reach the user's other programs and files.
#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;

#[test]
fn a_decoder_that_was_taken_over_stays_closed_in() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("closed");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/closed.c");
    assert!(Command::new("cc").args(["-Wall", "-Werror", "-o"]).args([&program, &source]).status().unwrap().success());
    let mut other = Command::new("sleep").arg("60").spawn().unwrap();
    let tried = Command::new(&program).arg(other.id().to_string()).output().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    let ended = other.try_wait().unwrap();
    let _ = (other.kill(), other.wait());
    assert!(tried.status.success(), "{}", tried.status);
    assert_eq!(String::from_utf8_lossy(&tried.stdout), "");
    assert_eq!(ended, None, "it killed another program");
}
