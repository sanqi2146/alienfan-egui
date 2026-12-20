use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Locate rc.exe without touching the registry (sandbox/CI friendly).
fn find_rc() -> Option<PathBuf> {
    if let Ok(p) = env::var("RC_PATH") {
        if Path::new(&p).exists() {
            return Some(PathBuf::from(p));
        }
    }
    let mut found = Vec::new();
    for root in [env::var("ProgramFiles(x86)"), env::var("ProgramFiles")]
        .into_iter()
        .flatten()
    {
        let bin = Path::new(&root)
            .join("Windows Kits")
            .join("10")
            .join("bin");
        if let Ok(rd) = fs::read_dir(&bin) {
            for entry in rd.flatten() {
                let rc = entry.path().join("x64").join("rc.exe");
                if rc.exists() {
                    found.push(rc);
                }
            }
        }
    }
    found.sort();
    found.pop()
}

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if let Some(rc) = find_rc() {
            env::set_var("RC_PATH", rc);
        }
        let mut res = winresource::WindowsResource::new();
        res.add_toolkit_include(true);
        res.set_icon("assets/icon.ico");
        res.set("FileDescription", "G-Box");
        res.set("ProductName", "G-Box");
        let exe_name = format!(
            "G-Box-v{}.exe",
            env::var("CARGO_PKG_VERSION").unwrap_or_default()
        );
        res.set("OriginalFilename", &exe_name);
        res.set_manifest(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="*" name="alienfan-egui" type="win32"/>
  <description>Alienware fan and battery control</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#,
        );
        if let Err(e) = res.compile() {
            panic!("failed to embed icon/manifest: {e}");
        }
    }
}
