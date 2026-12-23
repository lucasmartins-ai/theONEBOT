//! Route resolution: which slots, in which order, may serve a call.

use nexus_protocol::{Config, ProviderKind, Sensitivity, SlotSpec, Strategy};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RouteQuery<'a> {
    pub role: &'a str,
    /// Live override (dashboard / WhatsApp `/pin`), ordered slot ids.
    pub live_override: Option<&'a [String]>,
    /// Project or cron override, ordered slot ids.
    pub project_override: Option<&'a [String]>,
    /// Drop slots of this `model_family` (author != reviewer).
    pub exclude_family: Option<&'a str>,
    /// Preferred warm slot for prompt/KV-cache locality on active threads.
    /// Promoted to position 0 when already present in the resolved candidates.
    pub cache_affinity_slot: Option<&'a str>,
    pub sensitivity: Sensitivity,
}

impl<'a> RouteQuery<'a> {
    /// The role's configured chain, no overrides, standard sensitivity.
    pub fn role(role: &'a str) -> Self {
        Self {
            role,
            live_override: None,
            project_override: None,
            exclude_family: None,
            cache_affinity_slot: None,
            sensitivity: Sensitivity::Standard,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate<'c> {
    pub slot_id: &'c str,
    pub spec: &'c SlotSpec,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RouteError {
    #[error("unknown role `{0}`")]
    UnknownRole(String),
    #[error("unknown slot `{0}`")]
    UnknownSlot(String),
    /// `local_only` fails closed: never falls back to a remote slot.
    #[error("role `{0}`: sensitivity local_only but no local slot in the route")]
    NoLocalSlot(String),
    #[error("role `{0}`: no slot left after filters")]
    NoCandidates(String),
}

/// Precedence: live override, then project/cron override, then the role's
/// chain. Hard filters apply to whichever list won. An empty override counts
/// as absent.
pub fn resolve_route<'c>(
    config: &'c Config,
    q: &RouteQuery<'_>,
) -> Result<Vec<Candidate<'c>>, RouteError> {
    let role = config
        .routing
        .roles
        .get(q.role)
        .ok_or_else(|| RouteError::UnknownRole(q.role.to_owned()))?;
    let ids = [q.live_override, q.project_override]
        .into_iter()
        .flatten()
        .find(|ids| !ids.is_empty())
        .unwrap_or(&role.chain);

    let mut out = ids
        .iter()
        .map(|id| {
            config
                .accounts
                .slots
                .get_key_value(id)
                .map(|(slot_id, spec)| Candidate { slot_id, spec })
                .ok_or_else(|| RouteError::UnknownSlot(id.clone()))
        })
        .collect::<Result<Vec<_>, _>>()?;

    if q.sensitivity == Sensitivity::LocalOnly {
        out.retain(|c| is_loopback_local(c.spec));
        if out.is_empty() {
            return Err(RouteError::NoLocalSlot(q.role.to_owned()));
        }
    }
    if let Some(family) = q.exclude_family {
        out.retain(|c| c.spec.model_family != family);
    }
    if out.is_empty() {
        return Err(RouteError::NoCandidates(q.role.to_owned()));
    }

    match role.strategy {
        // `different_family_than_author` relies on the caller's `exclude_family`.
        // `round_robin` and `least_recently_used` are ordered by `slot_health.last_used_at`
        // inside `Router::call`, where the ledger is available.
        Strategy::CheapestHealthy
        | Strategy::SubscriptionFirst
        | Strategy::DifferentFamilyThanAuthor
        | Strategy::FastReliable
        | Strategy::RoundRobin
        | Strategy::LeastRecentlyUsed
        | Strategy::DiluteQuota => Ok(out),
    }
}

