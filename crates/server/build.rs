//! Tells the program from which commit it is and how much of the function list is done, and
//! gives the Windows program its icon and the version that Windows shows in its properties.

use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

/// The commit of the folder that is built; the archive of the source has none.
fn commit() -> Option<String> {
    let git = Path::new("../../.git");
    let head = fs::read_to_string(git.join("HEAD")).ok()?;
    println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
    let id = match head.trim().strip_prefix("ref: ") {
        None => head.trim().to_owned(),
        Some(name) => fs::read_to_string(git.join(name)).ok().or_else(|| {
            let packed = fs::read_to_string(git.join("packed-refs")).ok()?;
            let line = packed.lines().find(|line| line.ends_with(name))?;
            Some(line.split(' ').next()?.to_owned())
        })?,
    };
    id.get(..7).map(str::to_owned)
}

/// The day of the build, from the environment when a build must give the same bytes twice.
fn day() -> String {
    let seconds = env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .or_else(|| {
            let now = std::time::SystemTime::now();
            Some(now.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
        })
        .unwrap_or_default();
    // Days since 1 March of the year 0, as leap days then end a year.
    let days = seconds / 86_400 + 719_468;
    let era = days / 146_097;
    let of_era = days % 146_097;
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let part = (5 * of_year + 2) / 153;
    let day = of_year - (153 * part + 2) / 5 + 1;
    let month = if part < 10 { part + 3 } else { part - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    format!("{day:02}.{month:02}.{year}")
}

/// How many functions of the list have each state, in the order of `STATES`.
fn functions() -> Option<String> {
    const STATES: [&str; 5] = [
        "făcut",
        "făcut, de confirmat",
        "făcut în parte",
        "nefăcut",
        "fără obiect",
    ];
    const LIST: &str = "../../docs/parity/parity.csv";
    println!("cargo:rerun-if-changed={LIST}");
    let text = fs::read_to_string(LIST).ok()?;
    let counted = STATES.map(|state| {
        let cell = format!("\",\"{state}\",\"");
        let of = |line: &&str| line.get(7..).is_some_and(|rest| rest.starts_with(&cell));
        text.lines().filter(of).count().to_string()
    });
    Some(counted.join(","))
}

/// Sharp letters on every screen, the present look of the message boxes, long paths.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
  </windowsSettings></application>
</assembly>
"#;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let commit = commit().unwrap_or_default();
    println!("cargo:rustc-env=LIBRECONTA_COMMIT={commit}");
    println!("cargo:rustc-env=LIBRECONTA_BUILT={}", day());
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let functions = functions().unwrap_or_default();
    println!("cargo:rustc-env=LIBRECONTA_FUNCTIONS={functions}");
    println!("cargo:rerun-if-env-changed=LIBRECONTA_ICON");
    let target = env::var("TARGET").unwrap_or_default();
    // Only the build of the installer gives an icon; it has the resource compiler too.
    let (true, Ok(icon)) = (
        target == "x86_64-pc-windows-gnu",
        env::var("LIBRECONTA_ICON"),
    ) else {
        return;
    };
    let version = env!("CARGO_PKG_VERSION");
    let numbers = version.replace('.', ",");
    let folder = env::var("OUT_DIR").expect("cargo gives the folder");
    let script = Path::new(&folder).join("libreconta.rc");
    let object = Path::new(&folder).join("libreconta.o");
    let manifest = Path::new(&folder).join("libreconta.manifest");
    fs::write(&manifest, MANIFEST).expect("the manifest is written");
    let manifest = manifest.display();
    let text = format!(
        r#"1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILETYPE 1
{{
  BLOCK "StringFileInfo" {{
    BLOCK "041804B0" {{
      VALUE "ProductName", "LibreConta"
      VALUE "FileDescription", "LibreConta"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "LibreConta.exe"
      VALUE "LegalCopyright", "AGPL-3.0-or-later"
    }}
  }}
  BLOCK "VarFileInfo" {{ VALUE "Translation", 0x0418, 0x04B0 }}
}}
"#
    );
    std::fs::write(&script, text).expect("the resource script is written");
    let made = Command::new("x86_64-w64-mingw32-windres")
        .args([&script, &object])
        .status()
        .expect("windres runs");
    assert!(made.success(), "windres failed");
    println!("cargo:rustc-link-arg-bins={}", object.display());
}
