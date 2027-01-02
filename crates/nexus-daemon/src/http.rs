//! Loopback-only HTTP / SSE / WebSocket API (`127.0.0.1:4747`) for the
//! embedded X-Ray Dashboard, CLI and Tailscale Serve.

use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, HOST, ORIGIN};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use nexus_harness::WorktreeManager;
use nexus_ledger::{NewCompanionLearning, NewGoal, NewLibraryItem, NewThread, NewTrigger};
use nexus_memory::{content_hash, prune_output, search_memory};
use nexus_orchestrator::TaskCheckpoint;
use nexus_protocol::lang::{self, pick};
use nexus_protocol::{
    ApprovalDecision, AutonomyMode, EventType, FeedKind, GoalStatus, IdeaStatus, LearningKind,
    LibraryKind, LibraryStatus, ThreadKind, TriggerKind, new_id,
};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;
use tokio_stream::wrappers::ReceiverStream;

use tower_http::compression::CompressionLayer;

use crate::assets::serve_dashboard_asset;
use crate::ipc::constant_time_eq;
use crate::pty_hub::PtyHubError;
use crate::state::{
    DaemonState, LaunchCodeTaskError, LaunchExternalTurnError, now_secs, resolve_confined_worktree,
};

pub fn build_http_router(state: DaemonState) -> Router {
    let protected = Router::new()
        .route("/api/v1/stream-ticket", post(issue_stream_ticket))
        .route("/api/v1/slots", get(list_slots))
        .route("/api/v1/quotas", get(get_quotas))
        .route("/api/v1/quotas/probe", post(probe_quotas))
        .route("/api/v1/slots/{id}/reset", post(reset_slot))
        .route("/api/v1/routing", get(get_routing))
        .route("/api/v1/tasks", get(list_tasks))
        .route("/api/v1/tasks/code", post(launch_code_task))
        .route("/api/v1/tasks/{id}/events", get(task_events))
        .route("/api/v1/tasks/{id}/diff", get(task_diff))
        .route("/api/v1/tasks/{id}/cancel", post(cancel_task))
        .route(
            "/api/v1/projects",
            get(list_projects).post(crate::projects_api::http_create_project),
        )
        .route(
            "/api/v1/projects/{id}",
            delete(crate::projects_api::http_delete_custom_project),
        )
        .route(
            "/api/v1/projects/radar",
            get(crate::project_radar::http_project_radar),
        )
        .route(
            "/api/v1/projects/{id}/archive",
            post(crate::project_radar::http_set_project_archive),
        )
        .route(
            "/api/v1/projects/{id}/archive-suggestion/dismiss",
            post(crate::project_radar::http_dismiss_archive_suggestion),
        )
        .route("/api/v1/projects/{id}/sessions", get(list_project_sessions))
        .route(
            "/api/v1/projects/{id}/rules",
            get(crate::rules_api::get_project_rules).post(crate::rules_api::append_project_rule),
        )
        .route("/api/v1/swarms", get(crate::swarm_api::list_all_swarms))
        .route(
            "/api/v1/swarms/dispatch",
            post(crate::swarm_api::dispatch_swarm),
        )
        .route(
            "/api/v1/swarms/hierarchy-preset",
            get(crate::swarm_api::get_hierarchy_preset)
                .put(crate::swarm_api::save_hierarchy_preset),
        )
        .route(
            "/api/v1/projects/{id}/swarms",
            get(crate::swarm_api::list_project_swarms).post(crate::swarm_api::create_project_swarm),
        )
        .route("/api/v1/swarms/{id}", get(crate::swarm_api::get_swarm))
        .route(
            "/api/v1/swarms/{id}/plan/approve",
            post(crate::swarm_api::approve_swarm_plan),
        )
        .route(
            "/api/v1/swarms/{id}/board",
            post(crate::swarm_api::post_swarm_board),
        )
        .route(
            "/api/v1/swarms/{id}/workers",
            post(crate::swarm_api::recruit_swarm_workers),
        )
        .route(
            "/api/v1/swarms/{id}/nodes/{key}/model",
            post(crate::swarm_api::switch_swarm_node_model),
        )
        .route(
            "/api/v1/swarms/{id}/nodes/{key}/kill",
            post(crate::swarm_api::kill_swarm_node),
        )
        .route(
            "/api/v1/swarms/{id}/nodes/{key}/steer",
            post(crate::swarm_api::steer_swarm_node),
        )
        .route(
            "/api/v1/swarms/{id}/nodes/{key}/retry",
            post(crate::swarm_api::retry_swarm_node),
        )
        .route(
            "/api/v1/swarms/{id}/nodes/{key}/cancel",
            post(crate::swarm_api::cancel_swarm_node),
        )
        .route(
            "/api/v1/swarms/{id}/nodes/{key}/merge",
            post(crate::swarm_api::merge_swarm_node),
        )
        .route(
            "/api/v1/swarms/{id}/pause",
            post(crate::swarm_api::pause_swarm),
        )
        .route(
            "/api/v1/swarms/{id}/resume",
            post(crate::swarm_api::resume_swarm),
        )
        .route(
            "/api/v1/swarms/{id}/cancel",
            post(crate::swarm_api::cancel_swarm),
        )
        .route(
            "/api/v1/swarms/{id}/cleanup-worktrees",
            post(crate::swarm_api::cleanup_swarm_worktrees),
        )
        .route("/api/v1/harness", get(get_harness))
        .route("/api/v1/sessions/external", get(list_external_sessions))
        .route(
            "/api/v1/sessions/external/{source}/{session_id}/messages",
            get(external_session_messages),
        )
        .route(
            "/api/v1/sessions/external/active",
            get(list_active_external_turns),
        )
        .route(
            "/api/v1/sessions/external/send",
            post(send_external_session),
        )
        .route("/api/v1/threads", get(list_threads).post(create_thread))
        .route("/api/v1/threads/main", get(get_main_thread))
        .route("/api/v1/threads/{id}", patch(patch_thread))
        .route("/api/v1/threads/{id}/messages", get(thread_messages))
        .route("/api/v1/threads/{id}/message", post(send_thread_message))
        .route(
            "/api/v1/threads/{id}/grants",
            get(list_thread_grants).post(add_thread_grant),
        )
        .route("/api/v1/memory/search", get(api_memory_search))
        .route("/api/v1/approvals", get(list_approvals))
        .route("/api/v1/approvals/{id}", post(decide_approval))
        .route("/api/v1/crons", get(list_crons))
        .route("/api/v1/crons/{id}/run", post(run_cron))
        .route("/api/v1/health/details", get(health_details))
        .route("/api/v1/health/heal", post(trigger_self_heal))
        .route("/api/v1/goals", get(list_goals).post(create_goal))
        .route("/api/v1/goals/plan", post(plan_goal))
        .route("/api/v1/goals/{id}", patch(patch_goal))
        .route("/api/v1/goals/{id}/check", post(check_goal_now))
        .route("/api/v1/companion/overview", get(companion_overview))
        .route("/api/v1/companion/pulse", post(companion_pulse))
        .route("/api/v1/ideas", get(list_ideas))
        .route("/api/v1/ideas/{id}", delete(delete_idea))
        .route("/api/v1/ideas/{id}/act", post(act_idea))
        .route("/api/v1/feed", get(list_feed))
        .route("/api/v1/feed/{id}/read", post(mark_feed_read))
        .route("/api/v1/feed/{id}/pin", post(pin_feed))
        .route(
            "/api/v1/library",
            get(list_library)
                .post(create_library)
                .layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route(
            "/api/v1/library/{id}",
            get(get_library)
                .patch(patch_library)
                .delete(delete_library)
                .layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route(
            "/api/v1/learnings",
            get(list_learnings).post(create_learning),
        )
        .route(
            "/api/v1/learnings/{id}",
            patch(patch_learning).delete(delete_learning),
        )
        .route(
            "/api/v1/bots",
            get(crate::bots::http_list)
                .post(crate::bots::http_create)
                .layer(DefaultBodyLimit::max(crate::bots::MAX_BOTS_BODY_BYTES)),
        )
        .route(
            "/api/v1/bots/{id}",
            axum::routing::put(crate::bots::http_update)
                .delete(crate::bots::http_delete)
                .layer(DefaultBodyLimit::max(crate::bots::MAX_BOTS_BODY_BYTES)),
        )
        .route("/api/v1/bots/{id}/run", post(crate::bots::http_run))
        .route("/api/v1/triggers", get(list_triggers).post(create_trigger))
        .route("/api/v1/triggers/{id}", patch(patch_trigger))
        .route("/api/v1/triggers/{id}/fire", post(fire_trigger))
        .route("/api/v1/mcp/tools", get(list_mcp_tools))
        .route("/api/v1/whatsapp/send", post(send_whatsapp_self))
        .route("/api/v1/pty", get(list_ptys))
        .route("/api/v1/pty/spawn", post(spawn_pty))
        .route("/api/v1/pc/sysinfo", get(pc_sysinfo))
        .route("/api/v1/pc/screenshot", post(pc_screenshot))
        .route("/api/v1/browser/status", get(browser_status))
        .route(
            "/api/v1/preferences",
            get(get_preferences)
                .put(put_preferences)
                .layer(DefaultBodyLimit::max(
                    crate::preferences::MAX_PREFERENCES_BYTES,
                )),
        )
        .route("/api/v1/language", get(get_language).put(put_language))
        .route("/api/v1/telemetry/tokens", get(token_telemetry))
        .route(
            "/api/v1/composer/optimize",
            post(optimize_composer).layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route(
            "/api/v1/voice/transcribe",
            post(crate::voice::transcribe_voice)
                .layer(DefaultBodyLimit::max(crate::voice::MAX_VOICE_BYTES)),
        )
        // First-run checklist and remote access (admin routes check the
        // master token themselves; see `remote::require_master`).
        .route(
            "/api/v1/onboarding/status",
            get(crate::onboarding::http_status),
        )
        .route(
            "/api/v1/accounts",
            get(crate::accounts_api::http_list_accounts)
                .post(crate::accounts_api::http_create_account),
        )
        .route(
            "/api/v1/accounts/discover-local",
            post(crate::accounts_api::http_discover_local),
        )
        .route(
            "/api/v1/accounts/{id}",
            delete(crate::accounts_api::http_delete_account),
        )
        .route(
            "/api/v1/accounts/{id}/check",
            post(crate::accounts_api::http_check_account),
        )
        .route(
            "/api/v1/accounts/{id}/login",
            post(crate::accounts_api::http_login_account),
        )
        .route(
            "/api/v1/accounts/{id}/sync-projects",
            post(crate::accounts_api::http_sync_account_projects),
        )
        .route("/api/v1/remote/status", get(crate::remote::http_status))
        .route(
            "/api/v1/remote/tailscale/enable",
            post(crate::remote::http_tailscale_enable),
        )
        .route(
            "/api/v1/remote/tailscale/disable",
            post(crate::remote::http_tailscale_disable),
        )
        .route("/api/v1/remote/pair", post(crate::remote::http_pair))
        .route(
            "/api/v1/remote/devices/{id}",
            delete(crate::remote::http_revoke_device),
        )
        .route(
            "/api/v1/remote/lan/enable",
            post(crate::remote::http_lan_enable),
        )
        .route(
            "/api/v1/remote/lan/disable",
            post(crate::remote::http_lan_disable),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_bearer,
        ));

    Router::new()
        .route("/api/v1/health", get(health))
        .route(
            "/api/v1/auth/tailscale/{proxy_secret}",
            post(auth_tailscale),
        )
        // Single-use pairing code (from the QR) -> paired-device token.
        .route(
            "/api/v1/auth/pair",
            post(crate::remote::http_redeem).layer(DefaultBodyLimit::max(4 * 1024)),
        )
        // SSE and WebSocket endpoints validate Bearer header OR a single-use
        // short-lived `?ticket=` issued via `POST /api/v1/stream-ticket`.
        .route("/api/v1/stream", get(event_stream))
        .route("/api/v1/tasks/{id}/pty", get(task_pty_ws))
        .merge(protected)
        .fallback(serve_dashboard_asset)
        // Phones reach this over Tailscale or Wi-Fi. The default predicate leaves
        // event streams, images and tiny bodies alone.
        .layer(CompressionLayer::new())
        .with_state(state)
}

/// Validates loopback-only bind address (RNF-04) and serves the HTTP API until
/// `shutdown` fires.
///
/// `ready_file` gets `<pid> <address>` once the port is ours. The desktop app waits for
/// it before it opens the window with the access token: an answer on the port alone
/// could come from another program that took it first.
pub async fn serve_http(
    bind_addr: &str,
    ready_file: &std::path::Path,
    state: DaemonState,
    mut shutdown: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let addr: SocketAddr = bind_addr.parse()?;
    if !addr.ip().is_loopback() {
        anyhow::bail!(
            "refusing non-loopback bind_addr `{bind_addr}` (RNF-04 requires 127.0.0.1 or ::1)"
        );
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let _ = std::fs::remove_file(ready_file);
    std::io::Write::write_all(
        &mut std::fs::File::create_new(ready_file)?,
        format!("{} {addr}", std::process::id()).as_bytes(),
    )?;
    tracing::info!(%addr, "nexus-daemon HTTP API + X-Ray Dashboard listening");
    print_sign_in_link(addr, state.dashboard_token.expose());
    axum::serve(listener, build_http_router(state))
        .with_graceful_shutdown(async move {
            let _ = shutdown.changed().await;
        })
        .await?;
    Ok(())
}

/// Dashboard address that signs the browser in. The token rides in the URL
/// fragment, which browsers never send over HTTP. `None` when a hand-written
/// token would need escaping: the user then pastes it on the sign-in screen.
fn sign_in_url(addr: SocketAddr, token: &str) -> Option<String> {
    let plain = !token.is_empty()
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
    plain.then(|| format!("http://{addr}/#token={token}"))
}

/// Shows the sign-in link to whoever started the daemon by hand. The link
/// carries the access token, so it only goes to an interactive terminal: never
/// to a log file, a pipe or a service manager.
fn print_sign_in_link(addr: SocketAddr, token: &str) {
    use std::io::{IsTerminal, Write};
    let mut out = std::io::stdout();
    if !out.is_terminal() {
        return;
    }
    let text = match sign_in_url(addr, token) {
        Some(url) => format!(
            "\n  {}\n  {url}\n\n  {}\n",
            pick(
                "Open theONEBOT in your browser:",
                "Abra o theONEBOT no navegador:"
            ),
            pick(
                "This link signs you in. Don't share it.",
                "Este link já entra na sua conta. Não compartilhe.",
            ),
        ),
        None => format!(
            "\n  {}\n  http://{addr}/\n",
            pick(
                "Open theONEBOT in your browser:",
                "Abra o theONEBOT no navegador:"
            ),
        ),
    };
    let _ = writeln!(out, "{text}");
}

fn check_bearer(state: &DaemonState, headers: &HeaderMap) -> bool {
    let Some(provided) = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    constant_time_eq(
        provided.as_bytes(),
        state.dashboard_token.expose().as_bytes(),
    ) || state.remote.verify_device(provided)
        || state
            .tailscale_sessions
            .verify(provided, &crate::remote::effective_allowed_users(state))
}

fn is_tailscale_ip(ip: IpAddr) -> bool {
    match ip {
        // Tailscale CGNAT IPv4 range: 100.64.0.0/10
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            a == 100 && (64..=127).contains(&b)
        }
        // Tailscale ULA IPv6 range: fd7a:115c:a1e0::/48
        IpAddr::V6(v6) => {
            let s = v6.segments();
            s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
        }
    }
}

fn normalize_https_host(host: &str) -> String {
    let lower = host.trim().to_ascii_lowercase();
    if let Some(stripped) = lower.strip_suffix(":443") {
        stripped.to_owned()
    } else {
        lower
    }
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Exchanges verified `tailscale serve` identity headers for a scoped,
/// time-bounded Tailscale session bearer token (`tsess_*`) so subsequent API
/// calls keep full CSRF protection via explicit `Authorization: Bearer` headers
/// and never expose the persistent master `dashboard_token`.
///
/// Requires a high-entropy `tailscale_proxy_secret` mounted ONLY in the private
/// `tailscale serve` handler (`/api/v1/auth/tailscale` -> `/api/v1/auth/tailscale/<secret>`)
/// so other local loopback callers cannot forge proxy headers.
async fn auth_tailscale(
    State(st): State<DaemonState>,
    Path(proxy_secret): Path<String>,
    headers: HeaderMap,
) -> Response {
    // `policies.toml` merged with what the dashboard's "enable" button saved.
    let Some(expected_secret) = crate::remote::effective_proxy_secret(&st) else {
        return (StatusCode::FORBIDDEN, "tailscale auth disabled").into_response();
    };
    let allowed_users = crate::remote::effective_allowed_users(&st);
    let allowed_hosts = crate::remote::effective_allowed_hosts(&st);
    if allowed_users.is_empty() {
        return (StatusCode::FORBIDDEN, "tailscale auth disabled").into_response();
    }
    if !constant_time_eq(proxy_secret.as_bytes(), expected_secret.as_bytes()) {
        return (StatusCode::UNAUTHORIZED, "invalid tailscale proxy proof").into_response();
    }

    // Require a custom header so cross-origin browsers cannot invoke this
    // endpoint via simple forms or `no-cors` requests without CORS preflight.
    if header_str(&headers, "x-theonebot-auth").is_none_or(|v| !v.eq_ignore_ascii_case("tailscale"))
    {
        return (StatusCode::FORBIDDEN, "missing auth header").into_response();
    }

    // When browsers provide Fetch Metadata, reject any non-same-origin request.
    if let Some(site) = header_str(&headers, "sec-fetch-site")
        && !site.eq_ignore_ascii_case("same-origin")
    {
        return (StatusCode::FORBIDDEN, "cross-site request rejected").into_response();
    }

    // Require HTTPS forwarding metadata injected by `tailscale serve`.
    if header_str(&headers, "x-forwarded-proto").is_none_or(|v| !v.eq_ignore_ascii_case("https")) {
        return (StatusCode::UNAUTHORIZED, "tailscale https proxy required").into_response();
    }

    // Require a single Tailscale CGNAT/ULA peer IP in `X-Forwarded-For`.
    let Some(xff) = header_str(&headers, "x-forwarded-for") else {
        return (StatusCode::UNAUTHORIZED, "missing forwarded peer").into_response();
    };
    let Ok(peer_ip) = xff.parse::<IpAddr>() else {
        return (StatusCode::UNAUTHORIZED, "invalid forwarded peer").into_response();
    };
    if !is_tailscale_ip(peer_ip) {
        return (StatusCode::UNAUTHORIZED, "request not from tailnet").into_response();
    }

    // Validate forwarded host against optional allowlist and browser `Origin`.
    let Some(effective_host) = header_str(&headers, "x-forwarded-host").or_else(|| {
        headers
            .get(HOST)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }) else {
        return (StatusCode::FORBIDDEN, "missing host").into_response();
    };
    if effective_host
        .bytes()
        .any(|b| b.is_ascii_whitespace() || b == b'/' || b == b'@')
    {
        return (StatusCode::FORBIDDEN, "invalid host").into_response();
    }
    let normalized_host = normalize_https_host(effective_host);
    if !allowed_hosts.is_empty()
        && !allowed_hosts
            .iter()
            .any(|allowed| normalize_https_host(allowed) == normalized_host)
    {
        return (StatusCode::FORBIDDEN, "host not allowed for tailscale auth").into_response();
    }

    if let Some(origin) = headers
        .get(ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let origin_host = origin
            .split_once("://")
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("https"))
            .map(|(_, rest)| rest)
            .filter(|rest| !rest.contains('/') && !rest.contains('?') && !rest.contains('#'));
        if origin_host.is_none_or(|oh| normalize_https_host(oh) != normalized_host) {
            return (StatusCode::FORBIDDEN, "origin mismatch").into_response();
        }
    }

    // Match `Tailscale-User-Login` against explicit allowlist.
    let Some(login) = header_str(&headers, "tailscale-user-login") else {
        return (StatusCode::UNAUTHORIZED, "missing tailscale identity").into_response();
    };
    if !allowed_users
        .iter()
        .any(|allowed| allowed.trim().eq_ignore_ascii_case(login))
    {
        return (StatusCode::UNAUTHORIZED, "tailscale user not authorized").into_response();
    }

    // Confirm peer IP and identity directly with the local Tailscale daemon (`whois`)
    // so forged proxy headers (even if the serve path secret was read locally) cannot
    // authenticate a non-existent peer or another tailnet user.
    let whois = match st.remote.whois_peer(peer_ip).await {
        Ok(peer) => peer,
        Err(reason) => {
            tracing::warn!(%peer_ip, %reason, "tailscale auth rejected by whois");
            return (
                StatusCode::UNAUTHORIZED,
                "tailscale whois verification failed",
            )
                .into_response();
        }
    };
    if !whois.login_name.eq_ignore_ascii_case(login) {
        tracing::warn!(
            %peer_ip,
            header_login = %login,
            whois_login = %whois.login_name,
            "tailscale auth header/whois identity mismatch"
        );
        return (StatusCode::UNAUTHORIZED, "tailscale identity mismatch").into_response();
    }

    let session_token = match st.tailscale_sessions.issue(&whois.login_name) {
        Ok(tok) => tok,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let name = header_str(&headers, "tailscale-user-name");
    (
        StatusCode::OK,
        [(CACHE_CONTROL, "no-store")],
        Json(json!({
            "token": session_token,
            "user": whois.login_name,
            "name": name,
            "via": "tailscale",
        })),
    )
        .into_response()
}

fn check_stream_auth(
    state: &DaemonState,
    headers: &HeaderMap,
    ticket: Option<&str>,
    expected_scope: &str,
) -> bool {
    if check_bearer(state, headers) {
        return true;
    }
    ticket.is_some_and(|t| state.stream_tickets.consume(t, expected_scope))
}

async fn require_bearer(
    State(st): State<DaemonState>,
    req: Request,
    next: Next,
) -> Result<Response, (StatusCode, &'static str)> {
    if !check_bearer(&st, req.headers()) {
        return Err((StatusCode::UNAUTHORIZED, "missing or invalid bearer token"));
    }
    Ok(next.run(req).await)
}

#[derive(Deserialize)]
struct StreamTicketReq {
    scope: String,
    session_id: Option<String>,
}

async fn issue_stream_ticket(
    State(st): State<DaemonState>,
    Json(body): Json<StreamTicketReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let scope_key = match body.scope.as_str() {
        "stream" => "stream".to_owned(),
        "pty" => {
            let Some(sid) = body.session_id.as_deref().filter(|s| !s.is_empty()) else {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "session_id is required for pty ticket".into(),
                ));
            };
            format!("pty:{sid}")
        }
        other => {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("unsupported ticket scope `{other}`"),
            ));
        }
    };
    let ticket = st
        .stream_tickets
        .issue(&scope_key)
        .map_err(|e| (StatusCode::TOO_MANY_REQUESTS, e.to_owned()))?;
    Ok(Json(json!({ "ticket": ticket, "ttl_secs": 30 })))
}

