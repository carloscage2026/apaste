use crate::classifier::path_basename;
use crate::model::{ClipboardSnapshot, IgnoredApp};

/// Default sensitive applications seeded on first database initialization.
pub const DEFAULT_IGNORED_APPS: [(&str, &str); 8] = [
    ("com.1password.1password", "1Password"),
    ("1Password.exe", "1Password"),
    ("com.bitwarden.desktop", "Bitwarden"),
    ("Bitwarden.exe", "Bitwarden"),
    ("org.keepassxc.keepassxc", "KeePassXC"),
    ("KeePassXC.exe", "KeePassXC"),
    ("com.apple.keychainaccess", "Keychain Access"),
    ("CredentialUIBroker.exe", "Windows Security"),
];

/// Returns `true` if a clipboard snapshot must be skipped for privacy reasons:
/// 1. OS privacy markers (`is_concealed`), OR
/// 2. Source application matches any entry in `ignored_apps` (case-insensitive match
///    against full `source_app_id`, its cross-platform basename, or `source_app_name`).
pub fn should_skip_snapshot(snapshot: &ClipboardSnapshot, ignored_apps: &[IgnoredApp]) -> bool {
    if snapshot.is_concealed {
        return true;
    }

    let app_id = snapshot
        .source_app
        .app_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let app_basename = app_id.map(path_basename).filter(|s| !s.is_empty());
    let app_name = snapshot
        .source_app
        .app_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if app_id.is_none() && app_name.is_none() {
        return false;
    }

    ignored_apps.iter().any(|ignored| {
        let needle_id = ignored.app_id.trim();
        let needle_base = path_basename(needle_id);
        let needle_name = ignored.app_name.trim();

        let matches_id = !needle_id.is_empty()
            && (app_id.is_some_and(|v| v.eq_ignore_ascii_case(needle_id))
                || app_basename.is_some_and(|v| v.eq_ignore_ascii_case(needle_id))
                || app_name.is_some_and(|v| v.eq_ignore_ascii_case(needle_id)));
        let matches_base = !needle_base.is_empty()
            && (app_id.is_some_and(|v| v.eq_ignore_ascii_case(needle_base))
                || app_basename.is_some_and(|v| v.eq_ignore_ascii_case(needle_base)));
        let matches_name = !needle_name.is_empty()
            && app_name.is_some_and(|v| v.eq_ignore_ascii_case(needle_name));

        matches_id || matches_base || matches_name
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SourceAppInfo;

    fn ignored(id: &str) -> IgnoredApp {
        IgnoredApp {
            app_id: id.to_owned(),
            app_name: id.to_owned(),
            created_at: 0,
        }
    }

    #[test]
    fn skips_concealed_snapshots() {
        let snap = ClipboardSnapshot {
            is_concealed: true,
            ..ClipboardSnapshot::default()
        };
        assert!(should_skip_snapshot(&snap, &[]));
    }

    #[test]
    fn matches_windows_paths_bundle_ids_and_names_case_insensitively() {
        let list = vec![ignored("1Password.exe"), ignored("com.bitwarden.desktop")];
        let win_snap = ClipboardSnapshot {
            source_app: SourceAppInfo {
                app_id: Some(r"C:\Program Files\1Password\1password.EXE".to_owned()),
                app_name: Some("1Password".to_owned()),
                app_icon_path: None,
            },
            ..ClipboardSnapshot::default()
        };
        assert!(should_skip_snapshot(&win_snap, &list));

        let normal_snap = ClipboardSnapshot {
            source_app: SourceAppInfo {
                app_id: Some("com.apple.Safari".to_owned()),
                app_name: Some("Safari".to_owned()),
                app_icon_path: None,
            },
            ..ClipboardSnapshot::default()
        };
        assert!(!should_skip_snapshot(&normal_snap, &list));
    }

    #[test]
    fn matches_ignored_full_path_and_display_name() {
        let list = vec![IgnoredApp {
            app_id: r"C:\Program Files\Vault\SecretApp.exe".to_owned(),
            app_name: "My Secret Vault".to_owned(),
            created_at: 0,
        }];
        let by_basename = ClipboardSnapshot {
            source_app: SourceAppInfo {
                app_id: Some("secretapp.exe".to_owned()),
                app_name: Some("Other".to_owned()),
                app_icon_path: None,
            },
            ..ClipboardSnapshot::default()
        };
        assert!(should_skip_snapshot(&by_basename, &list));

        let by_name = ClipboardSnapshot {
            source_app: SourceAppInfo {
                app_id: Some("com.unrelated.id".to_owned()),
                app_name: Some("my secret vault".to_owned()),
                app_icon_path: None,
            },
            ..ClipboardSnapshot::default()
        };
        assert!(should_skip_snapshot(&by_name, &list));
    }
}
