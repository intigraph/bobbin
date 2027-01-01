//! One owner and one credential snapshot per board read.
use super::board_url;
use crate::config::BeadsConfig;
use anyhow::{ensure, Context, Result};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
use reqwest::{Client, Url};
use std::net::IpAddr;

pub(super) struct BoardClient<'a> {
    pub base: &'a str,
    pub http: Client,
}

impl<'a> BoardClient<'a> {
    pub fn new(config: &'a BeadsConfig, db: &str) -> Result<Self> {
        let base = board_url(config, db)?;
        let mut headers = HeaderMap::new();
        if let Some(owner) = config.seeds.owners.get(db) {
            if let Some(path) = &owner.token_file {
                check_transport(base, &owner.allow_plain_http_hosts)?;
                let contents =
                    std::fs::read_to_string(path).context("reading board owner token_file")?;
                let token = contents.strip_suffix('\n').unwrap_or(&contents);
                let token = token.strip_suffix('\r').unwrap_or(token);
                // Bearer credentials allow trailing padding, never embedded whitespace.
                let value = token.trim_end_matches('=');
                ensure!(
                    !value.is_empty()
                        && value
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b)),
                    "invalid board owner token_file"
                );
                let mut auth = HeaderValue::from_str(&format!("Bearer {token}"))?;
                auth.set_sensitive(true);
                headers.insert(AUTHORIZATION, auth);
            }
        }
        let http = Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .context("building HTTP client for seeds board")?;
        Ok(Self { base, http })
    }
}

pub(super) fn check_transport(base: &str, allowed: &[String]) -> Result<()> {
    let url = Url::parse(base).context("invalid board owner URL")?;
    let host = url.host_str().context("missing board owner host")?;
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "unexpected credentials in board owner URL"
    );
    let loopback = host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    ensure!(
        url.scheme() == "https"
            || (url.scheme() == "http"
                && (loopback || allowed.iter().any(|name| name.eq_ignore_ascii_case(host)))),
        "board owner token requires HTTPS, loopback or an exact entry in allow_plain_http_hosts"
    );
    Ok(())
}
