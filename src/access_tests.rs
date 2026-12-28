//! Tests for role-based repository filtering (sidecar of `access.rs`).

use super::*;
use crate::config::RoleConfig;

fn make_config(default_allow: bool, roles: Vec<RoleConfig>) -> AccessConfig {
    AccessConfig {
        default_allow,
        roles,
    }
}

fn role(name: &str, allow: &[&str], deny: &[&str]) -> RoleConfig {
    RoleConfig {
        name: name.to_string(),
        allow: allow.iter().map(|s| s.to_string()).collect(),
        deny: deny.iter().map(|s| s.to_string()).collect(),
        deny_paths: vec![],
    }
}

fn role_with_paths(name: &str, allow: &[&str], deny: &[&str], deny_paths: &[&str]) -> RoleConfig {
    RoleConfig {
        name: name.to_string(),
        allow: allow.iter().map(|s| s.to_string()).collect(),
        deny: deny.iter().map(|s| s.to_string()).collect(),
        deny_paths: deny_paths.iter().map(|s| s.to_string()).collect(),
    }
}

#[test]
fn test_no_config_allows_everything() {
    let config = make_config(true, vec![]);
    let filter = RepoFilter::from_config(&config, "anything");
    assert!(filter.is_allowed("platform"));
    assert!(filter.is_allowed("private-notes"));
    assert!(filter.is_allowed("diary"));
}

#[test]
fn test_default_role_deny() {
    let config = make_config(
        true,
        vec![role("default", &[], &["private-notes", "diary", "journal"])],
    );
    let filter = RepoFilter::from_config(&config, "default");
    assert!(filter.is_allowed("platform"));
    assert!(filter.is_allowed("engine"));
    assert!(!filter.is_allowed("private-notes"));
    assert!(!filter.is_allowed("diary"));
    assert!(!filter.is_allowed("journal"));
}

#[test]
fn test_human_sees_everything() {
    let config = make_config(
        true,
        vec![
            role("default", &[], &["private-notes", "diary"]),
            role("human", &["*"], &[]),
        ],
    );
    let filter = RepoFilter::from_config(&config, "human");
    assert!(filter.is_allowed("private-notes"));
    assert!(filter.is_allowed("diary"));
    assert!(filter.is_allowed("platform"));
}

#[test]
fn test_deny_overrides_allow() {
    let config = make_config(true, vec![role("test", &["*"], &["secret-repo"])]);
    let filter = RepoFilter::from_config(&config, "test");
    assert!(filter.is_allowed("platform"));
    assert!(!filter.is_allowed("secret-repo"));
}

#[test]
fn test_wildcard_role_matching() {
    let config = make_config(
        false,
        vec![role("platform/*", &["platform", "engine", "tooling"], &[])],
    );
    let filter = RepoFilter::from_config(&config, "platform/crew/ana");
    assert!(filter.is_allowed("platform"));
    assert!(filter.is_allowed("engine"));
    assert!(!filter.is_allowed("private-notes"));
}

#[test]
fn test_most_specific_wildcard_wins() {
    let config = make_config(
        false,
        vec![
            role("platform/*", &["platform", "engine"], &[]),
            role(
                "platform/crew/*",
                &["platform", "engine", "tooling", "helpers"],
                &[],
            ),
        ],
    );
    // platform/crew/ana should match platform/crew/* (more specific) over platform/*
    let filter = RepoFilter::from_config(&config, "platform/crew/ana");
    assert!(filter.is_allowed("helpers"));

    // platform/workers/alpha should match platform/* (less specific)
    let filter2 = RepoFilter::from_config(&config, "platform/workers/alpha");
    assert!(!filter2.is_allowed("helpers"));
    assert!(filter2.is_allowed("engine"));
}

#[test]
fn test_exact_match_over_wildcard() {
    let config = make_config(
        false,
        vec![
            role("platform/*", &["platform"], &[]),
            role(
                "platform/crew/ana",
                &["platform", "engine", "private-notes"],
                &[],
            ),
        ],
    );
    let filter = RepoFilter::from_config(&config, "platform/crew/ana");
    assert!(filter.is_allowed("private-notes"));
}

