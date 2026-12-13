//! Whether a file's access list grants anyone besides its owner.
//!
//! Windows stores that decision in a discretionary access control list. The
//! check is pure so it can be tested on every platform: an allow entry for
//! Everyone, Users, Authenticated Users, or any other principal is refused.
//! A deny entry does not by itself grant access.

/// Who an access entry names. Well-known Windows SIDs map onto the named
/// variants; the owner's own SID and Owner Rights (`S-1-3-4`) map to [`Owner`](FilePrincipal::Owner).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilePrincipal {
    Owner,
    Everyone,
    Users,
    AuthenticatedUsers,
    Other,
}

/// One discretionary access entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileAccessGrant {
    pub allow: bool,
    pub principal: FilePrincipal,
}

/// `true` only when the owner is allowed and nobody else is.
pub fn owner_only_file_access(grants: &[FileAccessGrant]) -> bool {
    let mut owner_allowed = false;
    for grant in grants {
        if !grant.allow {
            continue;
        }
        if grant.principal == FilePrincipal::Owner {
            owner_allowed = true;
        } else {
            return false;
        }
    }
    owner_allowed
}

/// Maps a Windows SID onto the principal the allow/deny check understands.
pub fn principal_for_sid(sid: &str, owner_sid: &str) -> FilePrincipal {
    let sid = sid.trim();
    if sid.eq_ignore_ascii_case(owner_sid.trim()) || sid.eq_ignore_ascii_case("S-1-3-4") {
        FilePrincipal::Owner
    } else if sid.eq_ignore_ascii_case("S-1-1-0") {
        FilePrincipal::Everyone
    } else if sid.eq_ignore_ascii_case("S-1-5-32-545") {
        FilePrincipal::Users
    } else if sid.eq_ignore_ascii_case("S-1-5-11") {
        FilePrincipal::AuthenticatedUsers
    } else {
        FilePrincipal::Other
    }
}

/// Builds grants from `allow|S-1-...` / `deny|S-1-...` lines. An unreadable
/// line is an allow for someone else, so a damaged listing cannot pass.
pub fn grants_from_acl_lines(owner_sid: &str, lines: &[&str]) -> Vec<FileAccessGrant> {
    lines
        .iter()
        .filter(|line| !line.trim().is_empty() && !line.starts_with("owner="))
        .map(|line| {
            let Some((kind, sid)) = line.trim().split_once('|') else {
                return FileAccessGrant {
                    allow: true,
                    principal: FilePrincipal::Other,
                };
            };
            FileAccessGrant {
                allow: kind.eq_ignore_ascii_case("allow"),
                principal: if kind.eq_ignore_ascii_case("allow")
                    || kind.eq_ignore_ascii_case("deny")
                {
                    principal_for_sid(sid, owner_sid)
                } else {
                    FilePrincipal::Other
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(allow: bool, principal: FilePrincipal) -> FileAccessGrant {
        FileAccessGrant { allow, principal }
    }

    #[test]
    fn an_owner_only_list_passes_and_a_grant_to_anyone_else_fails() {
        assert!(owner_only_file_access(&[grant(true, FilePrincipal::Owner)]));
        assert!(owner_only_file_access(&[
            grant(false, FilePrincipal::Everyone),
            grant(true, FilePrincipal::Owner),
        ]));
        assert!(!owner_only_file_access(&[]));
        assert!(!owner_only_file_access(&[grant(
            false,
            FilePrincipal::Owner
        )]));
        for principal in [
            FilePrincipal::Everyone,
            FilePrincipal::Users,
            FilePrincipal::AuthenticatedUsers,
            FilePrincipal::Other,
        ] {
            assert!(
                !owner_only_file_access(&[
                    grant(true, FilePrincipal::Owner),
                    grant(true, principal),
                ]),
                "{principal:?} must not be allowed"
            );
        }
    }

    #[test]
    fn well_known_sids_are_the_principals_the_decision_refuses() {
        let owner = "S-1-5-21-1-2-3-1001";
        assert_eq!(principal_for_sid(owner, owner), FilePrincipal::Owner);
        assert_eq!(principal_for_sid("S-1-3-4", owner), FilePrincipal::Owner);
        assert_eq!(principal_for_sid("S-1-1-0", owner), FilePrincipal::Everyone);
        assert_eq!(
            principal_for_sid("S-1-5-32-545", owner),
            FilePrincipal::Users
        );
        assert_eq!(
            principal_for_sid("S-1-5-11", owner),
            FilePrincipal::AuthenticatedUsers
        );
        assert_eq!(
            principal_for_sid("S-1-5-32-544", owner),
            FilePrincipal::Other
        );

        let owner_only = grants_from_acl_lines(owner, &["allow|S-1-5-21-1-2-3-1001"]);
        assert!(owner_only_file_access(&owner_only));
        for line in [
            "allow|S-1-1-0",
            "allow|S-1-5-32-545",
            "allow|S-1-5-11",
            "allow|S-1-5-32-544",
            "not a line",
        ] {
            let grants = grants_from_acl_lines(owner, &["allow|S-1-5-21-1-2-3-1001", line]);
            assert!(!owner_only_file_access(&grants), "{line}");
        }
    }
}