async fn health(State(st): State<DaemonState>) -> Result<Json<Value>, (StatusCode, String)> {
    let summary = st
        .self_heal
        .build_health_summary(&st, now_secs())
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "unauthenticated /api/v1/health check failed");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "service unavailable".to_owned(),
            )
        })?;
    Ok(Json(summary))
}

async fn health_details(
    State(st): State<DaemonState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let details = st
        .self_heal
        .build_health_details(&st, now_secs())
        .await
        .map_err(internal)?;
    Ok(Json(details))
}

async fn trigger_self_heal(
    State(st): State<DaemonState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let now = now_secs();
    let actions = st.self_heal.run_sweep(&st, "manual", now).await;
    let details = st
        .self_heal
        .build_health_details(&st, now_secs())
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "actions": actions,
        "health": details,
    })))
}

#[derive(Deserialize)]
struct StreamQuery {
    after: Option<i64>,
    tail: Option<i64>,
    ticket: Option<String>,
}

async fn event_stream(
    State(st): State<DaemonState>,
    headers: HeaderMap,
    Query(q): Query<StreamQuery>,
) -> Response {
    if !check_stream_auth(&st, &headers, q.ticket.as_deref(), "stream") {
        return (StatusCode::UNAUTHORIZED, "missing or invalid stream auth").into_response();
    }

    // Prioritize Last-Event-ID over query `?after=` on EventSource reconnects.
    let last_header = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok());

    // A first connection gets the latest events for context only: the client has
    // just loaded current data, so older ones are marked and must not reload it.
    // Events from the last seconds stay live, since they may postdate that load.
    let resume_from = last_header.or(q.after);
    let replay_before = now_secs() - 5;

    // `replay_until`: an event stored after connecting is news, whatever its timestamp.
    let (mut cursor, replay_until) = match resume_from {
        Some(c) => (c.max(0), 0),
        None => {
            let tail = q.tail.unwrap_or(50).clamp(0, 200);
            let latest = st.ledger.latest_event_seq_id().await.unwrap_or(0);
            ((latest - tail).max(0), latest)
        }
    };

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<SseEvent, Infallible>>(64);
    let ledger = st.ledger.clone();
    let mut shutdown = st.shutdown.clone();
    // Ephemeral frames (live partial replies) ride the same stream as `live`
    // events without an `id`, so they never move the ledger replay cursor.
    let live_hub = st.code_runners.clone();
    let mut live_rx = live_hub.subscribe_live();
    let mut ev_rx = ledger.subscribe_events();
    let mut ev_rx_open = true;
    tokio::spawn(async move {
        let live_sync = |hub: &crate::state::CodeRunnerHub| {
            Ok(SseEvent::default().event("live").data(hub.live_snapshot()))
        };
        // Turns already being written when this client connected.
        if tx.send(live_sync(&live_hub)).await.is_err() {
            return;
        }
        let mut interval = tokio::time::interval(Duration::from_millis(500));
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            if *shutdown.borrow() {
                return;
            }
            tokio::select! {
                _ = shutdown.changed() => return,
                _ = tx.closed() => return,
                live = live_rx.recv() => {
                    match live {
                        Ok(data) => {
                            let sse_ev = SseEvent::default().event("live").data(data);
                            if tx.send(Ok(sse_ev)).await.is_err() {
                                return;
                            }
                        }
                        // A slow client skips the stale frames. What it missed may be
                        // the end of a turn, so it gets the current state instead.
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            live_rx = live_rx.resubscribe();
                            if tx.send(live_sync(&live_hub)).await.is_err() {
                                return;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    }
                    continue;
                }
                res = ev_rx.changed(), if ev_rx_open => {
                    if res.is_err() {
                        ev_rx_open = false;
                    }
                }
                _ = interval.tick() => {}
            }
            loop {
                if *shutdown.borrow() || tx.is_closed() {
                    return;
                }
                let Ok(events) = ledger.events_after(cursor, 100).await else {
                    break;
                };
                let batch_len = events.len();
                for ev in events {
                    cursor = ev.seq_id;
                    let payload: Value = serde_json::from_str(&ev.payload_json)
                        .unwrap_or(Value::String(ev.payload_json));
                    let data = json!({
                        "seq_id": ev.seq_id,
                        "task_id": ev.task_id,
                        "event_type": ev.event_type,
                        "payload": payload,
                        "tokens_in": ev.tokens_in,
                        "tokens_out": ev.tokens_out,
                        "created_at": ev.created_at,
                        "replay": ev.seq_id <= replay_until && ev.created_at < replay_before,
                    })
                    .to_string();
                    let sse_ev = SseEvent::default()
                        .id(ev.seq_id.to_string())
                        .event("ledger")
                        .data(data);
                    tokio::select! {
                        _ = shutdown.changed() => return,
                        res = tx.send(Ok(sse_ev)) => {
                            if res.is_err() {
                                return;
                            }
                        }
                    }
                }
                if batch_len < 100 {
                    break;
                }
            }
        }
    });

    Sse::new(ReceiverStream::new(rx))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

