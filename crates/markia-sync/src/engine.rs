use chrono::{DateTime, Utc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncAction {
    Noop,
    PushLocal,
    DeleteRemote,
    PullRemote,
    DeleteLocal,
    ConvergedUpdateBase,
    ThreeWayMerge,
    /// Local modified while remote deleted — preserve local & push back
    ReviveLocalOverRemoteDelete,
    /// Remote modified while local deleted — restore remote & notify user
    RestoreRemoteOverLocalDelete,
}

/// Evaluate the 9-scenario three-way sync decision matrix for a single logical path.
/// `None` represents non-existent or tombstoned (`deleted = true`).
pub fn decide_sync_action(
    base_hash: Option<&str>,
    local_hash: Option<&str>,
    remote_hash: Option<&str>,
) -> SyncAction {
    if local_hash == base_hash && remote_hash == base_hash {
        return SyncAction::Noop;
    }

    if local_hash != base_hash && remote_hash == base_hash {
        return match local_hash {
            Some(_) => SyncAction::PushLocal,
            None => SyncAction::DeleteRemote,
        };
    }

    if local_hash == base_hash && remote_hash != base_hash {
        return match remote_hash {
            Some(_) => SyncAction::PullRemote,
            None => SyncAction::DeleteLocal,
        };
    }

    // Both sides changed relative to base
    if local_hash == remote_hash {
        return SyncAction::ConvergedUpdateBase;
    }

    match (local_hash, remote_hash) {
        (Some(_), Some(_)) => SyncAction::ThreeWayMerge,
        (Some(_), None) => SyncAction::ReviveLocalOverRemoteDelete,
        (None, Some(_)) => SyncAction::RestoreRemoteOverLocalDelete,
        (None, None) => SyncAction::Noop,
    }
}

/// Generate a safe conflict copy path preserving extension, e.g.:
/// `notes/arch.md` -> `notes/arch (conflict-MacBook-20261227-193500).md`
pub fn format_conflict_path(
    original_path: &str,
    remote_device_name: &str,
    now: DateTime<Utc>,
) -> String {
    let safe_device: String = remote_device_name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let ts = now.format("%Y%m%d-%H%M%S");
    let suffix = format!(" (conflict-{}-{})", safe_device, ts);

    match original_path.rsplit_once('.') {
        Some((stem, ext)) if !ext.contains('/') => format!("{}{}.{}", stem, suffix, ext),
        _ => format!("{}{}", original_path, suffix),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_matrix_covers_all_core_cases() {
        assert_eq!(decide_sync_action(Some("a"), Some("a"), Some("a")), SyncAction::Noop);
        assert_eq!(decide_sync_action(Some("a"), Some("b"), Some("a")), SyncAction::PushLocal);
        assert_eq!(decide_sync_action(Some("a"), None, Some("a")), SyncAction::DeleteRemote);
        assert_eq!(decide_sync_action(Some("a"), Some("a"), Some("c")), SyncAction::PullRemote);
        assert_eq!(decide_sync_action(Some("a"), Some("a"), None), SyncAction::DeleteLocal);
        assert_eq!(
            decide_sync_action(Some("a"), Some("b"), Some("b")),
            SyncAction::ConvergedUpdateBase
        );
        assert_eq!(
            decide_sync_action(Some("a"), Some("b"), Some("c")),
            SyncAction::ThreeWayMerge
        );
        assert_eq!(
            decide_sync_action(Some("a"), Some("b"), None),
            SyncAction::ReviveLocalOverRemoteDelete
        );
        assert_eq!(
            decide_sync_action(Some("a"), None, Some("c")),
            SyncAction::RestoreRemoteOverLocalDelete
        );
    }

    #[test]
    fn formats_conflict_copy_path_cleanly() {
        let dt = DateTime::parse_from_rfc3339("2026-12-27T19:35:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let out = format_conflict_path("notes/sync.md", "MacBook Pro", dt);
        assert_eq!(out, "notes/sync (conflict-MacBook-Pro-20261227-193500).md");
    }
}
