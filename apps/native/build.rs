//! Puts the icon and the version on `wings-native.exe`. It does nothing for other targets, whose icon and version come
//! from the app's bundle.

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = env::var("CARGO_PKG_VERSION").expect("Cargo sets it");
    let numbers = format!(
        "{},{},{},0",
        env::var("CARGO_PKG_VERSION_MAJOR").expect("Cargo sets it"),
        env::var("CARGO_PKG_VERSION_MINOR").expect("Cargo sets it"),
        env::var("CARGO_PKG_VERSION_PATCH").expect("Cargo sets it"),
    );
    // A resource file takes forward slashes, and a backslash would start an escape.
    let icon = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo sets it")).join("assets/icon.ico");
    let icon = icon.display().to_string().replace('\\', "/");
    // GPUI loads the windows' icon from the exe's icon resource 1.
    let resources = format!(
        r#"1 ICON "{icon}"

1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "FileDescription", "Wings"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "wings-native"
            VALUE "OriginalFilename", "wings-native.exe"
            VALUE "ProductName", "Wings"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    );
    let file = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets it")).join("wings.rc");
    fs::write(&file, resources).expect("OUT_DIR takes files");
    // Only the app's exe: the helpers are console programs a person doesn't start.
    embed_resource::compile_for(&file, ["wings-native"], embed_resource::NONE)
        .manifest_optional()
        .expect("The icon and version resources didn't compile");
}
