use crate::error::{PlatformError, Result};
use auto_launch::AutoLaunchBuilder;
use std::ffi::OsStr;

#[cfg(target_os = "windows")]
use crate::windows::run_key;

/// Name the login entry is registered under: the Windows `Run` value, the macOS login item and
/// the Linux `.desktop` file.
pub(crate) const APP_NAME: &str = "aPaste";

/// Flag the login entry passes so that a login launch starts silently in the tray. A manual
/// launch carries no flag and still opens the drawer once.
pub const AUTOSTART_ARG: &str = "--minimized";

/// Arguments the login entry is registered with. A macOS login item cannot pass arguments to the
/// process, and the crate would turn this flag into the item's "hidden" property instead, which
/// the app cannot see; so macOS registers none and keeps opening the drawer at login.
#[cfg(not(target_os = "macos"))]
const ENTRY_ARGS: &[&str] = &[AUTOSTART_ARG];
#[cfg(target_os = "macos")]
const ENTRY_ARGS: &[&str] = &[];

/// Manage OS launch-at-login registration for aPaste.
pub fn is_launch_at_login_enabled() -> bool {
    build_auto_launch()
        .and_then(|al| al.is_enabled().map_err(autostart_error))
        .unwrap_or(false)
}

pub fn set_launch_at_login(enabled: bool) -> Result<()> {
    let al = build_auto_launch()?;
    let registered = if enabled {
        al.enable().map_err(autostart_error)
    } else if al.is_enabled().unwrap_or(false) {
        al.disable().map_err(autostart_error)
    } else {
        Ok(())
    };
    // The 0.1.x entry is superseded either way. Left in place, it would keep starting the app at
    // login after the setting is turned off, or start a second copy without the flag when on.
    registered.and(remove_legacy_entry())
}

/// Whether the OS started this process through the login entry that `set_launch_at_login`
/// registers.
pub fn launched_by_autostart() -> bool {
    has_autostart_arg(std::env::args_os().skip(1))
}

fn has_autostart_arg<I>(args: I) -> bool
where
    I: IntoIterator,
    I::Item: AsRef<OsStr>,
{
    args.into_iter()
        .any(|arg| arg.as_ref() == OsStr::new(AUTOSTART_ARG))
}

/// Bring a login entry written by an earlier version up to the current format so that it also
/// starts silently: the 0.1.x entry (another name, no flag) and the flag-less entry of early
/// 0.2.0 builds. Only an entry that already launches this executable is touched, so a debug build
/// or a portable copy cannot take over the entry of an installed copy. Safe to repeat.
#[cfg(target_os = "windows")]
pub fn migrate_launch_at_login() -> Result<()> {
    let target = launch_target()?;
    let command = format!("\"{target}\" {AUTOSTART_ARG}");
    run_key::migrate(&target, &command, || {
        build_auto_launch()?.enable().map_err(autostart_error)
    })
}

/// Entries from earlier versions are not migrated outside Windows yet. On Linux, toggling the
/// setting off and on rewrites the entry with the flag.
#[cfg(not(target_os = "windows"))]
pub fn migrate_launch_at_login() -> Result<()> {
    Ok(())
}

#[cfg(target_os = "windows")]
fn remove_legacy_entry() -> Result<()> {
    run_key::remove_legacy_entry()
}

#[cfg(not(target_os = "windows"))]
fn remove_legacy_entry() -> Result<()> {
    Ok(())
}

fn autostart_error(e: auto_launch::Error) -> PlatformError {
    PlatformError::Autostart(e.to_string())
}

/// What the login entry launches: the `.app` bundle on macOS, the executable elsewhere.
fn launch_target() -> Result<String> {
    let exe = std::env::current_exe()
        .map_err(|e| PlatformError::Autostart(format!("cannot locate executable: {e}")))?;
    let launch_path = resolve_launch_path(&exe);
    let path = launch_path
        .to_str()
        .ok_or_else(|| PlatformError::Autostart("non-UTF8 executable path".to_owned()))?;
    #[cfg(target_os = "windows")]
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    Ok(path.to_owned())
}

fn build_auto_launch() -> Result<auto_launch::AutoLaunch> {
    let target = launch_target()?;
    // Windows stores the command line verbatim and the flag follows the path, so quote the path.
    #[cfg(target_os = "windows")]
    let target = format!("\"{target}\"");
    AutoLaunchBuilder::new()
        .set_app_name(APP_NAME)
        .set_app_path(&target)
        .set_args(ENTRY_ARGS)
        .build()
        .map_err(autostart_error)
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_marks_a_login_launch() {
        assert!(has_autostart_arg(["--minimized"]));
        assert!(has_autostart_arg(["--other", "--minimized"]));
    }

    #[test]
    fn a_manual_launch_has_no_flag() {
        assert!(!has_autostart_arg(Vec::<String>::new()));
        assert!(!has_autostart_arg(["--other"]));
        assert!(!has_autostart_arg(["--minimized-later"]));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_registered_entry_is_recognized_as_a_login_launch() {
        let al = build_auto_launch().unwrap();
        assert!(has_autostart_arg(al.get_args()));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn the_windows_entry_quotes_the_executable_path() {
        let al = build_auto_launch().unwrap();
        let path = al.get_app_path();
        assert!(path.starts_with('"') && path.ends_with('"'), "{path}");
        assert!(!path.contains(r"\\?\"), "{path}");
    }
}
