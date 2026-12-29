---
title: Access Control (RBAC)
description: Role-based access control to restrict which repos and file paths are visible in search results.
tags: [access-control, rbac, security, guide]
status: draft
category: guide
---

# Access Control (RBAC)

Bobbin supports role-based access control to restrict which repos and file paths are visible in search results. This is especially useful in multi-agent environments like Gas Town, where different agents should only see repos relevant to their domain.

## How It Works

Filtering happens **post-search, pre-response**: the search engine runs against the full index, then results from denied repos/paths are stripped. This keeps relevance ranking intact while enforcing access boundaries.

Role rules cover these surfaces:

- **CLI**: `search`, `grep`, `context`, `similar`, `impact`, `review`, and rows from other repositories in `related`.
- **Hooks**: the code added to a prompt (`hook inject-context`), and searches started by saved queries and reaction rules.
- **HTTP**: `/chunk/{id}`, `/read`, `/search`, `/grep`, `/context`, `/similar`, `/refs`, `/symbols`, `/impact`, `/review`, `/related`, `/deps`, `/hotspots`, `/history`, `/repos`, and `/repos/{name}/files`.

- **MCP** filters local `read_chunk` with the server role and sends that role to remote `/read`. Remote enforcement requires a server with this change.

Restricted file reads require `repo` and a repository-relative `file` in a checkout below the configured repository prefix (normally `repos/`). Workspace paths, single-root fallbacks and symlink aliases are refused. Path-only clients, including remote error-hook reads, will omit this content under restricted roles.

Roles are caller-supplied filters. They do not authenticate callers.

### Where role rules do not apply

The surfaces below return results **without a role check**. Do not rely on role rules to hide a repository from someone who can use them. Keep that repository out of the index instead.

- **CLI `refs`**: `find`, `symbols`, and `callees`.
- **CLI `hotspots`**: every matching file in the checkout is listed.
- **CLI `related`**: rows from the same repository. They are shown without a repository name.
- **Other CLI commands that read the index or git history**, such as `deps`, `history`, and `log`.
- **Prompt hook** (`hook inject-context`): the names of co-changing files it suggests when every match was already shown in the session.
- **Tool-result hook** (`hook post-tool-use`): semantic matches, co-changing files, symbol references, and the functions those symbols call.
- **Error hook** (`hook post-tool-use-failure`): code from files named in the error, code from their co-changing files, and the semantic search used when no file matches. With a remote server, only that last search is sent with your role.
- **Compaction hook** (`hook session-context`): symbols and co-changing files for recently changed files.
- **HTTP**: `/beads`, `/archive/*`, and `/injections/{id}`, which returns the stored text of an earlier injection.
- **MCP tools**: all except `read_chunk` and rows from other repositories in `related`.

For contributors: `ContextConfig.access` defaults to a filter that allows everything. Code that builds a context without setting this field gets unfiltered results and no warning.

### Which repository a result belongs to

Rules match the repository recorded when a file was indexed (`bobbin index --repo`, or the name of the source directory), not a name guessed from the path. Indexed paths are relative to their repository, so `src/lib.rs` can exist in several of them, and the first folder of a path is not a repository name.

- **Issues** belong to the project in their key: `beads:<project>:<id>`.
- **Paths without a recorded repository** (co-change and import relations) are looked up in the index. If several repositories hold the path, all of them must be allowed.
- **Unknown owner**: the result is shown only to roles that no repository rule restricts. If results disappear for this reason, index the source again.

`deny_paths` patterns match the path relative to its repository, first folder included.

## Role Resolution

Your role is resolved in priority order:

| Priority | Source | Example |
|----------|--------|---------|
| 1 | `--role` CLI flag | `bobbin search --role human "auth"` |
| 2 | `BOBBIN_ROLE` env var | `export BOBBIN_ROLE=human` |
| 3 | `GT_ROLE` env var | Set by Gas Town automatically |
| 4 | `BD_ACTOR` env var | Set by Gas Town automatically |
| 5 | Default | `"default"` |

Gas Town agents get filtering for free — their `BD_ACTOR` is already set.

## Configuration

Add an `[access]` section to `.bobbin/config.toml`:

```toml
[access]
# When true, repos not in any deny list are visible to all roles.
# When false, repos must be explicitly allowed. Default: true.
default_allow = true

# Human sees everything
[[access.roles]]
name = "human"
allow = ["*"]

# Default role: exclude personal repos
[[access.roles]]
name = "default"
deny = ["cv", "resume", "personal-planning"]

# Aegis crew: infra-focused repos
[[access.roles]]
name = "aegis/crew/*"
allow = ["aegis", "bobbin", "gastown", "homelab-mcp", "goldblum", "hla-records"]
deny = ["cv", "resume", "personal-planning"]

# Specific agent override
[[access.roles]]
name = "aegis/crew/ian"
allow = ["aegis", "bobbin", "personal-planning"]
deny = []

# Path-level restrictions within allowed repos
[[access.roles]]
name = "bobbin/*"
allow = ["bobbin", "homelab-mcp"]
deny_paths = ["harnesses/*/CLAUDE.md", "crew/*/CLAUDE.md"]
```

## Role Matching

Roles match hierarchically — most specific wins:

1. **Exact match**: `aegis/crew/ian` matches role named `aegis/crew/ian`
2. **Wildcard match**: `aegis/crew/ian` matches `aegis/crew/*` (prefix `/*`)
3. **Less specific wildcard**: `aegis/polecats/alpha` matches `aegis/*`
4. **Unknown role** denies all repositories when roles are configured. The `default` role applies when selected explicitly or when no role was supplied by flags or environment.
5. **No roles** follows `default_allow`, which is true when the access section is absent. An invalid path pattern denies the entire matched role.

## Deny Precedence

- **Deny always beats allow**: `deny = ["secret-repo"]` wins even with `allow = ["*"]`
- **deny_paths**: glob patterns that block specific file paths within allowed repos
- **default_allow**: controls visibility of repos not mentioned in any rule

## Examples

### Lock down everything, grant explicitly

```toml
[access]
default_allow = false

[[access.roles]]
name = "human"
allow = ["*"]

[[access.roles]]
name = "default"
allow = ["bobbin"]
```

The `default` role sees only `bobbin`. The `human` role sees everything. Other roles see no repositories.

### Block sensitive paths

```toml
[[access.roles]]
name = "default"
deny = ["cv"]
deny_paths = ["harnesses/*/CLAUDE.md", ".env*", "secrets/**"]
```

### HTTP API usage

```text
GET /search?q=auth+flow&role=aegis/crew/ian
GET /context?q=fix+login&role=human
```

## No Config = No Filtering

If there's no `[access]` section in config.toml, RBAC is completely disabled and all repos are visible to all callers. This is the default for backward compatibility.
