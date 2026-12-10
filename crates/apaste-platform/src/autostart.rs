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
    let exe_str = exe
        .to_str()
        .ok_or_else(|| PlatformError::Autostart("non-UTF8 executable path".to_owned()))?;
    AutoLaunchBuilder::new()
        .set_app_name("aPaste")
        .set_app_path(exe_str)
        .build()
        .map_err(|e| PlatformError::Autostart(e.to_string()))
}
