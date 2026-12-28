use std::path::PathBuf;

use serde_json::{Value, json};

use super::*;

fn manifest() -> Value {
    json!({"manifest_version": 1, "name": "Local list", "permissions": ["networkFilter"], "filters": "rules.txt"})
}

fn install(profile: &Path, id: &str, manifest: Value) -> PathBuf {
    let dir = profile.join("extensions").join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    fs::write(dir.join("rules.txt"), "||ads.example^\n").unwrap();
    dir
}

#[test]
fn built_in_first_and_stable_folder_ids() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    assert_eq!(load(root, "built in").len(), 1);
    assert!(!root.join("extensions").exists());
    for id in ["z-list", ADBLOCK, "a_1", "Bad", "with spaces", ".hidden"] {
        install(root, id, manifest());
    }
    let extensions = load(root, "built in");
    assert_eq!(extensions.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), [ADBLOCK, "a_1", "z-list"]);
    assert_eq!(extensions[0].filters, "built in");
    assert_eq!(extensions[1].name, "Local list");
    assert_eq!(extensions[1].filters, "||ads.example^\n");
}

#[test]
fn only_version_one_and_one_declared_permission() {
    let profile = tempfile::tempdir().unwrap();
    for (field, value) in [
        ("manifest_version", json!(2)),
        ("permissions", json!([])),
        ("permissions", json!(["networkFilter", "tabs"])),
        ("permissions", json!(["tabs"])),
        ("background", json!("run.js")),
        ("name", json!(" ")),
        ("name", json!("Bad\nname")),
    ] {
        let mut bad = manifest();
        bad[field] = value;
        install(profile.path(), "sample", bad);
        assert_eq!(load(profile.path(), "").len(), 1, "{field}");
    }
}

#[test]
fn rules_are_local_plain_text_and_bounded() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    // Both the parent folder and the extension have readable lists.
    // A ../ path would succeed if it reached the file system.
    fs::create_dir(root.join("extensions")).unwrap();
    fs::write(root.join("extensions/rules.txt"), "||outside.example^").unwrap();
    for name in ["../rules.txt", "..\\rules.txt", "https://example.test/a.txt", "/rules.txt", "a:rules.txt", "run.js"] {
        let mut bad = manifest();
        bad["filters"] = json!(name);
        install(root, "sample", bad);
        assert_eq!(load(root, "").len(), 1, "{name}");
    }
    let dir = install(root, "sample", manifest());
    assert!(local(&dir, "sample".into(), 4).is_none());
    let path = dir.join("rules.txt");
    for bytes in [&b" "[..], b"line\0data", &[0xff]] {
        fs::write(&path, bytes).unwrap();
        assert_eq!(load(root, "").len(), 1);
    }
    fs::File::create(path).unwrap().set_len(MAX_LIST as u64 + 1).unwrap();
    assert_eq!(load(root, "").len(), 1);
}

#[test]
fn local_limit_keeps_the_first_ids() {
    let profile = tempfile::tempdir().unwrap();
    for i in (0..=MAX_LOCAL).rev() {
        install(profile.path(), &format!("list-{i:02}"), manifest());
    }
    let extensions = load(profile.path(), "");
    assert_eq!(extensions.len(), MAX_LOCAL + 1);
    assert_eq!(extensions[1].id, "list-00");
    assert_eq!(extensions[MAX_LOCAL].id, format!("list-{:02}", MAX_LOCAL - 1));
}

#[cfg(unix)]
#[test]
fn links_to_other_directories_or_files_are_ignored() {
    use std::os::unix::fs::symlink;
    let profile = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let outside = install(other.path(), "outside", manifest());
    let root = profile.path();
    let dir = install(root, "local", manifest());
    symlink(&outside, root.join("extensions/linked")).unwrap();
    fs::remove_file(dir.join("rules.txt")).unwrap();
    symlink(outside.join("rules.txt"), dir.join("rules.txt")).unwrap();
    assert_eq!(load(root, "").len(), 1);
}

#[test]
fn built_in_rules_match_hosts_and_target_the_right_resource_types() {
    let dir = tempfile::tempdir().unwrap();
    let lists = load(dir.path(), network::RULES);
    let source = "https://news.example";
    let filter = network::compile(&lists, &Default::default()).unwrap();
    assert!(filter("https://ad.doubleclick.net/banner", source, "image"));
    assert!(!filter("https://doubleclick.net.example/banner", source, "image"));
    assert!(!filter("https://news.example/?q=doubleclick.net", source, "image"));
    assert!(filter("https://news.example/adsbygoogle.js?v=3", source, "script"));
    assert!(!filter("https://news.example/adsbygoogle.js?v=3", source, "image"));
    assert!(filter("https://cdn.taboola.com/ad", source, "script"));
    assert!(!filter("https://cdn.taboola.com/ad", "https://www.taboola.com", "script"));
    assert!(!filter("https://news.example/article", source, "xmlhttprequest"));
    assert!(network::compile(&lists, &[(ADBLOCK.into(), false)].into()).is_none());
}

#[test]
fn local_rules_are_opt_in_and_share_exceptions_and_priority() {
    let dir = tempfile::tempdir().unwrap();
    let path = install(dir.path(), "custom", manifest());
    fs::write(path.join("rules.txt"), "\
@@||doubleclick.net/allowed.js$script,domain=news.example
||cdn.example^$image,third-party,domain=news.example|~shop.news.example
||priority.example^$important
@@||priority.example^
").unwrap();
    let lists = load(dir.path(), network::RULES);
    let script = "https://doubleclick.net/allowed.js";
    let source = "https://news.example";
    let defaults = network::compile(&lists, &Default::default()).unwrap();
    assert!(defaults(script, source, "script"));
    assert!(!defaults("https://cdn.example/ad", source, "image"));
    let custom = network::compile(&lists, &[("custom".into(), true)].into()).unwrap();
    assert!(!custom(script, source, "script"));
    assert!(custom(script, "https://other.example", "script"));
    assert!(custom("https://cdn.example/ad", source, "image"));
    assert!(!custom("https://cdn.example/ad", "https://shop.news.example", "image"));
    assert!(custom("https://priority.example/ad", source, "script"));
}
