//! Windows `Run` key bookkeeping for launch-at-login. The login entry itself is written by
//! `auto-launch`; this module finds what earlier versions left behind and decides when it has to
//! be rewritten so that the app starts silently at login.

use crate::autostart::APP_NAME;
use crate::error::{PlatformError, Result};
use auto_launch::AutoLaunchBuilder;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Value name that 0.1.x registered under: the application identifier, with a quoted path and no
/// arguments. Current versions use `APP_NAME`.
const LEGACY_APP_NAME: &str = "dev.apaste.app";

/// A login entry as found in the registry.
struct RunEntry {
    /// The command line stored in the `Run` value.
    value: String,
    /// `false` when the user switched the entry off in Task Manager's Startup tab.
    enabled: bool,
}

/// What `migrate` has to do.
#[derive(Debug, Default, PartialEq, Eq)]
struct Plan {
    /// Write the entry in the current format.
    register: bool,
    /// Delete the 0.1.x entry.
    retire_legacy: bool,
}

/// Bring the login entry that launches `exe` up to date: call `register` to write it in the
/// current format (`command`) and delete the 0.1.x entry it replaces. Does nothing when no entry
/// of ours launches `exe`, or when the current one already reads `command`.
pub(crate) fn migrate(
    exe: &str,
    command: &str,
    register: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let current = read_entry(APP_NAME, exe);
    let legacy = read_entry(LEGACY_APP_NAME, exe);
    let plan = decide(current.as_ref(), legacy.as_ref(), exe, command);
    if plan.register {
        register()?;
    }
    if plan.retire_legacy {
        remove_legacy_entry()?;
    }
    Ok(())
}

/// Delete the 0.1.x entry. A missing entry is fine.
pub(crate) fn remove_legacy_entry() -> Result<()> {
    let run = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)
        .map_err(registry_error)?;
    match run.delete_value(LEGACY_APP_NAME) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(registry_error(e)),
        _ => Ok(()),
    }
}

fn registry_error(e: std::io::Error) -> PlatformError {
    PlatformError::Autostart(format!("registry: {e}"))
}

fn read_entry(name: &str, exe: &str) -> Option<RunEntry> {
    let value: String = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .ok()?
        .get_value(name)
        .ok()?;
    // `auto-launch` knows the Task Manager switch kept under `StartupApproved`.
    let enabled = AutoLaunchBuilder::new()
        .set_app_name(name)
        .set_app_path(exe)
        .build()
        .and_then(|al| al.is_enabled())
        .unwrap_or(false);
    Some(RunEntry { value, enabled })
}

fn decide(current: Option<&RunEntry>, legacy: Option<&RunEntry>, exe: &str, command: &str) -> Plan {
    // Another copy (a debug build, a portable folder) owns the entry: leave it alone.
    if current.is_some_and(|e| !targets_exe(&e.value, exe)) {
        return Plan::default();
    }
    let legacy_is_ours = legacy.is_some_and(|e| e.enabled && targets_exe(&e.value, exe));
    let (register, up_to_date) = match current {
        // Ours and active: rewrite it only when it is not in the current format.
        Some(e) if e.enabled => (e.value != command, true),
        // Ours, but the user switched it off in Task Manager: respect that.
        Some(_) => return Plan::default(),
        None => (legacy_is_ours, legacy_is_ours),
    };
    Plan {
        register,
        retire_legacy: legacy_is_ours && up_to_date,
    }
}