async fn list_slots(State(st): State<DaemonState>) -> Result<Json<Value>, (StatusCode, String)> {
    let health = st.ledger.all_slot_health().await.map_err(internal)?;
    let now = now_secs();
    let slot_wins: std::collections::HashMap<String, nexus_ledger::SlotUsageWindow> = st
        .ledger
        .slot_usage_windows(now)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|w| (w.slot_id.clone(), w))
        .collect();
    let pool_wins: std::collections::HashMap<String, nexus_ledger::PoolUsageWindow> = st
        .ledger
        .pool_usage_windows(now)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|w| (w.quota_pool.clone(), w))
        .collect();
    let in_flight = st.router.in_flight_counts();

    let mut pool_meta: std::collections::BTreeMap<String, (usize, u32)> =
        std::collections::BTreeMap::new();
    let cfg = st.router.config();
    let mut list = Vec::with_capacity(cfg.accounts.slots.len());
    for (id, spec) in &cfg.accounts.slots {
        let h = health.iter().find(|x| &x.slot_id == id);
        let cooldown_remaining_secs = h.and_then(|x| x.cooldown_until).map(|u| (u - now).max(0));
        let pool = spec.effective_quota_pool(id).to_owned();
        let active = in_flight.get(id).copied().unwrap_or(0);
        let entry = pool_meta.entry(pool.clone()).or_insert((0, 0));
        entry.0 += 1;
        entry.1 = entry.1.saturating_add(active);
        let sw = slot_wins.get(id);
        let spent_today_usd = st.ledger.slot_spent_today_usd(id, now).await.unwrap_or(0.0);
        list.push(json!({
            "slot_id": id,
            "provider_kind": spec.kind,
            "driver": spec.driver,
            "model_family": spec.model_family,
            "model": spec.model,
            "quota_pool": pool,
            "weight": spec.effective_weight(),
            "max_concurrency": spec.max_concurrency,
            "in_flight": active,
            "window_5h_call_cap": spec.window_5h_call_cap,
            "daily_call_cap": spec.daily_call_cap,
            "daily_token_cap": spec.daily_token_cap,
            "calls_5h": sw.map_or(0, |w| w.calls_5h),
            "tokens_5h": sw.map_or(0, |w| w.tokens_5h),
            "calls_24h": sw.map_or(0, |w| w.calls_24h),
            "tokens_24h": sw.map_or(0, |w| w.tokens_24h),
            "spent_today_usd": spent_today_usd,
            "daily_cap_usd": spec.daily_cap_usd,
            "circuit_state": h.map_or(nexus_protocol::CircuitState::Closed, |x| x.circuit_state),
            "cooldown_until": h.and_then(|x| x.cooldown_until),
            "cooldown_remaining_secs": cooldown_remaining_secs,
            "failure_streak": h.map_or(0, |x| x.failure_streak),
            "last_used_at": h.and_then(|x| x.last_used_at),
            "last_error": h.and_then(|x| x.last_error.clone()),
        }));
    }
    let pools: Vec<Value> = pool_meta
        .into_iter()
        .map(|(pool, (slot_count, active))| {
            let pw = pool_wins.get(&pool);
            json!({
                "quota_pool": pool,
                "slot_count": slot_count,
                "in_flight": active,
                "calls_5h": pw.map_or(0, |w| w.calls_5h),
                "tokens_5h": pw.map_or(0, |w| w.tokens_5h),
                "calls_24h": pw.map_or(0, |w| w.calls_24h),
                "tokens_24h": pw.map_or(0, |w| w.tokens_24h),
                "cost_24h_usd": pw.map_or(0.0, |w| w.cost_24h_usd),
            })
        })
        .collect();
    Ok(Json(json!({ "slots": list, "pools": pools })))
}

async fn get_routing(State(st): State<DaemonState>) -> Json<Value> {
    let cfg = st.router.config();
    let roles: Vec<Value> = cfg
        .routing
        .roles
        .iter()
        .map(|(name, spec)| {
            json!({
                "role": name,
                "strategy": spec.strategy,
                "chain": spec.chain,
            })
        })
        .collect();
    Json(json!({
        "global": {
            "max_delegation_depth": cfg.routing.global.max_delegation_depth,
            "max_review_rounds": cfg.routing.global.max_review_rounds,
            "default_task_budget_usd": cfg.routing.global.default_task_budget_usd,
        },
        "roles": roles,
    }))
}

async fn reset_slot(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let ok = st.router.reset(&id).await.map_err(internal)?;
    if !ok {
        return Err((StatusCode::NOT_FOUND, format!("unknown slot `{id}`")));
    }
    Ok(Json(json!({ "slot_id": id, "circuit_state": "CLOSED" })))
}

async fn list_tasks(State(st): State<DaemonState>) -> Result<Json<Value>, (StatusCode, String)> {
    let tasks = st.ledger.recent_tasks(80).await.map_err(internal)?;
    let list: Vec<Value> = tasks
        .into_iter()
        .map(|t| {
            json!({
                "task_id": t.task_id,
                "root_task_id": t.root_task_id,
                "parent_task_id": t.parent_task_id,
                "project_id": t.project_id,
                "role": t.role,
                "objective": t.objective,
                "assigned_slot": t.assigned_slot,
                "author_family": t.author_family,
                "status": t.status,
                "depth": t.depth,
                "worktree_path": t.worktree_path,
                "branch_name": t.branch_name,
                "review_round": t.review_round,
                "resume_at": t.resume_at,
                "created_at": t.created_at,
                "updated_at": t.updated_at,
            })
        })
        .collect();
    Ok(Json(json!({ "tasks": list })))
}

async fn task_events(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let events = st.ledger.events_for_task(&id).await.map_err(internal)?;
    let list: Vec<Value> = events
        .into_iter()
        .map(|e| {
            let payload: Value =
                serde_json::from_str(&e.payload_json).unwrap_or(Value::String(e.payload_json));
            json!({
                "seq_id": e.seq_id,
                "event_type": e.event_type,
                "payload": payload,
                "tokens_in": e.tokens_in,
                "tokens_out": e.tokens_out,
                "created_at": e.created_at,
            })
        })
        .collect();
    Ok(Json(json!({ "task_id": id, "events": list })))
}

async fn task_diff(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(task) = st.ledger.get_task(&id).await.map_err(internal)? else {
        return Err((StatusCode::NOT_FOUND, format!("task `{id}` not found")));
    };
    let Some(wt) = task.worktree_path.as_deref() else {
        return Ok(Json(json!({
            "task_id": id,
            "has_worktree": false,
            "files_changed": [],
            "patch": "",
            "truncated": false,
        })));
    };
    let Some(wt_path) = resolve_confined_worktree(st.orchestrator.worktrees().worktrees_root(), wt)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?
    else {
        return Ok(Json(json!({
            "task_id": id,
            "has_worktree": false,
            "files_changed": [],
            "patch": "",
            "truncated": false,
        })));
    };
    let base_ref = task
        .checkpoint_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<TaskCheckpoint>(s).ok())
        .map(|c| c.base_sha)
        .unwrap_or_else(|| "HEAD".to_owned());
    let diff = WorktreeManager::diff(&wt_path, &base_ref)
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "task_id": id,
        "has_worktree": true,
        "worktree_path": wt_path.to_string_lossy(),
        "branch_name": task.branch_name,
        "files_changed": diff.files_changed,
        "patch": diff.patch,
        "truncated": diff.truncated,
    })))
}

async fn cancel_task(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let parent_id = st
        .ledger
        .get_task(&id)
        .await
        .ok()
        .flatten()
        .and_then(|t| t.parent_task_id);
    let aborted_pre = st.code_runners.abort(&id);
    let cancelled = st.orchestrator.cancel_child(&id).await.map_err(internal)?;
    // Re-check `abort` after cancelling SQLite so a request racing between
    // `insert_task` and `start_external_turn` still aborts its queued ticket immediately.
    let aborted_live = aborted_pre || st.code_runners.abort(&id);
    if cancelled > 0
        && let Some(pid) = parent_id.as_deref()
    {
        let _ = crate::agent::try_resume_waiting_parent(&st, pid).await;
    }
    Ok(Json(json!({
        "task_id": id,
        "cancelled_count": cancelled,
        "aborted_live_worker": aborted_live,
    })))
}

async fn list_projects(State(st): State<DaemonState>) -> Result<Json<Value>, (StatusCode, String)> {
    let worktrees: Vec<String> = st
        .orchestrator
        .worktrees()
        .list_active()
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let index = st.workspace_index().await;
    Ok(Json(json!({
        "projects": index.projects,
        "active_worktrees": worktrees,
    })))
}

#[derive(Deserialize)]
struct ProjectSessionsQuery {
    source: Option<String>,
    profile: Option<String>,
    #[serde(default = "default_proj_sess_limit")]
    limit: usize,
}

fn default_proj_sess_limit() -> usize {
    80
}

async fn list_project_sessions(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    Query(q): Query<ProjectSessionsQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let index = st.workspace_index().await;
    let Some(proj) = index.find_project(&id) else {
        return Err((StatusCode::NOT_FOUND, format!("project `{id}` not found")));
    };
    let limit = q.limit.clamp(1, 200);
    let profile_filter = q
        .profile
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut sessions: Vec<_> = index
        .sessions
        .iter()
        .filter(|s| s.project_id == id)
        .filter(|s| q.source.as_deref().is_none_or(|src| s.source == src))
        .filter(|s| profile_filter.is_none_or(|prof| s.profile.as_deref() == Some(prof)))
        .take(limit)
        .cloned()
        .collect();
    for s in &mut sessions {
        s.title = redact_or_fallback(
            &st.dlp,
            &s.title,
            pick("[title redacted by DLP]", "[título redigido por DLP]"),
        );
    }
    Ok(Json(json!({
        "project": proj,
        "sessions": sessions,
        "claude_profiles": index.claude_profiles,
    })))
}

async fn list_threads(State(st): State<DaemonState>) -> Result<Json<Value>, (StatusCode, String)> {
    let threads = st.ledger.list_threads(50).await.map_err(internal)?;
    let list: Vec<Value> = threads
        .into_iter()
        .map(|t| {
            json!({
                "thread_id": t.thread_id,
                "channel": t.channel,
                "title": t.title,
                "pinned_slot": t.pinned_slot,
                "autonomy_mode": t.autonomy_mode,
                "thread_kind": t.thread_kind,
                "space_id": t.space_id,
                "pinned": t.pinned,
                "summary": t.summary,
                "updated_at": t.updated_at,
            })
        })
        .collect();
    Ok(Json(json!({ "threads": list })))
}

async fn get_main_thread(
    State(st): State<DaemonState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let t = st
        .ledger
        .get_or_create_main_thread()
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "thread": {
            "thread_id": t.thread_id,
            "channel": t.channel,
            "title": t.title,
            "pinned_slot": t.pinned_slot,
            "autonomy_mode": t.autonomy_mode,
            "thread_kind": t.thread_kind,
            "space_id": t.space_id,
            "pinned": t.pinned,
            "summary": t.summary,
            "updated_at": t.updated_at,
        }
    })))
}

#[derive(Deserialize)]
struct CreateThreadReq {
    title: Option<String>,
    pinned_slot: Option<String>,
    thread_kind: Option<ThreadKind>,
    space_id: Option<String>,
}

async fn create_thread(
    State(st): State<DaemonState>,
    Json(body): Json<CreateThreadReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if let Some(pin) = body.pinned_slot.as_deref()
        && !st.router.config().accounts.slots.contains_key(pin)
    {
        return Err((StatusCode::BAD_REQUEST, format!("unknown slot `{pin}`")));
    }
    let kind = body.thread_kind.unwrap_or(ThreadKind::Side);
    if kind == ThreadKind::Main {
        let main = st
            .ledger
            .get_or_create_main_thread()
            .await
            .map_err(internal)?;
        return Ok(Json(
            json!({ "thread_id": main.thread_id, "thread_kind": "main" }),
        ));
    }
    let tid = new_id("thr");
    st.ledger
        .create_thread_with_kind(
            &NewThread {
                thread_id: &tid,
                channel: "dashboard",
                title: body.title.as_deref().or(Some("Side chat")),
                pinned_slot: body.pinned_slot.as_deref(),
                autonomy_mode: AutonomyMode::Balanced,
            },
            ThreadKind::Side,
            body.space_id.as_deref(),
        )
        .await
        .map_err(internal)?;
    Ok(Json(json!({ "thread_id": tid, "thread_kind": "side" })))
}

fn deserialize_double_option<'de, T, D>(de: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(de).map(Some)
}

#[derive(Deserialize)]
struct PatchThreadReq {
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pinned_slot: Option<Option<String>>,
    autonomy_mode: Option<AutonomyMode>,
}

async fn patch_thread(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    Json(body): Json<PatchThreadReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if let Some(maybe_pin) = body.pinned_slot {
        if let Some(ref slot) = maybe_pin
            && !st.router.config().accounts.slots.contains_key(slot)
        {
            return Err((StatusCode::BAD_REQUEST, format!("unknown slot `{slot}`")));
        }
        st.ledger
            .set_thread_pin(&id, maybe_pin.as_deref())
            .await
            .map_err(internal)?;
    }
    if let Some(mode) = body.autonomy_mode {
        st.ledger
            .set_thread_autonomy(&id, mode)
            .await
            .map_err(internal)?;
    }
    let Some(t) = st.ledger.get_thread(&id).await.map_err(internal)? else {
        return Err((StatusCode::NOT_FOUND, format!("thread `{id}` not found")));
    };
    Ok(Json(json!({
        "thread_id": t.thread_id,
        "pinned_slot": t.pinned_slot,
        "autonomy_mode": t.autonomy_mode,
    })))
}

#[derive(Deserialize)]
struct ThreadMessagesQuery {
    before: Option<i64>,
    #[serde(default = "default_msg_limit")]
    limit: i64,
}

fn default_msg_limit() -> i64 {
    100
}

