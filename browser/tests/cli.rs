use std::process::Command;

#[test]
fn the_launcher_can_query_varco_without_opening_a_profile() {
    // Packaging and the desktop launch the binary by name, independently of Cargo's package name.
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("profile");
    let run = |arg: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_varco"))
            .arg(arg)
            .env("VARCO_PROFILE", &profile)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };

    assert_eq!(run("--version").trim(), concat!("Varco ", env!("CARGO_PKG_VERSION")));
    assert!(run("--help").starts_with("varco "));
    assert!(!profile.exists());
}
