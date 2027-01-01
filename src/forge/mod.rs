//! Forge selection and file browsing URLs.

/// Known forge types with their URL patterns for file browsing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum ForgeType {
    GitHub,
    GitLab,
    Forgejo, // also covers Gitea
    Bitbucket,
}

impl ForgeType {
    /// Returns the URL template suffix for browsing a file at a line.
    /// Template uses `{path}` and `{line}` placeholders.
    fn file_template(&self) -> &'static str {
        match self {
            ForgeType::GitHub => "/blob/main/{path}#L{line}",
            ForgeType::GitLab => "/-/blob/main/{path}#L{line}",
            ForgeType::Forgejo => "/src/branch/main/{path}#L{line}",
            ForgeType::Bitbucket => "/src/main/{path}#{path}-{line}",
        }
    }
}

/// Detect the forge type from a hostname.
///
/// Uses well-known SaaS hosts plus heuristics for self-hosted instances.
fn detect_forge(host: &str) -> ForgeType {
    let h = host.to_lowercase();
    if h == "github.com" || h.ends_with(".github.com") {
        return ForgeType::GitHub;
    }
    if h == "gitlab.com" || h.ends_with(".gitlab.com") {
        return ForgeType::GitLab;
    }
    if h == "bitbucket.org" || h.ends_with(".bitbucket.org") {
        return ForgeType::Bitbucket;
    }
    // Self-hosted: check if host contains forge name hints
    if h.contains("gitlab") {
        return ForgeType::GitLab;
    }
    if h.contains("bitbucket") {
        return ForgeType::Bitbucket;
    }
    // Default to Forgejo/Gitea for self-hosted (most common for homelab)
    ForgeType::Forgejo
}

/// Extract the hostname from a web base URL.
fn host_from_url(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    // host might include port
    Some(rest.split('/').next()?.split(':').next()?)
}

/// Build a full file-browse URL template from a base URL.
///
/// If `remote_template` is configured, uses it. Otherwise auto-detects the
/// forge type from the host and applies the correct URL pattern.
/// `forge_overrides` lets users override detection for specific hosts.
pub(crate) fn build_source_url(
    base: &str,
    remote_template: &str,
    repo_name: &str,
    forge_overrides: &std::collections::HashMap<String, String>,
) -> String {
    if !remote_template.is_empty() {
        return remote_template
            .replace("{remote_base}", base)
            .replace("{repo}", repo_name);
    }

    // Auto-detect forge type from the base URL host
    let forge = host_from_url(base)
        .map(|host| {
            // Check user overrides first
            if let Some(override_type) = forge_overrides.get(host) {
                match override_type.to_lowercase().as_str() {
                    "github" => ForgeType::GitHub,
                    "gitlab" => ForgeType::GitLab,
                    "forgejo" | "gitea" => ForgeType::Forgejo,
                    "bitbucket" => ForgeType::Bitbucket,
                    _ => detect_forge(host),
                }
            } else {
                detect_forge(host)
            }
        })
        .unwrap_or(ForgeType::Forgejo);

    format!("{}{}", base.trim_end_matches('/'), forge.file_template())
}

#[cfg(test)]
mod tests;