async fn thread_messages(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    Query(q): Query<ThreadMessagesQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(t) = st.ledger.get_thread(&id).await.map_err(internal)? else {
        return Err((StatusCode::NOT_FOUND, format!("thread `{id}` not found")));
    };
    let (msgs, has_more) = st
        .ledger
        .thread_messages_page(&id, q.before, q.limit)
        .await
        .map_err(internal)?;
    let list: Vec<Value> = msgs
        .into_iter()
        .map(|m| {
            json!({
                "msg_id": m.msg_id,
                "role": m.role,
                "content": m.content,
                "slot_id": m.slot_id,
                "task_id": m.task_id,
                "tokens_in": m.tokens_in,
                "tokens_out": m.tokens_out,
                "created_at": m.created_at,
            })
        })
        .collect();
    Ok(Json(json!({
        "thread": {
            "thread_id": t.thread_id,
            "channel": t.channel,
            "title": t.title,
            "pinned_slot": t.pinned_slot,
            "autonomy_mode": t.autonomy_mode,
            "summary": t.summary,
        },
        "messages": list,
        "has_more": has_more,
    })))
}

#[derive(Deserialize)]
struct ThreadMessageReq {
    message: String,
    #[serde(default = "default_chat_role")]
    role: String,
    #[serde(default)]
    slots: Vec<String>,
    #[serde(default)]
    mirror_whatsapp: bool,
}

fn default_chat_role() -> String {
    "chat".to_owned()
}

async fn send_thread_message(
    State(st): State<DaemonState>,
    Path(thread_id): Path<String>,
    Json(body): Json<ThreadMessageReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(thread) = st.ledger.get_thread(&thread_id).await.map_err(internal)? else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("thread `{thread_id}` not found"),
        ));
    };
    // Same steering as WhatsApp: a turn is running on this thread, so fold the
    // message into it and return at once instead of blocking the composer.
    // Not steered: an explicit slot choice, or a WhatsApp thread with mirroring
    // off (the fallback would answer on the phone).
    let steerable = body.slots.is_empty()
        && (thread.channel != "whatsapp" || body.mirror_whatsapp)
        && !body.message.trim().is_empty();
    if steerable && crate::agent::thread_turn_busy(&st, &thread_id) {
        crate::agent::accept_steer(&st, &thread_id, &body.message).await;
        return Ok(Json(json!({
            "task_id": null,
            "steered": true,
            "reply": pick("📥 Message delivered to the running task; it goes into the next step.", "📥 Mensagem entregue à tarefa em andamento; entra no próximo passo."),
            "steps": 0,
        })));
    }
    let req = crate::agent::AgentRunRequest {
        existing_task_id: None,
        root_task_id: None,
        depth: 0,
        thread_id: Some(thread_id.clone()),
        role: body.role.clone(),
        explicit_slots: body.slots.clone(),
        objective: body.message.clone(),
        autonomy: thread.autonomy_mode,
        max_steps: crate::agent::DEFAULT_MAX_AGENT_STEPS,
        goal_id: None,
        notify_whatsapp: body.mirror_whatsapp && thread.channel == "whatsapp",
        persist_to_thread: true,
    };
    let st_bg = st.clone();
    let tid_bg = thread_id.clone();
    let mirror_wa = body.mirror_whatsapp && thread.channel == "whatsapp";
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let res = crate::agent::run_autonomous_task(&st_bg, req).await;
        match res {
            Ok(outcome) => {
                let paused = outcome.is_paused();
                let reply = outcome.reply;
                let slot_id = outcome.slot_id.unwrap_or_default();
                let model = outcome.model.unwrap_or_default();
                let mut whatsapp_mirrored = false;
                if mirror_wa && !paused && !reply.trim().is_empty() {
                    match st_bg.dlp.redact(&reply) {
                        Ok(safe) => {
                            let wa_text = format!("[PC → {}]\n{}", slot_id, safe.text);
                            st_bg
                                .record_whatsapp_outbound("dashboard_mirror", &wa_text)
                                .await;
                            st_bg.push_notification(
                                "whatsapp.send_message",
                                json!({
                                    "target": "self_chat",
                                    "text": wa_text,
                                }),
                            );
                            whatsapp_mirrored = true;
                        }
                        Err(e) => {
                            tracing::warn!(
                                thread_id = %tid_bg,
                                error = %e,
                                "DLP blocked mirroring assistant reply to WhatsApp"
                            );
                        }
                    }
                }
                let _ = tx.send(Ok(json!({
                    "task_id": outcome.task_id,
                    "slot_id": slot_id,
                    "model": model,
                    "reply": reply,
                    "steps": outcome.steps,
                    "waiting_approval_id": outcome.waiting_approval_id,
                    "suspended_resume_at": outcome.suspended_resume_at,
                    "waiting_children": outcome.waiting_children,
                    "compacted": outcome.compacted,
                    "whatsapp_mirrored": whatsapp_mirrored,
                    "usage": {
                        "input_tokens": outcome.tokens_in,
                        "output_tokens": outcome.tokens_out,
                        "cache_read_tokens": outcome.cache_read_tokens,
                    },
                })));
            }
            Err(e) => {
                let _ = tx.send(Err(e));
            }
        }
    });

    let payload = rx
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "chat worker dropped unexpectedly".to_owned(),
            )
        })?
        .map_err(|e| {
            if e.is::<crate::agent::SetupNeeded>() {
                (StatusCode::FAILED_DEPENDENCY, e.to_string())
            } else {
                internal(e)
            }
        })?;
    Ok(Json(payload))
}

#[derive(Deserialize)]
struct MemorySearchQuery {
    q: String,
    scope: Option<String>,
    #[serde(default = "default_mem_limit")]
    limit: usize,
}

fn default_mem_limit() -> usize {
    8
}

async fn api_memory_search(
    State(st): State<DaemonState>,
    Query(q): Query<MemorySearchQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let hits = search_memory(&st.ledger, &q.q, q.scope.as_deref(), q.limit.min(30))
        .await
        .map_err(internal)?;
    let list: Vec<Value> = hits
        .into_iter()
        .map(|h| {
            json!({
                "doc_id": h.doc_id,
                "scope": h.scope,
                "title": h.title,
                "snippet": h.snippet,
                "score": h.score,
            })
        })
        .collect();
    Ok(Json(json!({ "hits": list })))
}

async fn list_approvals(
    State(st): State<DaemonState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let items = st.ledger.list_pending_approvals().await.map_err(internal)?;
    let list: Vec<Value> = items
        .into_iter()
        .map(|a| {
            let thread_id = a
                .payload_json
                .as_deref()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                .and_then(|v| {
                    v.get("thread_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                });
            json!({
                "approval_id": a.approval_id,
                "short_code": crate::state::approval_short_code(&a.approval_id),
                "task_id": a.task_id,
                "thread_id": thread_id,
                "tool_name": a.tool_name,
                "action_summary": a.action_summary,
                "args_redacted": a.args_redacted,
                "risk_reason": a.risk_reason,
                "decision": a.decision,
                "execution_status": a.execution_status,
                "execution_result": a.execution_result,
                "created_at": a.created_at,
            })
        })
        .collect();
    Ok(Json(json!({ "approvals": list })))
}

#[derive(Deserialize)]
struct DecideApprovalReq {
    decision: ApprovalDecision,
    #[serde(default = "default_via")]
    via: String,
    #[serde(default)]
    grant_session: bool,
}

fn default_via() -> String {
    "dashboard".to_owned()
}

async fn decide_approval(
    State(st): State<DaemonState>,
    wifi: Option<axum::Extension<crate::remote::ViaWifi>>,
    Path(id): Path<String>,
    Json(body): Json<DecideApprovalReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if body.grant_session && wifi.is_some() {
        return Err((
            StatusCode::FORBIDDEN,
            "not available over Wi-Fi access".into(),
        ));
    }
    let (updated, message) = crate::agent::decide_and_execute_approval_with_options(
        &st,
        &id,
        body.decision,
        &body.via,
        body.grant_session,
    )
    .await
    .map_err(internal)?;
    if !updated {
        // `message` says why (not found, already decided).
        return Err((StatusCode::CONFLICT, message));
    }
    Ok(Json(json!({
        "approval_id": id,
        "decision": body.decision,
        "decided_via": body.via,
        "message": message,
    })))
}

// --- Goals, Event Triggers, Scoped Grants & MCP Tools

fn goal_to_json(g: nexus_ledger::Goal) -> Value {
    let milestones: Value = serde_json::from_str(&g.milestones_json).unwrap_or_else(|_| json!([]));
    let state_val: Value = serde_json::from_str(&g.state_json).unwrap_or_else(|_| json!({}));
    json!({
        "goal_id": g.goal_id,
        "title": g.title,
        "description": g.description,
        "status": g.status,
        "project_id": g.project_id,
        "thread_id": g.thread_id,
        "role_profile": g.role_profile,
        "check_interval_secs": g.check_interval_secs,
        "next_check_at": g.next_check_at,
        "last_check_at": g.last_check_at,
        "milestones": milestones,
        "state": state_val,
        "last_summary": g.last_summary,
        "notify_whatsapp": g.notify_whatsapp,
        "category": g.category,
        "icon_key": g.icon_key,
        "next_action": g.next_action,
        "library_item_id": g.library_item_id,
        "space_id": g.space_id,
        "pinned": g.pinned,
        "updated_at": g.updated_at,
    })
}

async fn list_goals(State(st): State<DaemonState>) -> Result<Json<Value>, (StatusCode, String)> {
    let goals = st.ledger.list_goals(50).await.map_err(internal)?;
    let list: Vec<Value> = goals.into_iter().map(goal_to_json).collect();
    Ok(Json(json!({ "goals": list })))
}

#[derive(Deserialize)]
struct CreateGoalReq {
    title: String,
    description: Option<String>,
    project_id: Option<String>,
    thread_id: Option<String>,
    role_profile: Option<String>,
    check_interval_secs: Option<i64>,
    milestones: Option<Value>,
    notify_whatsapp: Option<bool>,
    category: Option<String>,
    icon_key: Option<String>,
    next_action: Option<String>,
    space_id: Option<String>,
}

async fn create_goal(
    State(st): State<DaemonState>,
    Json(body): Json<CreateGoalReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let title = body.title.trim();
    if title.is_empty() || title.len() > 240 {
        return Err((
            StatusCode::BAD_REQUEST,
            "title must be 1..=240 chars".into(),
        ));
    }
    let desc = body.description.as_deref().unwrap_or(title).trim();
    let role = body
        .role_profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("automation");
    if !st.router.config().routing.roles.contains_key(role) {
        return Err((StatusCode::BAD_REQUEST, format!("unknown role `{role}`")));
    }
    let interval = body.check_interval_secs.unwrap_or(1800).clamp(60, 86_400);
    let milestones_json = body
        .milestones
        .map(|v| v.to_string())
        .unwrap_or_else(|| "[]".to_owned());
    let goal_id = new_id("gol");
    let now = now_secs();
    st.ledger
        .create_goal(&NewGoal {
            goal_id: &goal_id,
            title,
            description: desc,
            project_id: body.project_id.as_deref(),
            thread_id: body.thread_id.as_deref(),
            role_profile: role,
            check_interval_secs: interval,
            next_check_at: now + 30,
            milestones_json: &milestones_json,
            notify_whatsapp: body.notify_whatsapp.unwrap_or(true),
        })
        .await
        .map_err(internal)?;
    if body.category.is_some()
        || body.icon_key.is_some()
        || body.next_action.is_some()
        || body.space_id.is_some()
    {
        let _ = st
            .ledger
            .update_goal_metadata(
                &goal_id,
                body.category.as_deref(),
                body.icon_key.as_deref(),
                body.next_action.as_deref(),
                None,
                body.space_id.as_deref(),
                None,
            )
            .await;
    }
    Ok(Json(json!({ "goal_id": goal_id, "status": "ACTIVE" })))
}

#[derive(Deserialize)]
struct PatchGoalReq {
    status: Option<GoalStatus>,
    milestones: Option<Value>,
    state: Option<Value>,
    summary: Option<String>,
    run_now: Option<bool>,
    category: Option<String>,
    icon_key: Option<String>,
    next_action: Option<String>,
    library_item_id: Option<String>,
    pinned: Option<bool>,
}

async fn patch_goal(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    Json(body): Json<PatchGoalReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let ms = body.milestones.map(|v| v.to_string());
    let sv = body.state.map(|v| v.to_string());
    let next_at = body.run_now.filter(|&b| b).map(|_| now_secs());
    let ok = st
        .ledger
        .update_goal_progress(
            &id,
            body.status,
            ms.as_deref(),
            sv.as_deref(),
            body.summary.as_deref(),
            next_at,
        )
        .await
        .map_err(internal)?;
    if !ok {
        return Err((StatusCode::NOT_FOUND, format!("goal `{id}` not found")));
    }
    if body.category.is_some()
        || body.icon_key.is_some()
        || body.next_action.is_some()
        || body.library_item_id.is_some()
        || body.pinned.is_some()
    {
        let _ = st
            .ledger
            .update_goal_metadata(
                &id,
                body.category.as_deref(),
                body.icon_key.as_deref(),
                body.next_action.as_deref(),
                body.library_item_id.as_deref(),
                None,
                body.pinned,
            )
            .await;
    }
    if body.run_now == Some(true) {
        let st_c = st.clone();
        tokio::spawn(async move {
            crate::agent::dispatch_due_goals(&st_c).await;
        });
    }
    Ok(Json(json!({ "goal_id": id, "updated": true })))
}

async fn list_triggers(State(st): State<DaemonState>) -> Result<Json<Value>, (StatusCode, String)> {
    let items = st.ledger.list_triggers().await.map_err(internal)?;
    let list: Vec<Value> = items
        .into_iter()
        .map(|t| {
            let cfg: Value = serde_json::from_str(&t.config_json).unwrap_or_else(|_| json!({}));
            json!({
                "trigger_id": t.trigger_id,
                "name": t.name,
                "kind": t.kind,
                "config": cfg,
                "action_prompt": t.action_prompt,
                "role_profile": t.role_profile,
                "goal_id": t.goal_id,
                "cooldown_secs": t.cooldown_secs,
                "last_fired_at": t.last_fired_at,
                "enabled": t.enabled,
            })
        })
        .collect();
    Ok(Json(json!({ "triggers": list })))
}

#[derive(Deserialize)]
struct CreateTriggerReq {
    name: String,
    #[serde(default = "default_webhook_kind")]
    kind: TriggerKind,
    config: Option<Value>,
    action_prompt: String,
    role_profile: Option<String>,
    goal_id: Option<String>,
    cooldown_secs: Option<i64>,
    enabled: Option<bool>,
}

fn default_webhook_kind() -> TriggerKind {
    TriggerKind::Webhook
}

async fn create_trigger(
    State(st): State<DaemonState>,
    Json(body): Json<CreateTriggerReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let name = body.name.trim();
    let prompt = body.action_prompt.trim();
    if name.is_empty() || prompt.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "name and action_prompt are required".into(),
        ));
    }
    let cfg = body.config.unwrap_or_else(|| json!({}));
    if body.kind == TriggerKind::CommandWatch {
        let cmd = cfg
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if cmd.is_empty() {
            return Err((
                StatusCode::BAD_REQUEST,
                "command_watch trigger requires config.command".into(),
            ));
        }
        if matches!(
            st.policy
                .evaluate("shell.exec_outside_worktree", cmd, AutonomyMode::Auto),
            nexus_security::PolicyDecision::Deny { .. }
        ) {
            return Err((
                StatusCode::FORBIDDEN,
                "catastrophic command blocked by policy".into(),
            ));
        }
    }
    let role = body
        .role_profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("automation");
    if !st.router.config().routing.roles.contains_key(role) {
        return Err((StatusCode::BAD_REQUEST, format!("unknown role `{role}`")));
    }
    let tid = new_id("trg");
    let cfg_str = cfg.to_string();
    st.ledger
        .create_trigger(&NewTrigger {
            trigger_id: &tid,
            name,
            kind: body.kind,
            config_json: &cfg_str,
            action_prompt: prompt,
            role_profile: role,
            goal_id: body.goal_id.as_deref(),
            cooldown_secs: body.cooldown_secs.unwrap_or(300).clamp(15, 86_400),
            enabled: body.enabled.unwrap_or(true),
        })
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "trigger_id": tid,
        "webhook_url": format!("/api/v1/triggers/{tid}/fire"),
    })))
}

