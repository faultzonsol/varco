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

#[cfg(all(feature = "reader", not(feature = "engine"), target_os = "linux"))]
#[test]
fn the_reader_extracts_html_in_a_separate_process_without_a_display() {
    use std::io::Write;
    use std::process::Stdio;

    let mut child = Command::new(env!("CARGO_BIN_EXE_varco"))
        .arg("--varco-extract-html").env_clear()
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(
        b"https://example.org/a/\n<title>Test</title><script>hidden</script><a href='b'>Link</a>\
          <form action='../search'><input type='search' name='q' placeholder='Query' required>\
          <input type='hidden' name='id' value='omitted'><button>Go</button></form>\
          <form method='post'><input name='omitted'></form>"
    ).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(), serde_json::json!([
        {"Title":"Test"}, {"Link":{"label":"Link","url":"https://example.org/a/b"}},
        {"Form":{
            "action":"https://example.org/search",
            "fields":[{"name":"q","search":true,"value":"","placeholder":"Query","required":true}],
            "buttons":[{"name":"","value":"","label":"Go"}]
        }}
    ]));
}

#[cfg(all(feature = "reader", not(feature = "engine"), target_os = "linux"))]
#[test]
fn the_reader_decodes_images_in_a_closed_process_without_a_display() {
    use image::{ImageEncoder, codecs::png::PngEncoder};
    use std::io::Write;
    use std::process::Stdio;

    let run = |input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_varco"))
            .arg("--varco-decode-image").env_clear()
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    };
    let pixels = [17, 24, 53, 255, 31, 48, 69, 96];
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(&pixels, 2, 1, image::ExtendedColorType::Rgba8).unwrap();
    let output = run(&png);
    assert!(output.status.success());
    assert_eq!(output.stdout, [b"VRG1\x02\0\0\0\x01\0\0\0".as_slice(), &pixels].concat());

    let invalid = run(b"<svg/>");
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
}
