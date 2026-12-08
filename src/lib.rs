// SPDX-License-Identifier: GPL-3.0-or-later
//! system-admin — local account database audit.
//!
//! Real implementation inspired by `pwck`(8)/`grpck`(8) and shadow(5)
//! semantics:
//! - Parse /etc/passwd, /etc/group, /etc/shadow (colon-separated).
//! - Shadow password-field classification: `*`/`!`/`!!` locked or
//!   passwordless, `P`/empty usable, hash-prefixed usable.
//! - Audit findings: duplicate UID/GID, extra UID-0 accounts,
//!   users with login shells but locked passwords, passwd users
//!   missing shadow entries, empty shells, group membership checks.
//!
//! Env: SIGMAOS_PASSWD, SIGMAOS_GROUP, SIGMAOS_SHADOW (test overrides).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::PathBuf;

#[derive(Debug)]
pub enum AdminError {
    Io(std::io::Error),
    Parse(String),
}
impl fmt::Display for AdminError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io: {e}"),
            Self::Parse(s) => write!(f, "parse: {s}"),
        }
    }
}
impl std::error::Error for AdminError {}
impl From<std::io::Error> for AdminError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

pub fn passwd_path() -> PathBuf {
    std::env::var("SIGMAOS_PASSWD")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/etc/passwd"))
}
pub fn group_path() -> PathBuf {
    std::env::var("SIGMAOS_GROUP")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/etc/group"))
}
pub fn shadow_path() -> PathBuf {
    std::env::var("SIGMAOS_SHADOW")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/etc/shadow"))
}

/// /etc/passwd entry (passwd(5)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswdEntry {
    pub name: String,
    pub passwd: String,
    pub uid: u32,
    pub gid: u32,
    pub gecos: String,
    pub home: String,
    pub shell: String,
}

/// /etc/group entry (group(5)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupEntry {
    pub name: String,
    pub passwd: String,
    pub gid: u32,
    /// supplementary members (explicit list; primary members not listed)
    pub members: Vec<String>,
}

/// /etc/shadow password-field status (shadow(5)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowStatus {
    /// `*` — no password login possible
    NoPassword,
    /// `!` or `!!` — locked password
    Locked,
    /// empty or `P` — usable password (P = in external db)
    Usable,
    /// hash string ($..., long hex) — password set
    Hashed,
    /// unrecognized
    Unknown,
}

impl ShadowStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::NoPassword => "nopasswd",
            Self::Locked => "locked",
            Self::Usable => "usable",
            Self::Hashed => "hashed",
            Self::Unknown => "unknown",
        }
    }
}

/// Classify a shadow `passwd` field.
pub fn classify_shadow(field: &str) -> ShadowStatus {
    match field {
        "*" => ShadowStatus::NoPassword,
        "!" | "!!" | "!$" | "!locked" => ShadowStatus::Locked,
        "" | "P" => ShadowStatus::Usable,
        s if s.starts_with('$') || (s.len() >= 8 && s.chars().all(|c| c.is_ascii_hexdigit())) => {
            ShadowStatus::Hashed
        }
        s if s.starts_with('!') => ShadowStatus::Locked,
        _ => ShadowStatus::Unknown,
    }
}

/// Parse /etc/passwd.
pub fn parse_passwd(text: &str) -> Result<Vec<PasswdEntry>, AdminError> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = t.split(':').collect();
        if f.len() < 7 {
            return Err(AdminError::Parse(format!(
                "passwd line {}: expected 7 fields, got {}",
                i + 1,
                f.len()
            )));
        }
        out.push(PasswdEntry {
            name: f[0].to_string(),
            passwd: f[1].to_string(),
            uid: f[2].parse().map_err(|_| {
                AdminError::Parse(format!("passwd line {}: bad uid {:?}", i + 1, f[2]))
            })?,
            gid: f[3].parse().map_err(|_| {
                AdminError::Parse(format!("passwd line {}: bad gid {:?}", i + 1, f[3]))
            })?,
            gecos: f[4].to_string(),
            home: f[5].to_string(),
            shell: f[6].to_string(),
        });
    }
    Ok(out)
}