#[derive(Deserialize)]
struct PatchTriggerReq {
    enabled: bool,
}

async fn patch_trigger(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    Json(body): Json<PatchTriggerReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let ok = st
        .ledger
        .set_trigger_enabled(&id, body.enabled)
        .await
        .map_err(internal)?;
    if !ok {
        return Err((StatusCode::NOT_FOUND, format!("trigger `{id}` not found")));
    }
    Ok(Json(json!({ "trigger_id": id, "enabled": body.enabled })))
}

async fn fire_trigger(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(trg) = st.ledger.get_trigger(&id).await.map_err(internal)? else {
        return Err((StatusCode::NOT_FOUND, format!("trigger `{id}` not found")));
    };
    if !trg.enabled {
        return Err((StatusCode::CONFLICT, format!("trigger `{id}` is disabled")));
    }
    let now = now_secs();
    let force = body
        .as_ref()
        .and_then(|b| b.0.get("force").and_then(Value::as_bool))
        .unwrap_or(false);
    if !force
        && let Some(last) = trg.last_fired_at
        && now.saturating_sub(last) < trg.cooldown_secs
    {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            format!(
                "trigger `{id}` in cooldown ({}s remaining)",
                trg.cooldown_secs - now.saturating_sub(last)
            ),
        ));
    }
    let payload_str = body
        .map(|b| b.0.to_string())
        .unwrap_or_else(|| "{}".to_owned());
    let fp = nexus_memory::content_hash(payload_str.as_bytes());
    let task_id = crate::agent::fire_trigger_action(&st, &trg, &payload_str)
        .await
        .map_err(internal)?;
    let _ = st
        .ledger
        .mark_trigger_fired(&trg.trigger_id, Some(&fp), now)
        .await;
    Ok(Json(json!({
        "trigger_id": id,
        "task_id": task_id,
        "status": "FIRED",
    })))
}

async fn list_thread_grants(
    State(st): State<DaemonState>,
    Path(thread_id): Path<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let grants = st
        .ledger
        .list_active_grants(&thread_id, now_secs())
        .await
        .map_err(internal)?;
    let list: Vec<Value> = grants
        .into_iter()
        .map(|g| {
            json!({
                "grant_id": g.grant_id,
                "scope_pattern": g.scope_pattern,
                "expires_at": g.expires_at,
                "created_at": g.created_at,
            })
        })
        .collect();
    Ok(Json(json!({ "thread_id": thread_id, "grants": list })))
}

#[derive(Deserialize)]
struct AddGrantReq {
    scope_pattern: String,
    ttl_secs: Option<i64>,
}

async fn add_thread_grant(
    State(st): State<DaemonState>,
    Path(thread_id): Path<String>,
    Json(body): Json<AddGrantReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let pat = body.scope_pattern.trim();
    if pat.is_empty() || pat.len() > 80 {
        return Err((StatusCode::BAD_REQUEST, "invalid scope_pattern".into()));
    }
    if st
        .ledger
        .get_thread(&thread_id)
        .await
        .map_err(internal)?
        .is_none()
    {
        return Err((
            StatusCode::NOT_FOUND,
            format!("thread `{thread_id}` not found"),
        ));
    }
    let gid = new_id("grt");
    let expires_at = body.ttl_secs.map(|s| now_secs() + s.clamp(60, 7 * 86_400));
    st.ledger
        .add_autonomy_grant(&gid, &thread_id, pat, expires_at)
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "grant_id": gid,
        "scope_pattern": pat,
        "expires_at": expires_at,
    })))
}

async fn list_mcp_tools(
    State(st): State<DaemonState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let tools = st.mcp.list_tools(None, &st.dlp).await.map_err(internal)?;
    Ok(Json(json!({
        "servers": st.mcp.server_names(),
        "tools": tools,
    })))
}

async fn list_crons(State(st): State<DaemonState>) -> Result<Json<Value>, (StatusCode, String)> {
    let jobs = st.ledger.list_cron_jobs().await.map_err(internal)?;
    let list: Vec<Value> = jobs
        .into_iter()
        .map(|j| {
            json!({
                "cron_id": j.cron_id,
                "name": j.name,
                "kind": j.kind,
                "schedule_expr": j.schedule_expr,
                "project_id": j.project_id,
                "role_profile": j.role_profile,
                "enabled": j.enabled,
                "last_status": j.last_status,
                "last_output_preview": j.last_output_preview,
                "last_run_at": j.last_run_at,
                "next_run_at": j.next_run_at,
            })
        })
        .collect();
    Ok(Json(json!({ "crons": list })))
}

async fn run_cron(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<Value>), (StatusCode, String)> {
    // Detached run: long scripts (e.g. bridge-lock waits + uploads) must survive the
    // dashboard request going away; the result lands in the cron row / event stream.
    let handle = st
        .watchdog
        .spawn_now(&id, now_secs())
        .await
        .map_err(|e| match e {
            nexus_orchestrator::OrchestratorError::CronNotFound(_) => {
                (StatusCode::NOT_FOUND, e.to_string())
            }
            nexus_orchestrator::OrchestratorError::CronAlreadyRunning(_) => {
                (StatusCode::CONFLICT, e.to_string())
            }
            other => internal(other),
        })?;
    let cron_id = id.clone();
    tokio::spawn(async move {
        match handle.await {
            Ok(Ok(rep)) => tracing::info!(
                cron_id = %rep.cron_id,
                task_id = %rep.task_id,
                succeeded = rep.succeeded,
                "manual cron run finished"
            ),
            Ok(Err(e)) => tracing::warn!(cron_id = %cron_id, error = %e, "manual cron run failed"),
            Err(e) => {
                tracing::error!(cron_id = %cron_id, error = %e, "manual cron run task panicked")
            }
        }
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "cron_id": id,
            "started": true,
        })),
    ))
}

async fn list_ptys(State(st): State<DaemonState>) -> Json<Value> {
    Json(json!({ "sessions": st.pty_hub.list_ids() }))
}

#[derive(Deserialize)]
struct SpawnPtyReq {
    session_id: Option<String>,
    task_id: Option<String>,
    project_id: Option<String>,
}

async fn spawn_pty(
    State(st): State<DaemonState>,
    Json(body): Json<SpawnPtyReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let worktrees_root = st.orchestrator.worktrees().worktrees_root().to_path_buf();
    let (cwd, default_sid) = if let Some(tid) = body.task_id.as_deref() {
        let Some(task) = st.ledger.get_task(tid).await.map_err(internal)? else {
            return Err((StatusCode::NOT_FOUND, format!("task `{tid}` not found")));
        };
        let Some(wt) = task.worktree_path.as_deref() else {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("task `{tid}` has no worktree"),
            ));
        };
        let Some(confined) = resolve_confined_worktree(&worktrees_root, wt)
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?
        else {
            return Err((
                StatusCode::NOT_FOUND,
                format!("worktree for task `{tid}` does not exist on disk"),
            ));
        };
        (confined, tid.to_owned())
    } else if let Some(pid) = body.project_id.as_deref().filter(|s| !s.trim().is_empty()) {
        let Some(spec) = st.resolve_project_spec(pid).await else {
            return Err((StatusCode::NOT_FOUND, format!("project `{pid}` not found")));
        };
        let Some(dir) = crate::sessions::validate_project_dir(&spec.repo_path) else {
            return Err((
                StatusCode::FORBIDDEN,
                format!("project directory for `{pid}` is invalid or outside HOME"),
            ));
        };
        let clean: String = pid
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .take(40)
            .collect();
        let base_sid = format!("pty_{clean}");
        let sid = if st.pty_hub.get(&base_sid).is_some() {
            new_id(&format!("pty_{clean}"))
        } else {
            base_sid
        };
        (dir, sid)
    } else {
        // No task/project: open in the owner's home, like a normal Mac terminal.
        let home_dir = nexus_protocol::os::home_var_os()
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_dir());
        match home_dir {
            Some(h) => (h, new_id("pty")),
            None => {
                std::fs::create_dir_all(&worktrees_root).map_err(internal)?;
                (worktrees_root, new_id("pty"))
            }
        }
    };

    let session_id = body.session_id.unwrap_or(default_sid);

    let hub = st.pty_hub.clone();
    let sid_c = session_id.clone();
    let task_id_c = body.task_id.clone();
    let cwd_c = cwd.clone();
    tokio::task::spawn_blocking(move || {
        hub.spawn_shell_for_task(&sid_c, task_id_c.as_deref(), &cwd_c)
    })
    .await
    .map_err(internal)?
    .map_err(|e| match e {
        PtyHubError::InvalidSessionId(_) => (StatusCode::BAD_REQUEST, e.to_string()),
        PtyHubError::MaxSessionsReached(_) => (StatusCode::TOO_MANY_REQUESTS, e.to_string()),
        PtyHubError::Spawn(_) => internal(e),
    })?;

    Ok(Json(json!({
        "session_id": session_id,
        "cwd": cwd.to_string_lossy(),
    })))
}

#[derive(Deserialize)]
struct PtyWsQuery {
    ticket: Option<String>,
}

async fn task_pty_ws(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<PtyWsQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let expected_scope = format!("pty:{id}");
    if !check_stream_auth(&st, &headers, q.ticket.as_deref(), &expected_scope) {
        return (StatusCode::UNAUTHORIZED, "missing or invalid stream auth").into_response();
    }
    let Some(session) = st.pty_hub.get(&id) else {
        return (StatusCode::NOT_FOUND, format!("no live PTY session `{id}`")).into_response();
    };
    let shutdown = st.shutdown.clone();
    ws.on_upgrade(move |socket| handle_pty_socket(socket, session, shutdown))
}

enum PtyControl {
    Input(Vec<u8>),
    Resize { rows: u16, cols: u16 },
}

