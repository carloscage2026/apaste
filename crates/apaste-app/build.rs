/// Application manifest embedded into the Windows executable.
///
/// Without the `Microsoft.Windows.Common-Controls` 6.0 dependency the loader binds comctl32 v5,
/// which lacks `TaskDialogIndirect`, and the process dies with `STATUS_ENTRYPOINT_NOT_FOUND`
/// (0xC0000139) before `main` runs.
#[cfg(target_os = "windows")]
const WINDOWS_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;

fn main() {
    #[cfg(target_os = "windows")]
    {
        use std::path::PathBuf;

        let manifest_dir =
            PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_owned()));
        let icon_path = manifest_dir
            .parent()
            .and_then(|p| p.parent())
            .map(|root| root.join("assets").join("icon.ico"))
            .unwrap_or_else(|| manifest_dir.join("../../assets/icon.ico"));

        println!("cargo:rerun-if-changed={}", icon_path.display());
        if !icon_path.is_file() {
            eprintln!("missing Windows application icon: {}", icon_path.display());
            std::process::exit(1);
        }

        let mut res = winresource::WindowsResource::new();
        res.set("ProductName", "aPaste");
        res.set("FileDescription", "aPaste Clipboard Manager");
        res.set_manifest(WINDOWS_MANIFEST);
        if let Some(icon_str) = icon_path.to_str() {
            // Resource ID 1 matches `gpui-fast-windows` (`LoadImageW(..., PCWSTR(1), ...)`).
            res.set_icon(icon_str);
        }
        if let Err(err) = res.compile() {
            // A missing manifest produces an exe that cannot start, so fail the build loudly.
            eprintln!("failed to embed Windows resources/manifest: {err}");
            std::process::exit(1);
        }
    }
}