#[test]
fn test_default_allow_false_no_match() {
    let config = make_config(false, vec![role("human", &["*"], &[])]);
    // Unknown role, no default role defined, default_allow=false
    let filter = RepoFilter::from_config(&config, "random-agent");
    assert!(!filter.is_allowed("platform"));
}

#[test]
fn default_deny_without_roles_still_denies() {
    let filter = RepoFilter::from_config(&make_config(false, vec![]), "default");
    assert!(!filter.is_allowed("alpha"));
}

#[test]
fn stored_repo_decides_for_identical_relative_paths() {
    // Each role may read alpha and must not read beta.
    for (allow, deny, default_allow) in [
        (&[][..], &["beta"][..], true),
        (&["alpha"][..], &[][..], true),
        (&["alpha"][..], &[][..], false),
        (&["alpha", "beta"][..], &["beta"][..], false),
        (&["*"][..], &["beta"][..], false),
    ] {
        let config = make_config(default_allow, vec![role("reader", allow, deny)]);
        let filter = RepoFilter::from_config(&config, "reader");
        for path in [
            "src/lib.rs",
            "alpha/src/lib.rs",
            "beta/src/lib.rs",
            "Makefile",
        ] {
            assert!(filter.is_result_allowed(Some("alpha"), path), "{path}");
            assert!(!filter.is_result_allowed(Some("beta"), path), "{path}");
        }
    }
}

#[test]
fn unknown_owner_is_visible_only_without_repo_rules() {
    let visible = |default_allow, allow: &[&str], deny: &[&str]| {
        let config = make_config(default_allow, vec![role("reader", allow, deny)]);
        let filter = RepoFilter::from_config(&config, "reader");
        let answers = [None, Some(""), Some(" ")]
            .map(|repo| filter.is_result_allowed(repo, "alpha/src/lib.rs"));
        assert!(answers.iter().all(|a| *a == answers[0]));
        answers[0]
    };
    assert!(RepoFilter::allow_all().is_path_allowed("src/lib.rs"));
    assert!(visible(true, &[], &[]));
    assert!(visible(false, &["*"], &[]));
    // Any repo rule could apply to the unknown owner, even if the first folder
    // is an allowed name.
    assert!(!visible(true, &[], &["beta"]));
    assert!(!visible(true, &["alpha"], &[]));
    assert!(!visible(false, &[], &[]));
}

#[test]
fn an_explicit_checkout_path_can_deny_but_not_allow() {
    let config = make_config(true, vec![role("reader", &[], &["beta"])]);
    let filter = RepoFilter::from_config(&config, "reader");
    for path in ["repos/beta/src/lib.rs", "/srv/repos/beta/src/lib.rs"] {
        assert!(!filter.is_path_allowed(path), "{path}");
        assert!(!filter.is_result_allowed(Some("alpha"), path), "{path}");
    }
    for path in ["repos/alpha/src/lib.rs", "/srv/repos/alpha/src/lib.rs"] {
        assert!(filter.is_path_allowed(path), "{path}");
        assert!(!filter.is_result_allowed(Some("beta"), path), "{path}");
    }
}

#[test]
fn a_path_shared_by_several_repos_needs_all_of_them() {
    let config = make_config(true, vec![role("reader", &[], &["beta"])]);
    let filter = RepoFilter::from_config(&config, "reader");
    let repos = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    assert!(filter.is_allowed_in_all(&repos(&["alpha", "gamma"]), "src/lib.rs"));
    assert!(!filter.is_allowed_in_all(&repos(&["alpha", "beta"]), "src/lib.rs"));
    assert!(!filter.is_allowed_in_all(&repos(&[]), "src/lib.rs"));
    assert!(RepoFilter::allow_all().is_allowed_in_all(&repos(&[]), "src/lib.rs"));
}