async fn handle_pty_socket(
    mut socket: WebSocket,
    session: std::sync::Arc<nexus_harness::PtySession>,
    mut shutdown: watch::Receiver<bool>,
) {
    let (snapshot, mut rx) = session.subscribe_with_snapshot();
    if !snapshot.is_empty()
        && socket
            .send(WsMessage::Binary(snapshot.into()))
            .await
            .is_err()
    {
        return;
    }

    // Dedicated blocking writer preserves strict FIFO ordering for pasted input
    // without ever blocking Tokio async worker threads.
    let (ctl_tx, mut ctl_rx) = tokio::sync::mpsc::channel::<PtyControl>(64);
    let sess_writer = std::sync::Arc::clone(&session);
    tokio::task::spawn_blocking(move || {
        while let Some(cmd) = ctl_rx.blocking_recv() {
            match cmd {
                PtyControl::Input(bytes) => {
                    if sess_writer.write_input(&bytes).is_err() {
                        break;
                    }
                }
                PtyControl::Resize { rows, cols } => {
                    let _ = sess_writer.resize(rows, cols);
                }
            }
        }
    });

    loop {
        if *shutdown.borrow() {
            break;
        }
        tokio::select! {
            _ = shutdown.changed() => break,
            chunk = rx.recv() => {
                match chunk {
                    Ok(bytes) => {
                        if socket.send(WsMessage::Binary(bytes.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // Resync viewport cleanly from the ring buffer on overflow.
                        let mut resync = b"\x1b[2J\x1b[H".to_vec();
                        resync.extend_from_slice(&session.snapshot());
                        if socket.send(WsMessage::Binary(resync.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(WsMessage::Text(txt))) => {
                        if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                            match v.get("type").and_then(Value::as_str) {
                                Some("input") => {
                                    if let Some(d) = v.get("data").and_then(Value::as_str) {
                                        let _ = ctl_tx.try_send(PtyControl::Input(d.as_bytes().to_vec()));
                                    }
                                }
                                Some("resize") => {
                                    let rows = v.get("rows").and_then(Value::as_u64).unwrap_or(32).clamp(4, 200) as u16;
                                    let cols = v.get("cols").and_then(Value::as_u64).unwrap_or(120).clamp(20, 400) as u16;
                                    let _ = ctl_tx.try_send(PtyControl::Resize { rows, cols });
                                }
                                _ => {}
                            }
                        }
                    }
                    Some(Ok(WsMessage::Close(_))) | None => break,
                    _ => {}
                }
            }
        }
    }
}

async fn pc_sysinfo(State(st): State<DaemonState>) -> Result<Json<Value>, (StatusCode, String)> {
    let policy = st.policy.clone();
    let info = tokio::task::spawn_blocking(move || {
        nexus_pc::collect_sysinfo(&policy, AutonomyMode::Balanced)
    })
    .await
    .map_err(internal)?
    .map_err(internal)?;
    Ok(Json(json!(info)))
}

#[derive(Deserialize, Default)]
struct ScreenshotReq {
    display: Option<u32>,
}

async fn pc_screenshot(
    State(st): State<DaemonState>,
    body: Option<Json<ScreenshotReq>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let display = body.and_then(|b| b.0.display);
    let shot = nexus_pc::capture_screenshot(
        &st.policy,
        &st.artifacts_dir,
        display,
        AutonomyMode::Balanced,
    )
    .await
    .map_err(|e| match e {
        nexus_pc::PcError::InvalidInput(_) => (StatusCode::BAD_REQUEST, e.to_string()),
        nexus_pc::PcError::PolicyDenied(_) | nexus_pc::PcError::ApprovalRequired { .. } => {
            (StatusCode::FORBIDDEN, e.to_string())
        }
        other => internal(other),
    })?;
    Ok(Json(json!(shot)))
}

async fn browser_status(State(st): State<DaemonState>) -> Json<Value> {
    let ext = match st.browser.extension.status().await {
        Ok(v) => json!({
            "reachable": true,
            "extension_connected": v.get("extension_connected").cloned().unwrap_or(Value::Null),
            "ws_clients": v.get("ws_clients").cloned().unwrap_or(Value::Null),
            "uptime_seconds": v.get("uptime_seconds").cloned().unwrap_or(Value::Null),
        }),
        Err(e) => json!({ "reachable": false, "error": e.to_string() }),
    };
    let public_running = st.browser.public.is_running().await;
    Json(json!({
        "authenticated_extension": ext,
        "public_isolated_sidecar": {
            "running": public_running,
            "idle_memory_mb": if public_running { Value::Null } else { json!(0) }
        }
    }))
}

#[derive(Deserialize)]
struct LaunchCodeTaskReq {
    project_id: String,
    objective: String,
    #[serde(default = "default_true")]
    require_merge_approval: bool,
}

fn default_true() -> bool {
    true
}

async fn launch_code_task(
    State(st): State<DaemonState>,
    Json(body): Json<LaunchCodeTaskReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let task_id = st
        .launch_code_task_bg(
            &body.project_id,
            &body.objective,
            body.require_merge_approval,
            "dashboard",
            false,
        )
        .await
        .map_err(|e| match e {
            LaunchCodeTaskError::InvalidObjective => (StatusCode::BAD_REQUEST, e.to_string()),
            LaunchCodeTaskError::UnknownProject(_) => (StatusCode::NOT_FOUND, e.to_string()),
            LaunchCodeTaskError::ConcurrencyLimit => (StatusCode::TOO_MANY_REQUESTS, e.to_string()),
            LaunchCodeTaskError::Internal(err) => internal(err),
        })?;

    Ok(Json(json!({
        "task_id": task_id,
        "project_id": body.project_id,
        "status": "QUEUED",
    })))
}

/// Real subscription usage per CLI driver and account. Only what the harness
/// itself reported appears; the dashboard shows "sem dado" for the rest.
async fn get_quotas() -> Result<Json<Value>, (StatusCode, String)> {
    use nexus_harness::quota_probe;
    let codex = tokio::task::spawn_blocking(|| {
        quota_probe::default_codex_sessions_dir().and_then(|d| quota_probe::latest_codex_quota(&d))
    })
    .await
    .map_err(internal)?;
    let mut quotas = Vec::new();
    for (account, windows) in quota_probe::claude_accounts() {
        if !windows.is_empty() {
            quotas.push(json!({ "driver": "claude-code", "account": account, "windows": windows }));
        }
    }
    if let Some(w) = codex {
        quotas.push(json!({ "driver": "codex-cli", "account": null, "windows": w }));
    }
    for (group, windows) in quota_probe::agy_groups() {
        quotas.push(json!({ "driver": "antigravity-cli", "account": group, "windows": windows }));
    }
    Ok(Json(json!({ "quotas": quotas })))
}

/// Measures stale subscription usage now (Claude: one tiny request per account
/// older than 10 min, at most once a minute; Antigravity: `agy usage`, no
/// quota spent), then returns `get_quotas`.
async fn probe_quotas(State(st): State<DaemonState>) -> Result<Json<Value>, (StatusCode, String)> {
    // `agy usage` takes ~25 s: run it detached from this request (the throttle
    // inside keeps it to one at a time); the panel's 30 s poll picks it up.
    tokio::spawn(async move {
        if crate::sessions::probe_agy_quota().await {
            reopen_agy_auth_slots(&st).await;
        }
    });
    let measured = crate::sessions::probe_claude_quotas().await;
    let Json(mut body) = get_quotas().await?;
    body["measured"] = json!(measured);
    Ok(Json(body))
}

/// `agy usage` just answered, so the Antigravity login is valid again: an
/// `antigravity-cli` slot parked `OPEN` by an auth failure is closed now
/// instead of waiting for its hourly re-probe. Quota/cooldown states are left alone.
async fn reopen_agy_auth_slots(st: &DaemonState) {
    let Ok(health) = st.ledger.all_slot_health().await else {
        return;
    };
    let cfg = st.router.config();
    let now = now_secs();
    for h in health {
        let is_agy = cfg.accounts.slots.get(&h.slot_id).is_some_and(|s| {
            s.driver.as_deref() == Some("antigravity-cli")
                && s.kind == nexus_protocol::ProviderKind::CliSub
                && s.profile_dir.is_none()
        });
        let auth_open = h.circuit_state == nexus_protocol::CircuitState::Open
            && h.last_error.as_deref().is_some_and(|e| {
                e.starts_with("auth failed") && !e.to_ascii_lowercase().contains("ineligible")
            });
        if is_agy && auth_open {
            match st
                .ledger
                .close_if_still_open(&h.slot_id, h.updated_at, now)
                .await
            {
                Ok(true) => {
                    tracing::info!(slot = %h.slot_id, "agy login valid again: auth-open slot closed")
                }
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(slot = %h.slot_id, error = %e, "agy auth-open slot close failed")
                }
            }
        }
    }
}

async fn get_harness() -> Result<Json<Value>, (StatusCode, String)> {
    let info = tokio::task::spawn_blocking(crate::sessions::discover_harness)
        .await
        .map_err(internal)?;
    Ok(Json(json!(info)))
}

#[derive(Deserialize)]
struct ExternalSessionsQuery {
    #[serde(default = "default_ext_limit")]
    limit: usize,
    project_id: Option<String>,
    source: Option<String>,
    profile: Option<String>,
}

fn default_ext_limit() -> usize {
    150
}

fn redact_or_fallback(dlp: &nexus_security::DlpRedactor, raw: &str, fallback: &str) -> String {
    match dlp.redact(raw) {
        Ok(safe) => safe.text,
        Err(_) => fallback.to_owned(),
    }
}

async fn list_external_sessions(
    State(st): State<DaemonState>,
    Query(q): Query<ExternalSessionsQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let limit = q.limit.clamp(1, 500);
    let index = st.workspace_index().await;
    let profile_filter = q
        .profile
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let sessions: Vec<_> = index
        .sessions
        .iter()
        .filter(|s| {
            q.project_id
                .as_deref()
                .is_none_or(|pid| s.project_id == pid)
        })
        .filter(|s| q.source.as_deref().is_none_or(|src| s.source == src))
        .filter(|s| profile_filter.is_none_or(|prof| s.profile.as_deref() == Some(prof)))
        .take(limit)
        .cloned()
        .map(|mut s| {
            s.title = redact_or_fallback(
                &st.dlp,
                &s.title,
                pick("[title redacted by DLP]", "[título redigido por DLP]"),
            );
            s
        })
        .collect();
    Ok(Json(json!({
        "sessions": sessions,
        "claude_profiles": index.claude_profiles,
    })))
}

async fn list_active_external_turns(State(st): State<DaemonState>) -> Json<Value> {
    let (active, recent) = st.code_runners.list_external_turns();
    Json(json!({
        "active": active,
        "recent": recent,
        "capacity": crate::sessions::external_turn_capacity(),
    }))
}

async fn external_session_messages(
    State(st): State<DaemonState>,
    Path((source, session_id)): Path<(String, String)>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let index = st.workspace_index().await;
    let transcript =
        crate::sessions::read_external_transcript(&index, &st.dlp, &source, &session_id)
            .await
            .map_err(|e| {
                if e.contains("not found") {
                    (StatusCode::NOT_FOUND, e)
                } else if e.contains("invalid")
                    || e.contains("unsupported")
                    || e.contains("escapes")
                {
                    (StatusCode::BAD_REQUEST, e)
                } else {
                    (StatusCode::INTERNAL_SERVER_ERROR, e)
                }
            })?;
    Ok(Json(json!(transcript)))
}

#[derive(Deserialize)]
struct SendExternalSessionReq {
    source: String,
    project_id: String,
    session_id: Option<String>,
    message: String,
    #[serde(default)]
    background: bool,
    #[serde(default)]
    notify_whatsapp: bool,
    /// claude-code only: optional `--model` / `--effort` / `profile` overrides.
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    profile: Option<String>,
}

async fn send_external_session(
    State(st): State<DaemonState>,
    Json(body): Json<SendExternalSessionReq>,
) -> Result<Response, (StatusCode, String)> {
    let launched = st
        .launch_external_session_turn(
            &body.source,
            &body.project_id,
            body.session_id.as_deref(),
            &body.message,
            body.notify_whatsapp,
            crate::sessions::ClaudeOverrides {
                model: body.model.clone(),
                effort: body.effort.clone(),
                profile: body.profile.clone(),
            },
        )
        .await
        .map_err(|e| match e {
            LaunchExternalTurnError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            LaunchExternalTurnError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            LaunchExternalTurnError::Forbidden(m) => (StatusCode::FORBIDDEN, m),
            LaunchExternalTurnError::TooManyRequests(m) => (StatusCode::TOO_MANY_REQUESTS, m),
            LaunchExternalTurnError::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
        })?;

    if body.background {
        return Ok((
            StatusCode::ACCEPTED,
            Json(json!({
                "task_id": launched.task_id,
                "status": if launched.queued { "QUEUED" } else { "RUNNING" },
                "queued": launched.queued,
                "source": launched.source,
                "session_id": launched.session_id,
                "handed_off_from": launched.handed_off_from,
                "project_id": launched.project_id,
                "repo_path": launched.repo_path,
            })),
        )
            .into_response());
    }

    let launched_task_id = launched.task_id.clone();
    match launched.rx.await {
        Ok(Ok(turn)) => Ok(Json(json!({
            "task_id": turn.task_id,
            "source": turn.source,
            "session_id": turn.session_id,
            "handed_off_from": turn.handed_off_from,
            "project_id": turn.project_id,
            "repo_path": turn.repo_path,
            "reply": turn.reply,
            "usage": {
                "input_tokens": turn.input_tokens,
                "output_tokens": turn.output_tokens,
                "cache_read_tokens": turn.cache_read_tokens,
            },
        }))
        .into_response()),
        Ok(Err(err)) if crate::external_resume::is_resume_scheduled(&err) => {
            // Timed out but parked for automatic resume: the task is still alive.
            Ok((
                StatusCode::ACCEPTED,
                Json(json!({
                    "task_id": launched_task_id,
                    "status": "RESUMING",
                    "detail": err,
                })),
            )
                .into_response())
        }
        Ok(Err(err)) => {
            let code = if err.contains("parallel") || err.contains("paralelo") {
                StatusCode::TOO_MANY_REQUESTS
            } else if err.contains("invalid")
                || err.contains("unsupported")
                || err.contains("must be")
            {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            };
            Err((code, err))
        }
        Err(_) => Err((
            StatusCode::CONFLICT,
            pick(
                "the external session was cancelled before it finished",
                "sessão externa foi cancelada antes de concluir",
            )
            .to_owned(),
        )),
    }
}

#[derive(Deserialize)]
struct WhatsAppSendReq {
    #[serde(alias = "chat_id", alias = "chatId")]
    chat_id: Option<String>,
    text: Option<String>,
    message: Option<String>,
}

const ALLOWED_OWNER_CHAT_IDS: &[&str] = &["self_chat", "self"];

/// Accepts the owner's own chat: `self_chat`/`self`, or any WhatsApp id listed
/// (comma-separated) in `THEONEBOT_OWNER_CHAT_IDS`.
fn is_allowed_owner_chat(chat_id: Option<&str>) -> bool {
    match chat_id.map(str::trim).filter(|s| !s.is_empty()) {
        None => true,
        Some(id) => {
            ALLOWED_OWNER_CHAT_IDS.contains(&id)
                || std::env::var("THEONEBOT_OWNER_CHAT_IDS")
                    .is_ok_and(|v| v.split(',').any(|x| x.trim() == id))
        }
    }
}

pub(crate) async fn dispatch_self_whatsapp(
    st: &DaemonState,
    source: &str,
    raw_text: &str,
) -> Result<Value, (StatusCode, String)> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "empty whatsapp message".into()));
    }
    if st.outbound_tx.receiver_count() == 0 {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "whatsapp sidecar not connected".into(),
        ));
    }
    let safe = st
        .dlp
        .redact(trimmed)
        .map_err(|e| (StatusCode::FORBIDDEN, format!("DLP blocked message: {e}")))?;
    let msg_id = new_id("wamsg");
    let payload = json!({
        "jsonrpc": "2.0",
        "method": "whatsapp.send_message",
        "params": {
            "target": "self_chat",
            "text": safe.text,
        },
    })
    .to_string();
    st.outbound_tx.send(payload).map_err(|_| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "whatsapp sidecar channel closed".into(),
        )
    })?;
    st.record_whatsapp_outbound(source, &safe.text).await;
    Ok(json!({
        "ok": true,
        "success": true,
        "status": "queued",
        "messageId": msg_id,
    }))
}

