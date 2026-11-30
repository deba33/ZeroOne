//! Embeds the app icon and version info into the Windows executable.
//!
//! Icon resource ID 1 is what GPUI loads for the window/taskbar icon and what
//! the tray loads in `platform::tray::app_icon`, so keep it at 1.

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=assets/zeroone.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest_dir.join("assets").join("zeroone.ico");
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let mut nums: Vec<u16> = version.split(['.', '-', '+']).filter_map(|p| p.parse().ok()).take(3).collect();
    nums.resize(4, 0);
    let numeric = nums.iter().map(u16::to_string).collect::<Vec<_>>().join(",");

    let rc = format!(
        r#"#include <winver.h>
1 ICON "{icon}"

VS_VERSION_INFO VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEOS VOS_NT_WINDOWS32
FILETYPE VFT_APP
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "deba33"
      VALUE "FileDescription", "ZeroOne"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "zeroone"
      VALUE "LegalCopyright", "Copyright (c) 2026 deba33. PolyForm Noncommercial 1.0.0"
      VALUE "OriginalFilename", "zeroone.exe"
      VALUE "ProductName", "ZeroOne"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = icon.display().to_string().replace('\\', "/"),
    );

    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("zeroone.rc");
    fs::write(&out, rc).unwrap();
    embed_resource::compile(&out, embed_resource::NONE).manifest_optional().unwrap();
}