#[test]
fn path_rules_apply_to_every_stored_form_of_a_path() {
    let config = make_config(
        true,
        vec![role_with_paths(
            "reader",
            &[],
            &["beta"],
            &["secrets/*.key"],
        )],
    );
    let filter = RepoFilter::from_config(&config, "reader");
    for path in [
        "secrets/a.key",
        "repos/alpha/secrets/a.key",
        "/srv/repos/alpha/secrets/a.key",
        "/srv/alpha/secrets/a.key",
    ] {
        assert!(!filter.is_result_allowed(Some("alpha"), path), "{path}");
    }
    assert!(filter.is_result_allowed(Some("alpha"), "secrets/readme.md"));
    assert!(filter.is_result_allowed(Some("alpha"), "docs/secrets/a.key"));
}

#[test]
fn issue_rows_belong_to_the_project_in_their_key() {
    let config = make_config(true, vec![role("reader", &["alpha"], &[])]);
    let filter = RepoFilter::from_config(&config, "reader");
    assert!(filter.is_result_allowed(Some(BEADS_HASH_REPO), "beads:alpha:a-1"));
    assert!(!filter.is_result_allowed(Some(BEADS_HASH_REPO), "beads:beta:b-1"));
    // Only the issue source may use the key form; elsewhere it is a file name.
    assert!(!filter.is_result_allowed(Some("beta"), "beads:alpha:a-1"));

    let config = make_config(true, vec![role("reader", &[], &[BEADS_HASH_REPO])]);
    let filter = RepoFilter::from_config(&config, "reader");
    assert!(!filter.is_result_allowed(Some(BEADS_HASH_REPO), "beads:alpha:a-1"));
}

#[test]
fn test_bead_access_scoped_to_rig() {
    // A role that denies the `artwork` repo must also be denied artwork beads.
    let config = make_config(true, vec![role("platform", &[], &["artwork"])]);
    let filter = RepoFilter::from_config(&config, "platform");
    // Code from artwork denied (baseline).
    assert!(!filter.is_path_allowed("/var/lib/engine/repos/artwork/src/x.rs"));
    // Bead from the artwork project must ALSO be denied .
    assert!(!filter.is_path_allowed("beads:artwork:art-x"));
    // Beads from an allowed rig still pass.
    assert!(filter.is_path_allowed("beads:platform:platform-h8x"));
}

#[test]
fn test_bead_hq_human_only_deny() {
    // ops beads gated to humans via an agent-role deny.
    let config = make_config(
        true,
        vec![role("human", &["*"], &[]), role("default", &[], &["ops"])],
    );
    let agent = RepoFilter::from_config(&config, "default");
    assert!(!agent.is_path_allowed("beads:ops:ops-secret"));
    let human = RepoFilter::from_config(&config, "human");
    assert!(human.is_path_allowed("beads:ops:ops-secret"));
}

#[test]
fn test_resolve_role_explicit() {
    assert_eq!(RepoFilter::resolve_role(Some("human")), "human");
}

#[test]
fn test_resolve_role_default() {
    // Clear env vars to test default
    std::env::remove_var("BOBBIN_ROLE");
    std::env::remove_var("GT_ROLE");
    std::env::remove_var("BD_ACTOR");
    assert_eq!(RepoFilter::resolve_role(None), "default");
}

#[test]
fn test_config_toml_roundtrip() {
    let config = AccessConfig {
        default_allow: true,
        roles: vec![
            RoleConfig {
                name: "human".to_string(),
                allow: vec!["*".to_string()],
                deny: vec![],
                deny_paths: vec![],
            },
            RoleConfig {
                name: "default".to_string(),
                allow: vec![],
                deny: vec!["diary".to_string(), "journal".to_string()],
                deny_paths: vec![],
            },
        ],
    };
    let serialized = toml::to_string_pretty(&config).unwrap();
    let deserialized: AccessConfig = toml::from_str(&serialized).unwrap();
    assert_eq!(deserialized.default_allow, true);
    assert_eq!(deserialized.roles.len(), 2);
    assert_eq!(deserialized.roles[0].name, "human");
    assert_eq!(deserialized.roles[1].deny, vec!["diary", "journal"]);
}