async fn send_whatsapp_self(
    State(st): State<DaemonState>,
    Json(body): Json<WhatsAppSendReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if !is_allowed_owner_chat(body.chat_id.as_deref()) {
        return Err((
            StatusCode::FORBIDDEN,
            "self-chat endpoint refuses third-party chatId".into(),
        ));
    }
    let text = body.text.or(body.message).unwrap_or_default();
    let res = dispatch_self_whatsapp(&st, "api_send", &text).await?;
    Ok(Json(res))
}

const DEFAULT_PREFERENCES_PROFILE: &str = "default";
const MAX_COMPOSER_OPTIMIZE_BYTES: usize = 200 * 1024;

async fn get_preferences(
    State(st): State<DaemonState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let row = st
        .ledger
        .get_ui_preferences(DEFAULT_PREFERENCES_PROFILE)
        .await
        .map_err(internal)?;
    let (prefs, updated_at) = match row {
        Some((raw, ts)) => {
            match serde_json::from_str::<crate::preferences::UiPreferencesPayload>(&raw) {
                Ok(mut parsed) => {
                    if parsed.validate_and_normalize(ts).is_ok() {
                        (parsed, ts)
                    } else {
                        tracing::warn!(
                            "invalid stored ui_preferences row; falling back to default"
                        );
                        (crate::preferences::UiPreferencesPayload::default(), 0)
                    }
                }
                Err(_) => {
                    tracing::warn!("corrupted ui_preferences row; falling back to default theme");
                    (crate::preferences::UiPreferencesPayload::default(), 0)
                }
            }
        }
        None => (crate::preferences::UiPreferencesPayload::default(), 0),
    };
    Ok(Json(json!({
        "preferences": prefs,
        "updated_at": updated_at,
    })))
}

async fn put_preferences(
    State(st): State<DaemonState>,
    Json(mut body): Json<crate::preferences::UiPreferencesPayload>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let ts = now_secs();
    body.validate_and_normalize(ts)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let encoded = serde_json::to_string(&body).map_err(internal)?;
    st.ledger
        .upsert_ui_preferences(DEFAULT_PREFERENCES_PROFILE, &encoded, ts)
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "preferences": body,
        "updated_at": ts,
    })))
}

/// Language of the messages the daemon and the WhatsApp sidecar write.
/// `chosen` is false while the owner has not picked one (English is used).
async fn get_language(State(st): State<DaemonState>) -> Result<Json<Value>, (StatusCode, String)> {
    let stored = crate::preferences::load_language(&st.ledger)
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "language": stored.unwrap_or_else(lang::current),
        "chosen": stored.is_some(),
    })))
}

async fn put_language(
    State(st): State<DaemonState>,
    Json(body): Json<crate::preferences::LanguagePreference>,
) -> Result<Json<Value>, (StatusCode, String)> {
    // Stored, active and announced language change together, one request at a time.
    static WRITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _write = WRITE.lock().await;
    crate::preferences::save_language(&st.ledger, body.language, now_secs())
        .await
        .map_err(internal)?;
    lang::set(body.language);
    st.push_notification("language.changed", json!({ "language": body.language }));
    Ok(Json(json!({ "language": body.language, "chosen": true })))
}

fn cache_hit_ratio(tokens_in: u64, cache_read_tokens: u64) -> f64 {
    // Contract: `tokens_in` already includes `cache_read_tokens` across all normalized
    // router adapters and SQL telemetry aggregates.
    let denom = tokens_in.max(cache_read_tokens);
    if denom == 0 {
        0.0
    } else {
        (cache_read_tokens as f64 / denom as f64).clamp(0.0, 1.0)
    }
}

async fn token_telemetry(
    State(st): State<DaemonState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let now = now_secs();
    let summary = st
        .ledger
        .token_telemetry_summary(now)
        .await
        .map_err(internal)?;
    let pools = st.ledger.pool_usage_windows(now).await.unwrap_or_default();
    let by_pool: Vec<Value> = pools
        .into_iter()
        .map(|p| {
            json!({
                "quota_pool": p.quota_pool,
                "calls_5h": p.calls_5h,
                "tokens_5h": p.tokens_5h,
                "calls_24h": p.calls_24h,
                "tokens_24h": p.tokens_24h,
                "cost_24h_usd": p.cost_24h_usd,
            })
        })
        .collect();
    Ok(Json(json!({
        "window_24h": {
            "calls": summary.window_24h.calls,
            "tokens_in": summary.window_24h.tokens_in,
            "tokens_out": summary.window_24h.tokens_out,
            "cache_read_tokens": summary.window_24h.cache_read_tokens,
            "cache_write_tokens": summary.window_24h.cache_write_tokens,
            "cache_hit_ratio": cache_hit_ratio(summary.window_24h.tokens_in, summary.window_24h.cache_read_tokens),
            "cost_usd": summary.window_24h.cost_usd,
        },
        "window_7d": {
            "calls": summary.window_7d.calls,
            "tokens_in": summary.window_7d.tokens_in,
            "tokens_out": summary.window_7d.tokens_out,
            "cache_read_tokens": summary.window_7d.cache_read_tokens,
            "cache_write_tokens": summary.window_7d.cache_write_tokens,
            "cache_hit_ratio": cache_hit_ratio(summary.window_7d.tokens_in, summary.window_7d.cache_read_tokens),
            "cost_usd": summary.window_7d.cost_usd,
        },
        "crons_summary": {
            "script_total": summary.crons.script_total,
            "script_enabled": summary.crons.script_enabled,
            "agent_total": summary.crons.agent_total,
            "agent_enabled": summary.crons.agent_enabled,
            "zero_token_runs_24h": summary.crons.zero_token_runs_24h,
        },
        "by_pool": by_pool,
        "cache_policy": {
            "stable_system_prefix": true,
            "thread_affinity_ttl_secs": nexus_memory::CACHE_AFFINITY_TTL_SECS,
            "lcc_available": nexus_memory::is_lcc_available(),
        },
    })))
}

#[derive(Deserialize)]
struct ComposerOptimizeReq {
    text: String,
    max_chars: Option<usize>,
}

async fn optimize_composer(
    State(st): State<DaemonState>,
    Json(body): Json<ComposerOptimizeReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if body.text.trim().is_empty() {
        return Err((StatusCode::BAD_REQUEST, "text cannot be empty".into()));
    }
    if body.text.len() > MAX_COMPOSER_OPTIMIZE_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("text exceeds max size of {MAX_COMPOSER_OPTIMIZE_BYTES} bytes"),
        ));
    }
    let max_chars = body.max_chars.unwrap_or(4_000).clamp(500, 32_000);
    let res = nexus_memory::optimize_prompt_text(&body.text, max_chars, true, &st.dlp)
        .await
        .map_err(|e| match e {
            nexus_memory::MemoryError::Dlp(err) => {
                (StatusCode::FORBIDDEN, format!("DLP blocked prompt: {err}"))
            }
            other => internal(other),
        })?;
    let est_before = res.original_chars.div_ceil(4);
    let est_after = res.optimized_chars.div_ceil(4);
    let est_saved = est_before.saturating_sub(est_after);
    Ok(Json(json!({
        "optimized_text": res.optimized_text,
        "original_chars": res.original_chars,
        "optimized_chars": res.optimized_chars,
        "estimated_tokens_before": est_before,
        "estimated_tokens_after": est_after,
        "estimated_tokens_saved": est_saved,
        "method": res.method.as_str(),
    })))
}

fn internal<E: std::fmt::Display>(e: E) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

// =========================================================
// Proactive Companion Endpoints (Feed, Ideas, Goals, Library, Learnings)
// =========================================================

fn idea_to_json(i: nexus_ledger::CompanionIdea) -> Value {
    let source_refs: Value =
        serde_json::from_str(&i.source_refs_json).unwrap_or_else(|_| json!([]));
    json!({
        "idea_id": i.idea_id,
        "title": i.title,
        "summary": i.summary,
        "category": i.category,
        "icon_key": i.icon_key,
        "action_prompt": i.action_prompt,
        "source_refs": source_refs,
        "confidence": i.confidence,
        "status": i.status,
        "library_item_id": i.library_item_id,
        "thread_id": i.thread_id,
        "goal_id": i.goal_id,
        "space_id": i.space_id,
        "feedback_note": i.feedback_note,
        "snoozed_until": i.snoozed_until,
        "expires_at": i.expires_at,
        "created_at": i.created_at,
        "updated_at": i.updated_at,
    })
}

fn feed_to_json(f: nexus_ledger::FeedItem) -> Value {
    json!({
        "item_id": f.item_id,
        "kind": f.kind,
        "title": f.title,
        "body_md": f.body_md,
        "category": f.category,
        "icon_key": f.icon_key,
        "priority": f.priority,
        "linked_goal_id": f.linked_goal_id,
        "linked_idea_id": f.linked_idea_id,
        "linked_library_id": f.linked_library_id,
        "linked_approval_id": f.linked_approval_id,
        "space_id": f.space_id,
        "read_at": f.read_at,
        "pinned": f.pinned,
        "created_at": f.created_at,
    })
}

fn library_to_json(l: nexus_ledger::LibraryItem, include_content: bool) -> Value {
    let mut obj = json!({
        "item_id": l.item_id,
        "title": l.title,
        "kind": l.kind,
        "category": l.category,
        "summary": l.summary,
        "source": l.source,
        "source_path": l.source_path,
        "status": l.status,
        "goal_id": l.goal_id,
        "idea_id": l.idea_id,
        "thread_id": l.thread_id,
        "space_id": l.space_id,
        "pinned": l.pinned,
        "created_at": l.created_at,
        "updated_at": l.updated_at,
    });
    if include_content && let Some(m) = obj.as_object_mut() {
        m.insert("content_md".into(), Value::String(l.content_md));
        m.insert(
            "last_edited_diff".into(),
            l.last_edited_diff.map(Value::String).unwrap_or(Value::Null),
        );
    }
    obj
}

fn learning_to_json(l: nexus_ledger::CompanionLearning) -> Value {
    json!({
        "learning_id": l.learning_id,
        "kind": l.kind,
        "statement": l.statement,
        "evidence": l.evidence,
        "category": l.category,
        "confidence": l.confidence,
        "weight": l.weight,
        "active": l.active,
        "created_at": l.created_at,
        "updated_at": l.updated_at,
    })
}