/// `local_only` judges the effective destination, not the `kind` label:
/// `kind = "local"` with a `base_url` whose parsed host is `localhost` or a
/// loopback IP. No `base_url` (adapter default = public endpoint) is remote.
// ponytail: loopback only; add an explicit allow-list setting if a LAN
// inference box must count as local.
fn is_loopback_local(spec: &SlotSpec) -> bool {
    if spec.kind != ProviderKind::Local {
        return false;
    }
    let Some(url) = spec
        .base_url
        .as_deref()
        .and_then(|u| reqwest::Url::parse(u).ok())
    else {
        return false;
    };
    // `url::Host` is not nameable without a direct `url` dependency; the
    // parsed `host_str` is exact: a domain, dotted IPv4 or bracketed IPv6.
    match url.host_str() {
        Some("localhost") => true,
        Some(h) => h
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn config() -> Config {
        let accounts = toml::from_str(
            r#"
            [slots.cli-claude]
            kind = "cli_sub"
            driver = "claude-code"
            binary = "claude"
            model_family = "claude"
            model = "m"
            [slots.api-gemini]
            kind = "http_api"
            provider = "gemini"
            key_ref = "nexus:g"
            model_family = "gemini"
            model = "m"
            [slots.api-claude]
            kind = "http_api"
            provider = "anthropic"
            key_ref = "nexus:a"
            model_family = "claude"
            model = "m"
            [slots.local-a]
            kind = "local"
            provider = "openai-compat"
            base_url = "http://127.0.0.1:1/v1"
            model_family = "local"
            model = "m"
            [slots.local-b]
            kind = "local"
            provider = "openai-compat"
            base_url = "http://127.0.0.1:2/v1"
            model_family = "local"
            model = "m"
            "#,
        )
        .unwrap();
        let routing = toml::from_str(
            r#"
            [global]
            max_delegation_depth = 2
            max_review_rounds = 3
            default_task_budget_usd = 2.0
            [roles.reviewer]
            strategy = "different_family_than_author"
            chain = ["cli-claude", "api-gemini", "api-claude", "local-a"]
            [roles.remote]
            strategy = "cheapest_healthy"
            chain = ["api-gemini", "api-claude"]
            "#,
        )
        .unwrap();
        nexus_protocol::validate(&accounts, &routing).unwrap();
        Config {
            accounts,
            routing,
            accounts_path: PathBuf::new(),
            routing_path: PathBuf::new(),
        }
    }

    fn ids(r: Result<Vec<Candidate<'_>>, RouteError>) -> Vec<&str> {
        r.unwrap().iter().map(|c| c.slot_id).collect()
    }

    fn v(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn role_chain_keeps_configured_order() {
        let c = config();
        assert_eq!(
            ids(resolve_route(&c, &RouteQuery::role("reviewer"))),
            ["cli-claude", "api-gemini", "api-claude", "local-a"]
        );
    }

    #[test]
    fn precedence_live_then_project_then_role() {
        let c = config();
        let live = v(&["local-b"]);
        let project = v(&["api-claude", "local-a"]);
        let empty = v(&[]);
        let q = |live, project| RouteQuery {
            live_override: live,
            project_override: project,
            ..RouteQuery::role("reviewer")
        };
        assert_eq!(
            ids(resolve_route(&c, &q(Some(&live), Some(&project)))),
            ["local-b"]
        );
        assert_eq!(
            ids(resolve_route(&c, &q(None, Some(&project)))),
            ["api-claude", "local-a"]
        );
        assert_eq!(
            ids(resolve_route(&c, &q(Some(&empty), Some(&project)))),
            ["api-claude", "local-a"]
        );
        assert_eq!(ids(resolve_route(&c, &q(Some(&empty), None))).len(), 4);
    }

    #[test]
    fn exclude_family_applies_to_overrides_too() {
        let c = config();
        let live = v(&["api-claude", "api-gemini", "cli-claude"]);
        let q = RouteQuery {
            live_override: Some(&live),
            exclude_family: Some("claude"),
            ..RouteQuery::role("reviewer")
        };
        assert_eq!(ids(resolve_route(&c, &q)), ["api-gemini"]);

        let q = RouteQuery {
            exclude_family: Some("claude"),
            ..RouteQuery::role("reviewer")
        };
        assert_eq!(ids(resolve_route(&c, &q)), ["api-gemini", "local-a"]);

        let only_claude = v(&["api-claude"]);
        let q = RouteQuery {
            live_override: Some(&only_claude),
            exclude_family: Some("claude"),
            ..RouteQuery::role("reviewer")
        };
        assert_eq!(
            resolve_route(&c, &q).unwrap_err(),
            RouteError::NoCandidates("reviewer".into())
        );
    }

    #[test]
    fn local_only_keeps_local_and_fails_closed() {
        let c = config();
        let q = RouteQuery {
            sensitivity: Sensitivity::LocalOnly,
            ..RouteQuery::role("reviewer")
        };
        assert_eq!(ids(resolve_route(&c, &q)), ["local-a"]);

        // An override cannot smuggle a remote slot past local_only.
        let live = v(&["api-gemini", "local-b"]);
        let q = RouteQuery {
            live_override: Some(&live),
            sensitivity: Sensitivity::LocalOnly,
            ..RouteQuery::role("remote")
        };
        assert_eq!(ids(resolve_route(&c, &q)), ["local-b"]);

        let q = RouteQuery {
            sensitivity: Sensitivity::LocalOnly,
            ..RouteQuery::role("remote")
        };
        assert_eq!(
            resolve_route(&c, &q).unwrap_err(),
            RouteError::NoLocalSlot("remote".into())
        );

        // local_only + exclude_family emptying the list is still an error.
        let q = RouteQuery {
            sensitivity: Sensitivity::LocalOnly,
            exclude_family: Some("local"),
            ..RouteQuery::role("reviewer")
        };
        assert!(resolve_route(&c, &q).is_err());
    }

    fn local_slot(base_url: Option<&str>, provider: &str) -> SlotSpec {
        let mut s: SlotSpec = toml::from_str(&format!(
            "kind = \"local\"\nprovider = \"{provider}\"\nmodel_family = \"local\"\nmodel = \"m\""
        ))
        .unwrap();
        s.base_url = base_url.map(str::to_owned);
        s
    }

    #[test]
    fn local_only_requires_loopback_base_url() {
        for ok in [
            "http://127.0.0.1:8080/v1",
            "http://localhost:11434/v1",
            "http://[::1]:8080/v1",
        ] {
            assert!(
                is_loopback_local(&local_slot(Some(ok), "openai-compat")),
                "{ok}"
            );
        }
        assert!(!is_loopback_local(&local_slot(None, "anthropic")));
        for bad in [
            "https://api.openai.com/v1",
            "http://localhost@attacker.test/v1",
            "http://127.0.0.1.attacker.test/v1",
            "http://192.168.1.10:8080/v1",
            "not a url",
        ] {
            assert!(
                !is_loopback_local(&local_slot(Some(bad), "openai-compat")),
                "{bad}"
            );
        }
        // Loopback but not kind = "local".
        let mut remote = local_slot(Some("http://127.0.0.1:1/v1"), "openai-compat");
        remote.kind = ProviderKind::HttpApi;
        assert!(!is_loopback_local(&remote));
    }

    #[test]
    fn local_only_override_naming_non_loopback_local_slot_fails_closed() {
        let mut c = config();
        c.accounts.slots.insert(
            "fake-local".into(),
            local_slot(Some("https://api.openai.com/v1"), "openai-compat"),
        );
        c.accounts
            .slots
            .insert("no-url-local".into(), local_slot(None, "anthropic"));
        let ids_ = v(&["fake-local", "no-url-local"]);
        for (live, project) in [(Some(&ids_), None), (None, Some(&ids_))] {
            let q = RouteQuery {
                live_override: live.map(Vec::as_slice),
                project_override: project.map(Vec::as_slice),
                sensitivity: Sensitivity::LocalOnly,
                ..RouteQuery::role("reviewer")
            };
            assert_eq!(
                resolve_route(&c, &q).unwrap_err(),
                RouteError::NoLocalSlot("reviewer".into())
            );
        }
    }

    #[test]
    fn unknown_role_and_slot_are_errors() {
        let c = config();
        assert_eq!(
            resolve_route(&c, &RouteQuery::role("nope")).unwrap_err(),
            RouteError::UnknownRole("nope".into())
        );
        let live = v(&["local-a", "ghost"]);
        let q = RouteQuery {
            live_override: Some(&live),
            ..RouteQuery::role("reviewer")
        };
        assert_eq!(
            resolve_route(&c, &q).unwrap_err(),
            RouteError::UnknownSlot("ghost".into())
        );
    }
}
