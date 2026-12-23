use super::*;

#[test]
fn test_detect_forge_github() {
    assert_eq!(detect_forge("github.com"), ForgeType::GitHub);
}

#[test]
fn test_detect_forge_gitlab() {
    assert_eq!(detect_forge("gitlab.com"), ForgeType::GitLab);
    assert_eq!(detect_forge("gitlab.internal.corp"), ForgeType::GitLab);
}

#[test]
fn test_detect_forge_bitbucket() {
    assert_eq!(detect_forge("bitbucket.org"), ForgeType::Bitbucket);
}

#[test]
fn test_detect_forge_selfhosted_default() {
    // Unknown self-hosted → Forgejo
    assert_eq!(detect_forge("git.example"), ForgeType::Forgejo);
    assert_eq!(detect_forge("code.internal.com"), ForgeType::Forgejo);
}

#[test]
fn test_build_source_url_auto_github() {
    let overrides = std::collections::HashMap::new();
    let url = build_source_url("https://github.com/owner/repo", "", "repo", &overrides);
    assert_eq!(
        url,
        "https://github.com/owner/repo/blob/main/{path}#L{line}"
    );
}

#[test]
fn test_build_source_url_auto_forgejo() {
    let overrides = std::collections::HashMap::new();
    let url = build_source_url(
        "http://git.example:3000/stiwi/bobbin",
        "",
        "bobbin",
        &overrides,
    );
    assert_eq!(
        url,
        "http://git.example:3000/stiwi/bobbin/src/branch/main/{path}#L{line}"
    );
}

#[test]
fn test_build_source_url_with_template_override() {
    let overrides = std::collections::HashMap::new();
    let url = build_source_url(
        "https://github.com/owner/repo",
        "{remote_base}/tree/develop/{path}#L{line}",
        "repo",
        &overrides,
    );
    assert_eq!(
        url,
        "https://github.com/owner/repo/tree/develop/{path}#L{line}"
    );
}

#[test]
fn test_build_source_url_with_forge_override() {
    let mut overrides = std::collections::HashMap::new();
    overrides.insert("git.example".to_string(), "gitlab".to_string());
    let url = build_source_url(
        "http://git.example:3000/stiwi/bobbin",
        "",
        "bobbin",
        &overrides,
    );
    // git.example overridden to gitlab
    assert_eq!(
        url,
        "http://git.example:3000/stiwi/bobbin/-/blob/main/{path}#L{line}"
    );
}

#[test]
fn test_host_from_url() {
    assert_eq!(
        host_from_url("https://github.com/owner/repo"),
        Some("github.com")
    );
    assert_eq!(
        host_from_url("http://git.example:3000/stiwi/bobbin"),
        Some("git.example")
    );
    assert_eq!(host_from_url("not-a-url"), None);
}

#[test]
fn overrides_take_precedence_over_known_hosts_and_ignore_value_case() {
    let base = "https://gitlab.com:443/team/project/";
    for (name, suffix) in [
        ("GitHub", "/blob/main/{path}#L{line}"),
        ("Forgejo", "/src/branch/main/{path}#L{line}"),
        ("GiTeA", "/src/branch/main/{path}#L{line}"),
        ("Bitbucket", "/src/main/{path}#{path}-{line}"),
        ("unknown", "/-/blob/main/{path}#L{line}"),
    ] {
        let overrides = std::collections::HashMap::from([("gitlab.com".into(), name.into())]);
        assert_eq!(
            build_source_url(base, "", "project", &overrides),
            format!("https://gitlab.com:443/team/project{suffix}")
        );
    }
}

#[test]
fn custom_template_precedes_host_override() {
    let overrides = std::collections::HashMap::from([("github.com".into(), "gitlab".into())]);
    assert_eq!(
        build_source_url(
            "https://github.com/team/repo",
            "{remote_base}/view/{repo}/{path}:{line}",
            "project",
            &overrides,
        ),
        "https://github.com/team/repo/view/project/{path}:{line}"
    );
}