async fn companion_overview(
    State(st): State<DaemonState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let main_thread = st
        .ledger
        .get_or_create_main_thread()
        .await
        .map_err(internal)?;
    let unread_feed_count = st.ledger.count_unread_feed().await.unwrap_or(0);
    let feed = st
        .ledger
        .list_feed_items(None, false, 20)
        .await
        .unwrap_or_default();
    let ideas = st
        .ledger
        .list_companion_ideas(None, None, 20)
        .await
        .unwrap_or_default();
    let goals = st.ledger.list_goals(30).await.unwrap_or_default();
    let library = st
        .ledger
        .list_library_items(None, None, None, None, 24)
        .await
        .unwrap_or_default();
    let learnings = st
        .ledger
        .list_learnings(false, 30)
        .await
        .unwrap_or_default();
    let spaces = st.ledger.list_spaces().await.unwrap_or_default();
    let pending_approvals_count = st
        .ledger
        .list_pending_approvals()
        .await
        .map(|a| a.len())
        .unwrap_or(0);
    let last_pulse_at = st
        .ledger
        .list_signal_snapshots()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.collected_at)
        .max();

    let open_ideas_count = ideas
        .iter()
        .filter(|i| i.status == IdeaStatus::Open || i.status == IdeaStatus::Preparing)
        .count();
    let ready_ideas_count = ideas
        .iter()
        .filter(|i| i.status == IdeaStatus::Ready)
        .count();
    let active_goals_count = goals
        .iter()
        .filter(|g| g.status == GoalStatus::Active)
        .count();

    Ok(Json(json!({
        "main_thread_id": main_thread.thread_id,
        "unread_feed_count": unread_feed_count,
        "open_ideas_count": open_ideas_count,
        "ready_ideas_count": ready_ideas_count,
        "pending_approvals_count": pending_approvals_count,
        "active_goals_count": active_goals_count,
        "last_pulse_at": last_pulse_at,
        "signals_configured": crate::companion::signals_configured(),
        "feed": feed.into_iter().map(feed_to_json).collect::<Vec<_>>(),
        "ideas": ideas.into_iter().map(idea_to_json).collect::<Vec<_>>(),
        "goals": goals.into_iter().map(goal_to_json).collect::<Vec<_>>(),
        "library": library.into_iter().map(|l| library_to_json(l, false)).collect::<Vec<_>>(),
        "learnings": learnings.into_iter().map(learning_to_json).collect::<Vec<_>>(),
        "spaces": spaces.into_iter().map(|s| json!({
            "space_id": s.space_id,
            "name": s.name,
            "icon_key": s.icon_key,
            "description": s.description,
            "sort_order": s.sort_order,
        })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize, Default)]
struct PulseReq {
    kind: Option<String>,
    force: Option<bool>,
}

async fn companion_pulse(
    State(st): State<DaemonState>,
    body: Option<Json<PulseReq>>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let req = body.map(|b| b.0).unwrap_or_default();
    let kind = match req.kind.as_deref() {
        Some("morning" | "midday" | "evening" | "manual") => req.kind.as_deref().unwrap(),
        None => "manual",
        Some(other) => {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("invalid pulse kind `{other}`"),
            ));
        }
    };
    let rep = crate::companion::run_companion_pulse(&st, kind, req.force.unwrap_or(true))
        .await
        .map_err(internal)?;
    Ok(Json(serde_json::to_value(rep).map_err(internal)?))
}

#[derive(Deserialize)]
struct IdeasQuery {
    status: Option<String>,
    category: Option<String>,
    limit: Option<i64>,
}

async fn list_ideas(
    State(st): State<DaemonState>,
    Query(q): Query<IdeasQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let status = q
        .status
        .as_deref()
        .and_then(|s| s.to_ascii_uppercase().parse::<IdeaStatus>().ok());
    let limit = q.limit.unwrap_or(30).clamp(1, 100);
    let items = st
        .ledger
        .list_companion_ideas(status, q.category.as_deref(), limit)
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "ideas": items.into_iter().map(idea_to_json).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct ActIdeaReq {
    action: String,
    note: Option<String>,
    snooze_hours: Option<i64>,
}

async fn act_idea(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    Json(body): Json<ActIdeaReq>,
) -> Result<(StatusCode, Json<Value>), (StatusCode, String)> {
    let action = body.action.trim().to_ascii_lowercase();
    if !matches!(
        action.as_str(),
        "prepare" | "accept" | "open_chat" | "snooze" | "dismiss"
    ) {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("unsupported action `{}`", body.action),
        ));
    }
    let out =
        crate::companion::act_on_idea(&st, &id, &action, body.note.as_deref(), body.snooze_hours)
            .await
            .map_err(internal)?;
    let Some(res) = out else {
        return Err((StatusCode::NOT_FOUND, format!("idea `{id}` not found")));
    };
    let code = if action == "prepare" {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok((code, Json(serde_json::to_value(res).map_err(internal)?)))
}

async fn delete_idea(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let deleted = st
        .ledger
        .delete_companion_idea(&id)
        .await
        .map_err(internal)?;
    if !deleted {
        return Err((StatusCode::NOT_FOUND, format!("idea `{id}` not found")));
    }
    crate::companion::emit_companion_event(
        &st,
        None,
        EventType::IdeaUpdated,
        json!({ "idea_id": id, "deleted": true }),
    )
    .await;
    Ok(Json(json!({ "idea_id": id, "deleted": true })))
}

#[derive(Deserialize)]
struct FeedQuery {
    kind: Option<String>,
    unread_only: Option<bool>,
    limit: Option<i64>,
}

async fn list_feed(
    State(st): State<DaemonState>,
    Query(q): Query<FeedQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let kind = q
        .kind
        .as_deref()
        .and_then(|s| s.to_ascii_lowercase().parse::<FeedKind>().ok());
    let limit = q.limit.unwrap_or(40).clamp(1, 100);
    let items = st
        .ledger
        .list_feed_items(kind, q.unread_only.unwrap_or(false), limit)
        .await
        .map_err(internal)?;
    let unread = st.ledger.count_unread_feed().await.unwrap_or(0);
    Ok(Json(json!({
        "unread_count": unread,
        "feed": items.into_iter().map(feed_to_json).collect::<Vec<_>>(),
    })))
}

async fn mark_feed_read(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let ok = st
        .ledger
        .mark_feed_read(&id, now_secs())
        .await
        .map_err(internal)?;
    if !ok {
        return Err((StatusCode::NOT_FOUND, format!("feed item `{id}` not found")));
    }
    crate::companion::emit_companion_event(
        &st,
        None,
        EventType::FeedPublished,
        json!({ "item_id": id, "read": true }),
    )
    .await;
    Ok(Json(json!({ "item_id": id, "read": true })))
}

#[derive(Deserialize)]
struct PinFeedReq {
    pinned: bool,
}

async fn pin_feed(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    Json(body): Json<PinFeedReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let ok = st
        .ledger
        .set_feed_pinned(&id, body.pinned)
        .await
        .map_err(internal)?;
    if !ok {
        return Err((StatusCode::NOT_FOUND, format!("feed item `{id}` not found")));
    }
    crate::companion::emit_companion_event(
        &st,
        None,
        EventType::FeedPublished,
        json!({ "item_id": id, "pinned": body.pinned }),
    )
    .await;
    Ok(Json(json!({ "item_id": id, "pinned": body.pinned })))
}

#[derive(Deserialize)]
struct LibraryQuery {
    kind: Option<String>,
    category: Option<String>,
    source: Option<String>,
    q: Option<String>,
    limit: Option<i64>,
}

async fn list_library(
    State(st): State<DaemonState>,
    Query(q): Query<LibraryQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let kind = q
        .kind
        .as_deref()
        .and_then(|s| s.to_ascii_lowercase().parse::<LibraryKind>().ok());
    let limit = q.limit.unwrap_or(50).clamp(1, 100);
    let items = st
        .ledger
        .list_library_items(
            kind,
            q.category.as_deref(),
            q.source.as_deref(),
            q.q.as_deref(),
            limit,
        )
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "items": items.into_iter().map(|l| library_to_json(l, false)).collect::<Vec<_>>(),
    })))
}

async fn get_library(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(item) = st.ledger.get_library_item(&id).await.map_err(internal)? else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("library item `{id}` not found"),
        ));
    };
    Ok(Json(json!({ "item": library_to_json(item, true) })))
}

#[derive(Deserialize)]
struct CreateLibraryReq {
    title: String,
    kind: Option<LibraryKind>,
    category: Option<String>,
    content_md: String,
    summary: Option<String>,
    status: Option<LibraryStatus>,
    goal_id: Option<String>,
    idea_id: Option<String>,
    thread_id: Option<String>,
    space_id: Option<String>,
}

async fn create_library(
    State(st): State<DaemonState>,
    Json(body): Json<CreateLibraryReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let title = body.title.trim();
    if title.is_empty() || body.content_md.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "title and content_md are required".into(),
        ));
    }
    let safe_content = st
        .dlp
        .redact(&body.content_md)
        .map_err(|e| (StatusCode::FORBIDDEN, format!("DLP blocked content: {e}")))?
        .text;
    let safe_title = st
        .dlp
        .redact(title)
        .map_err(|e| (StatusCode::FORBIDDEN, format!("DLP blocked title: {e}")))?
        .text;
    let summary = body
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| prune_output(s, 180))
        .unwrap_or_else(|| prune_output(safe_content.trim(), 180));
    let lid = new_id("lib");
    let hash = content_hash(safe_content.as_bytes());
    st.ledger
        .create_library_item(&NewLibraryItem {
            item_id: &lid,
            title: &safe_title,
            kind: body.kind.unwrap_or(LibraryKind::Note),
            category: body.category.as_deref().unwrap_or("ops"),
            content_md: &safe_content,
            summary: &summary,
            source: "companion",
            source_path: None,
            source_hash: Some(&hash),
            status: body.status.unwrap_or(LibraryStatus::Ready),
            goal_id: body.goal_id.as_deref(),
            idea_id: body.idea_id.as_deref(),
            thread_id: body.thread_id.as_deref(),
            space_id: body.space_id.as_deref(),
        })
        .await
        .map_err(internal)?;
    crate::companion::emit_companion_event(
        &st,
        None,
        EventType::LibraryUpdated,
        json!({ "item_id": lid }),
    )
    .await;
    Ok(Json(json!({ "item_id": lid })))
}

#[derive(Deserialize)]
struct PatchLibraryReq {
    title: Option<String>,
    content_md: Option<String>,
    status: Option<LibraryStatus>,
    category: Option<String>,
    pinned: Option<bool>,
}

async fn patch_library(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    Json(body): Json<PatchLibraryReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(existing) = st.ledger.get_library_item(&id).await.map_err(internal)? else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("library item `{id}` not found"),
        ));
    };
    let safe_title = match body.title.as_deref() {
        Some(t) => Some(
            st.dlp
                .redact(t.trim())
                .map_err(|e| (StatusCode::FORBIDDEN, format!("DLP blocked title: {e}")))?
                .text,
        ),
        None => None,
    };
    let (safe_content, new_summary, edit_diff) = match body.content_md.as_deref() {
        Some(c) => {
            let red = st
                .dlp
                .redact(c)
                .map_err(|e| (StatusCode::FORBIDDEN, format!("DLP blocked content: {e}")))?
                .text;
            let diff = crate::companion::compute_short_edit_diff(&existing.content_md, &red);
            let sum = prune_output(red.trim(), 180);
            (
                Some(red),
                Some(sum),
                if diff.is_empty() { None } else { Some(diff) },
            )
        }
        None => (None, None, None),
    };

    let ok = st
        .ledger
        .update_library_item(
            &id,
            safe_title.as_deref(),
            safe_content.as_deref(),
            new_summary.as_deref(),
            body.status,
            body.category.as_deref(),
            body.pinned,
            edit_diff.as_deref(),
        )
        .await
        .map_err(internal)?;
    if ok {
        crate::companion::emit_companion_event(
            &st,
            None,
            EventType::LibraryUpdated,
            json!({ "item_id": id }),
        )
        .await;
    }
    Ok(Json(json!({ "item_id": id, "updated": ok })))
}

async fn delete_library(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let ok = st.ledger.delete_library_item(&id).await.map_err(internal)?;
    if !ok {
        return Err((
            StatusCode::NOT_FOUND,
            format!("library item `{id}` not found"),
        ));
    }
    crate::companion::emit_companion_event(
        &st,
        None,
        EventType::LibraryUpdated,
        json!({ "item_id": id, "deleted": true }),
    )
    .await;
    Ok(Json(json!({ "item_id": id, "deleted": true })))
}

async fn list_learnings(
    State(st): State<DaemonState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let items = st
        .ledger
        .list_learnings(false, 60)
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "learnings": items.into_iter().map(learning_to_json).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct CreateLearningReq {
    kind: Option<LearningKind>,
    statement: String,
    evidence: Option<String>,
    category: Option<String>,
    confidence: Option<f64>,
}

async fn create_learning(
    State(st): State<DaemonState>,
    Json(body): Json<CreateLearningReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let stmt = body.statement.trim();
    if stmt.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "statement is required".into()));
    }
    let safe_stmt = st
        .dlp
        .redact(stmt)
        .map_err(|e| (StatusCode::FORBIDDEN, format!("DLP blocked statement: {e}")))?
        .text;
    let safe_ev = body
        .evidence
        .as_deref()
        .and_then(|e| st.dlp.redact(e).ok().map(|r| r.text))
        .unwrap_or_default();
    let lid = new_id("lrn");
    let created_id = st
        .ledger
        .create_learning(&NewCompanionLearning {
            learning_id: &lid,
            kind: body.kind.unwrap_or(LearningKind::Preference),
            statement: &safe_stmt,
            evidence: &safe_ev,
            category: body.category.as_deref().unwrap_or("general"),
            confidence: body.confidence.unwrap_or(0.85),
            weight: 1.2,
        })
        .await
        .map_err(internal)?;
    crate::companion::emit_companion_event(
        &st,
        None,
        EventType::LearningUpdated,
        json!({ "learning_id": created_id }),
    )
    .await;
    Ok(Json(json!({ "learning_id": created_id })))
}

#[derive(Deserialize)]
struct PatchLearningReq {
    statement: Option<String>,
    active: Option<bool>,
    category: Option<String>,
    weight: Option<f64>,
}

async fn patch_learning(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    Json(body): Json<PatchLearningReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let safe_stmt = match body.statement.as_deref() {
        Some(s) => Some(
            st.dlp
                .redact(s.trim())
                .map_err(|e| (StatusCode::FORBIDDEN, format!("DLP blocked statement: {e}")))?
                .text,
        ),
        None => None,
    };
    let ok = st
        .ledger
        .update_learning(
            &id,
            safe_stmt.as_deref(),
            body.active,
            body.category.as_deref(),
            body.weight,
        )
        .await
        .map_err(internal)?;
    if !ok {
        return Err((StatusCode::NOT_FOUND, format!("learning `{id}` not found")));
    }
    crate::companion::emit_companion_event(
        &st,
        None,
        EventType::LearningUpdated,
        json!({ "learning_id": id }),
    )
    .await;
    Ok(Json(json!({ "learning_id": id, "updated": true })))
}

async fn delete_learning(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let ok = st.ledger.delete_learning(&id).await.map_err(internal)?;
    if !ok {
        return Err((StatusCode::NOT_FOUND, format!("learning `{id}` not found")));
    }
    crate::companion::emit_companion_event(
        &st,
        None,
        EventType::LearningUpdated,
        json!({ "learning_id": id, "deleted": true }),
    )
    .await;
    Ok(Json(json!({ "learning_id": id, "deleted": true })))
}

async fn check_goal_now(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let ok = st
        .ledger
        .update_goal_progress(&id, None, None, None, None, Some(now_secs()))
        .await
        .map_err(internal)?;
    if !ok {
        return Err((StatusCode::NOT_FOUND, format!("goal `{id}` not found")));
    }
    let st_c = st.clone();
    tokio::spawn(async move {
        crate::agent::dispatch_due_goals(&st_c).await;
    });
    Ok(Json(json!({ "goal_id": id, "scheduled": true })))
}

#[derive(Deserialize)]
struct PlanGoalReq {
    category: Option<String>,
    prompt: String,
}

async fn plan_goal(
    State(st): State<DaemonState>,
    Json(body): Json<PlanGoalReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if body.prompt.trim().is_empty() {
        return Err((StatusCode::BAD_REQUEST, "prompt is required".into()));
    }
    let gid = crate::companion::plan_goal_from_prompt(
        &st,
        body.category.as_deref().unwrap_or("general"),
        &body.prompt,
    )
    .await
    .map_err(internal)?;
    Ok(Json(json!({ "goal_id": gid, "status": "ACTIVE" })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_url_keeps_token_in_fragment_and_refuses_odd_tokens() {
        let addr: SocketAddr = "127.0.0.1:4747".parse().unwrap();
        assert_eq!(
            sign_in_url(addr, "ab-12_").as_deref(),
            Some("http://127.0.0.1:4747/#token=ab-12_")
        );
        assert_eq!(sign_in_url(addr, "a&b"), None);
        assert_eq!(sign_in_url(addr, ""), None);
        let v6: SocketAddr = "[::1]:4747".parse().unwrap();
        assert_eq!(
            sign_in_url(v6, "ab").as_deref(),
            Some("http://[::1]:4747/#token=ab")
        );
    }
}
