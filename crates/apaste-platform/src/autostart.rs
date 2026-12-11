use crate::error::{PlatformError, Result};
use auto_launch::AutoLaunchBuilder;

/// Manage OS launch-at-login registration for aPaste.
pub fn is_launch_at_login_enabled() -> bool {
    build_auto_launch()
        .and_then(|al| {
            al.is_enabled()
                .map_err(|e| PlatformError::Autostart(e.to_string()))
        })
        .unwrap_or(false)
}

pub fn set_launch_at_login(enabled: bool) -> Result<()> {
    let al = build_auto_launch()?;
    if enabled {
        al.enable()
            .map_err(|e| PlatformError::Autostart(e.to_string()))?;
    } else if al.is_enabled().unwrap_or(false) {
        al.disable()
            .map_err(|e| PlatformError::Autostart(e.to_string()))?;
    }
    Ok(())
}

fn build_auto_launch() -> Result<auto_launch::AutoLaunch> {
    let exe = std::env::current_exe()
        .map_err(|e| PlatformError::Autostart(format!("cannot locate executable: {e}")))?;
    let launch_path = resolve_launch_path(&exe);
    let exe_str = launch_path
        .to_str()
        .ok_or_else(|| PlatformError::Autostart("non-UTF8 executable path".to_owned()))?;
    #[cfg(target_os = "windows")]
    let exe_str = exe_str.strip_prefix(r"\\?\").unwrap_or(exe_str);
    AutoLaunchBuilder::new()
        .set_app_name("aPaste")
        .set_app_path(exe_str)
        .build()
        .map_err(|e| PlatformError::Autostart(e.to_string()))
}

fn resolve_launch_path(exe: &std::path::Path) -> std::path::PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Some(macos_dir) = exe.parent()
            && macos_dir.file_name().and_then(|n| n.to_str()) == Some("MacOS")
            && let Some(contents_dir) = macos_dir.parent()
            && contents_dir.file_name().and_then(|n| n.to_str()) == Some("Contents")
            && let Some(app_bundle) = contents_dir.parent()
            && app_bundle.extension().and_then(|e| e.to_str()) == Some("app")
        {
            return app_bundle.to_path_buf();
        }
    }
    exe.to_path_buf()
}