/// Parse /etc/group.
pub fn parse_group(text: &str) -> Result<Vec<GroupEntry>, AdminError> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = t.split(':').collect();
        if f.len() < 4 {
            return Err(AdminError::Parse(format!(
                "group line {}: expected 4 fields, got {}",
                i + 1,
                f.len()
            )));
        }
        out.push(GroupEntry {
            name: f[0].to_string(),
            passwd: f[1].to_string(),
            gid: f[2].parse().map_err(|_| {
                AdminError::Parse(format!("group line {}: bad gid {:?}", i + 1, f[2]))
            })?,
            members: if f[3].is_empty() {
                Vec::new()
            } else {
                f[3].split(',').map(str::to_string).collect()
            },
        });
    }
    Ok(out)
}

/// Parse /etc/shadow → map name → status.
pub fn parse_shadow(text: &str) -> BTreeMap<String, ShadowStatus> {
    let mut m = BTreeMap::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some((name, rest)) = t.split_once(':') {
            let field = rest.split(':').next().unwrap_or("");
            m.insert(name.to_string(), classify_shadow(field));
        }
    }
    m
}

/// One audit finding.
#[derive(Debug, Clone)]
pub struct Finding {
    pub severity: Severity,
    pub rule: &'static str,
    pub subject: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warn,
    Error,
}
impl Severity {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// Shells that permit interactive login (nologin/false excluded).
pub fn is_login_shell(shell: &str) -> bool {
    !shell.is_empty()
        && !shell.ends_with("nologin")
        && !shell.ends_with("/false")
        && shell != "/bin/sync"
}

/// Run the full audit over loaded databases.
pub fn audit(
    passwd: &[PasswdEntry],
    groups: &[GroupEntry],
    shadow: &BTreeMap<String, ShadowStatus>,
) -> Vec<Finding> {
    let mut f = Vec::new();

    // duplicate UIDs / GIDs
    let mut uid_seen: BTreeMap<u32, Vec<&str>> = BTreeMap::new();
    for p in passwd {
        uid_seen.entry(p.uid).or_default().push(&p.name);
    }
    for (uid, names) in &uid_seen {
        if names.len() > 1 {
            f.push(Finding {
                severity: Severity::Error,
                rule: "dup-uid",
                subject: format!("uid {uid}"),
                detail: format!("shared by {}", names.join(", ")),
            });
        }
    }
    let mut gid_seen: BTreeMap<u32, Vec<&str>> = BTreeMap::new();
    for g in groups {
        gid_seen.entry(g.gid).or_default().push(&g.name);
    }
    for (gid, names) in &gid_seen {
        if names.len() > 1 {
            f.push(Finding {
                severity: Severity::Warn,
                rule: "dup-gid",
                subject: format!("gid {gid}"),
                detail: format!("shared by {}", names.join(", ")),
            });
        }
    }

    // UID-0 accounts other than root
    for p in passwd {
        if p.uid == 0 && p.name != "root" {
            f.push(Finding {
                severity: Severity::Error,
                rule: "extra-uid0",
                subject: p.name.clone(),
                detail: format!("uid 0 account ({} shell)", p.shell),
            });
        }
    }

    // login-shell users with locked/no-password shadow entries
    for p in passwd {
        if !is_login_shell(&p.shell) {
            continue;
        }
        match shadow.get(&p.name) {
            None => f.push(Finding {
                severity: Severity::Warn,
                rule: "missing-shadow",
                subject: p.name.clone(),
                detail: format!("login shell {} but no shadow entry", p.shell),
            }),
            Some(ShadowStatus::Locked) => f.push(Finding {
                severity: Severity::Info,
                rule: "locked-login-shell",
                subject: p.name.clone(),
                detail: format!("login shell {} with locked password", p.shell),
            }),
            Some(ShadowStatus::NoPassword) => f.push(Finding {
                severity: Severity::Warn,
                rule: "nopasswd-login-shell",
                subject: p.name.clone(),
                detail: format!("login shell {} with '*' password field", p.shell),
            }),
            _ => {}
        }
    }

    // empty shell on non-system accounts (uid >= 1000 or named users)
    for p in passwd {
        if p.shell.is_empty() && p.uid >= 1000 {
            f.push(Finding {
                severity: Severity::Warn,
                rule: "empty-shell",
                subject: p.name.clone(),
                detail: "empty shell field for human account".into(),
            });
        }
    }

    // group members that don't exist in passwd
    let names: BTreeSet<&str> = passwd.iter().map(|p| p.name.as_str()).collect();
    for g in groups {
        for m in &g.members {
            if !names.contains(m.as_str()) {
                f.push(Finding {
                    severity: Severity::Warn,
                    rule: "ghost-member",
                    subject: format!("{}:{}", g.name, m),
                    detail: "group member not in passwd".into(),
                });
            }
        }
    }

    // primary gid missing from group db
    let gids: BTreeSet<u32> = groups.iter().map(|g| g.gid).collect();
    for p in passwd {
        if !gids.contains(&p.gid) && p.uid >= 1000 {
            f.push(Finding {
                severity: Severity::Info,
                rule: "missing-primary-group",
                subject: p.name.clone(),
                detail: format!("primary gid {} has no group entry", p.gid),
            });
        }
    }

    f.sort_by(|a, b| {
        // errors first, then warnings, then info; rule+subject tiebreak
        (b.severity as u8, &a.rule, &a.subject).cmp(&(a.severity as u8, &b.rule, &b.subject))
    });
    f
}

/// Loaded account databases.
pub type Databases = (
    Vec<PasswdEntry>,
    Vec<GroupEntry>,
    BTreeMap<String, ShadowStatus>,
);

/// Load live databases (paths overridable via env).
pub fn load_live() -> Result<Databases, AdminError> {
    let pw = parse_passwd(&fs::read_to_string(passwd_path())?)?;
    let gr = parse_group(&fs::read_to_string(group_path())?)?;
    // shadow may be unreadable without root — degrade gracefully
    let sh = fs::read_to_string(shadow_path())
        .map(|t| parse_shadow(&t))
        .unwrap_or_default();
    Ok((pw, gr, sh))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_classify() {
        assert_eq!(classify_shadow("*"), ShadowStatus::NoPassword);
        assert_eq!(classify_shadow("!"), ShadowStatus::Locked);
        assert_eq!(classify_shadow("!!"), ShadowStatus::Locked);
        assert_eq!(classify_shadow("$6$abc$def"), ShadowStatus::Hashed);
        assert_eq!(classify_shadow("P"), ShadowStatus::Usable);
        assert_eq!(classify_shadow(""), ShadowStatus::Usable);
        assert_eq!(classify_shadow("!$6$x"), ShadowStatus::Locked);
    }

    #[test]
    fn parse_passwd_line() {
        let t =
            "root:x:0:0:root:/root:/bin/bash\ndaemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\n";
        let v = parse_passwd(t).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].uid, 0);
        assert_eq!(v[1].shell, "/usr/sbin/nologin");
        assert!(!is_login_shell("/usr/sbin/nologin"));
        assert!(is_login_shell("/bin/bash"));
    }

    #[test]
    fn parse_group_members() {
        let t = "sudo:x:27:alice,bob\nusers:x:100:\n";
        let v = parse_group(t).unwrap();
        assert_eq!(v[0].members, vec!["alice", "bob"]);
        assert!(v[1].members.is_empty());
    }

    #[test]
    fn audit_finds_issues() {
        let pw = parse_passwd(
            "root:x:0:0::/root:/bin/bash\nadmin:x:0:0::/home/admin:/bin/bash\n\
             alice:x:1000:1000::/home/alice:/bin/bash\nbob:x:1001:1001::/home/bob:\n\
             carol:x:1002:100::/home/carol:/bin/zsh\n",
        )
        .unwrap();
        let gr = parse_group("users:x:100:alice,ghost\n").unwrap();
        let mut sh = BTreeMap::new();
        sh.insert("root".into(), ShadowStatus::Hashed);
        sh.insert("admin".into(), ShadowStatus::Hashed);
        sh.insert("alice".into(), ShadowStatus::Locked);
        // bob has no shadow entry
        let f = audit(&pw, &gr, &sh);
        let rules: Vec<&str> = f.iter().map(|x| x.rule).collect();
        assert!(rules.contains(&"extra-uid0"));
        assert!(rules.contains(&"locked-login-shell")); // alice
        assert!(rules.contains(&"missing-shadow")); // bob has empty shell → wait
        assert!(rules.contains(&"ghost-member")); // ghost in users
    }

    #[test]
    fn malformed_passwd() {
        assert!(parse_passwd("only:three:fields\n").is_err());
        assert!(parse_passwd("a:x:notanum:1::/h:/bin/sh\n").is_err());
    }
}