#[test]
fn test_backward_compat_no_access_section() {
    // Config TOML without [access] section should deserialize with defaults
    let toml_str = r#"
[embedding]
model = "all-MiniLM-L6-v2"
"#;
    let config: crate::config::Config = toml::from_str(toml_str).unwrap();
    assert!(config.access.default_allow);
    assert!(config.access.roles.is_empty());
    let filter = RepoFilter::from_config(&config.access, "anything");
    assert!(filter.is_allowed("any-repo"));
}

#[test]
fn test_deny_paths_filters_files() {
    let config = make_config(
        true,
        vec![role_with_paths(
            "default",
            &[],
            &["diary"],
            &["harnesses/*/CLAUDE.md"],
        )],
    );
    let filter = RepoFilter::from_config(&config, "default");

    // Denied repos still denied
    assert!(!filter.is_path_allowed("/var/lib/engine/repos/diary/journal.md"));

    // Denied paths within allowed repos
    assert!(!filter.is_path_allowed("/var/lib/engine/repos/platform/harnesses/ana/CLAUDE.md"));

    // Allowed paths in allowed repos
    assert!(filter.is_path_allowed("/var/lib/engine/repos/platform/src/main.rs"));
}

#[test]
fn test_deny_paths_no_patterns_allows_all() {
    let config = make_config(true, vec![role("default", &[], &[])]);
    let filter = RepoFilter::from_config(&config, "default");

    // Everything allowed when no deny_paths
    assert!(filter.is_path_allowed("/var/lib/engine/repos/platform/harnesses/ana/CLAUDE.md"));
    assert!(filter.is_path_allowed("/var/lib/engine/repos/platform/src/main.rs"));
}

#[test]
fn test_filter_vec_by_path() {
    let config = make_config(
        true,
        vec![role_with_paths(
            "default",
            &[],
            &[],
            &["harnesses/*/CLAUDE.md"],
        )],
    );
    let filter = RepoFilter::from_config(&config, "default");

    let items = vec![
        "/var/lib/engine/repos/platform/src/main.rs",
        "/var/lib/engine/repos/platform/harnesses/ana/CLAUDE.md",
        "/var/lib/engine/repos/platform/docs/design.md",
    ];
    let filtered = filter.filter_vec_by_path(items, |item| (Some("platform"), item));
    assert_eq!(
        filtered,
        vec![
            "/var/lib/engine/repos/platform/src/main.rs",
            "/var/lib/engine/repos/platform/docs/design.md",
        ]
    );
}

#[test]
fn test_deny_paths_config_roundtrip() {
    let toml_str = r#"
default_allow = true

[[roles]]
name = "default"
deny = ["diary"]
deny_paths = ["harnesses/*/CLAUDE.md", "crew/*/CLAUDE.md"]
"#;
    let config: AccessConfig = toml::from_str(toml_str).unwrap();
    assert_eq!(config.roles[0].deny_paths.len(), 2);
    assert_eq!(config.roles[0].deny_paths[0], "harnesses/*/CLAUDE.md");

    let filter = RepoFilter::from_config(&config, "default");
    assert!(!filter.is_path_allowed("/var/lib/engine/repos/platform/harnesses/ana/CLAUDE.md"));
    assert!(filter.is_path_allowed("/var/lib/engine/repos/platform/src/main.rs"));
}

#[test]
fn access_refuses_unknown_roles_and_invalid_path_rules() {
    for roles in [
        vec![role("reader", &["*"], &[])],
        vec![role("default", &["*"], &[])],
        vec![role_with_paths("other", &["*"], &[], &["["])],
    ] {
        let filter = RepoFilter::from_config(&make_config(true, roles), "other");
        assert!(!filter.is_result_allowed(Some("beta"), "src/lib.rs"));
        assert!(!filter.is_unrestricted());
    }
}
