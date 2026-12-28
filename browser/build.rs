//! What Windows shows of the program: its icon, its name and its version.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let var = |name: &str| std::env::var(name).expect("Cargo sets it");
    let version = var("CARGO_PKG_VERSION");
    let numbers = format!("{},{},{},0", var("CARGO_PKG_VERSION_MAJOR"), var("CARGO_PKG_VERSION_MINOR"), var("CARGO_PKG_VERSION_PATCH"));
    let icon = std::path::Path::new(&var("CARGO_MANIFEST_DIR")).join("assets/icon.ico");
    let icon = icon.display().to_string().replace('\\', "/");
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Varco"
      VALUE "FileVersion", "{version}"
      VALUE "ProductName", "Varco"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "varco.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let file = std::path::Path::new(&var("OUT_DIR")).join("varco.rc");
    std::fs::write(&file, rc).expect("the build's folder can be written");
    embed_resource::compile(&file, embed_resource::NONE).manifest_optional().expect("the icon is compiled");
}