/// Whether a `Run` value launches `exe`: the path, quoted or not, optionally followed by
/// arguments. Paths compare case-insensitively, as they do on disk.
fn targets_exe(value: &str, exe: &str) -> bool {
    let value = value.trim();
    let (value, quoted) = match value.strip_prefix('"') {
        Some(rest) => (rest, true),
        None => (value, false),
    };
    let value = value.strip_prefix(r"\\?\").unwrap_or(value);
    let Some((head, tail)) = value.split_at_checked(exe.len()) else {
        return false;
    };
    if !same_path(head, exe) {
        return false;
    }
    if quoted {
        tail.starts_with('"')
    } else {
        tail.is_empty() || tail.starts_with(char::is_whitespace)
    }
}

fn same_path(a: &str, b: &str) -> bool {
    a.replace('/', r"\").to_lowercase() == b.replace('/', r"\").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Users\huang\AppData\Local\Programs\aPaste\aPaste.exe";
    const COMMAND: &str =
        r#""C:\Users\huang\AppData\Local\Programs\aPaste\aPaste.exe" --minimized"#;

    fn entry(value: &str, enabled: bool) -> RunEntry {
        RunEntry {
            value: value.to_owned(),
            enabled,
        }
    }

    /// 0.1.x: quoted path, no arguments.
    fn legacy_value() -> String {
        format!("\"{EXE}\"")
    }

    /// 0.2.0 betas: `auto-launch` wrote the bare path followed by an empty argument list.
    fn flagless_value() -> String {
        format!("{EXE} ")
    }

    fn plan(current: Option<RunEntry>, legacy: Option<RunEntry>) -> Plan {
        decide(current.as_ref(), legacy.as_ref(), EXE, COMMAND)
    }

    fn register_and_retire() -> Plan {
        Plan {
            register: true,
            retire_legacy: true,
        }
    }

    #[test]
    fn targets_exe_reads_every_format_written_so_far() {
        assert!(targets_exe(&legacy_value(), EXE));
        assert!(targets_exe(&flagless_value(), EXE));
        assert!(targets_exe(EXE, EXE));
        assert!(targets_exe(COMMAND, EXE));
        assert!(targets_exe(&format!("{EXE} --minimized"), EXE));
    }

    #[test]
    fn targets_exe_ignores_case_and_the_extended_length_prefix() {
        assert!(targets_exe(&EXE.to_lowercase(), EXE));
        assert!(targets_exe(&format!(r"\\?\{EXE} "), EXE));
        assert!(targets_exe(&format!("\"\\\\?\\{EXE}\" --minimized"), EXE));
    }

    #[test]
    fn targets_exe_handles_a_path_with_spaces() {
        let exe = r"C:\Users\John Smith\AppData\Local\Programs\aPaste\aPaste.exe";
        assert!(targets_exe(&format!("{exe} --minimized"), exe));
        assert!(targets_exe(&format!("\"{exe}\" --minimized"), exe));
    }

    #[test]
    fn targets_exe_rejects_other_executables() {
        assert!(!targets_exe(r"C:\Other\aPaste.exe --minimized", EXE));
        assert!(!targets_exe(&format!("{EXE}.bak"), EXE));
        assert!(!targets_exe(&format!("\"{EXE}.old\""), EXE));
        assert!(!targets_exe(r"C:\aPaste.exe", EXE));
        assert!(!targets_exe("", EXE));
    }

    #[test]
    fn nothing_registered_needs_nothing() {
        assert_eq!(plan(None, None), Plan::default());
    }

    #[test]
    fn a_0_1_entry_is_replaced_by_the_current_one() {
        assert_eq!(
            plan(None, Some(entry(&legacy_value(), true))),
            register_and_retire()
        );
    }

    #[test]
    fn a_flagless_current_entry_is_rewritten() {
        assert_eq!(
            plan(Some(entry(&flagless_value(), true)), None),
            Plan {
                register: true,
                retire_legacy: false
            }
        );
    }

    #[test]
    fn an_up_to_date_entry_is_left_alone() {
        assert_eq!(plan(Some(entry(COMMAND, true)), None), Plan::default());
    }

    #[test]
    fn an_up_to_date_entry_still_retires_the_0_1_one() {
        assert_eq!(
            plan(
                Some(entry(COMMAND, true)),
                Some(entry(&legacy_value(), true))
            ),
            Plan {
                register: false,
                retire_legacy: true
            }
        );
    }

    #[test]
    fn both_old_entries_become_one_current_entry() {
        assert_eq!(
            plan(
                Some(entry(&flagless_value(), true)),
                Some(entry(&legacy_value(), true))
            ),
            register_and_retire()
        );
    }

    #[test]
    fn entries_of_another_copy_are_left_alone() {
        let other = r#""C:\Dev\aPaste\target\debug\apaste.exe" --minimized"#;
        assert_eq!(plan(Some(entry(other, true)), None), Plan::default());
        // Even when the 0.1.x entry is ours: writing would take over the other copy's entry.
        assert_eq!(
            plan(Some(entry(other, true)), Some(entry(&legacy_value(), true))),
            Plan::default()
        );
        assert_eq!(
            plan(None, Some(entry(r#""C:\Dev\apaste.exe""#, true))),
            Plan::default()
        );
    }

    #[test]
    fn entries_switched_off_in_task_manager_are_left_alone() {
        assert_eq!(
            plan(
                Some(entry(&flagless_value(), false)),
                Some(entry(&legacy_value(), true))
            ),
            Plan::default()
        );
        assert_eq!(
            plan(None, Some(entry(&legacy_value(), false))),
            Plan::default()
        );
    }
}
