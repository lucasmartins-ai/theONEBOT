//! User-defined bots for the dashboard "Bots" area (`/api/v1/bots`).
//!
//! A bot is a named persona with a look, a routing role (which CLI/model chain
//! answers it), a tool/skill wishlist and an optional schedule. The list lives
//! as one JSON document in `ui_preferences` under [`BOTS_PROFILE_KEY`], so no
//! migration is needed. A bot's schedule is a real `CronKind::Agent` row with
//! the stable id `bot_<bot id>`: the cron watchdog runs it like any other agent
//! cron. Deleting a bot disables that row (the ledger has no cron delete).

use std::sync::LazyLock;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use nexus_ledger::{Ledger, UpsertCronJob};
use nexus_orchestrator::Schedule;
use nexus_protocol::{lang::pick, tr};
use nexus_protocol::{CronKind, Sensitivity, new_id};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::state::{DaemonState, now_secs};

pub const BOTS_PROFILE_KEY: &str = "bots:v1";
pub const MAX_BOTS_BODY_BYTES: usize = 64 * 1024;
const MAX_BOTS: usize = 64;
const MAX_NAME: usize = 60;
const MAX_PERSONA: usize = 8_000;
const MAX_TASK: usize = 4_000;
const MAX_TOOLS: usize = 24;
const MAX_TOOL_LEN: usize = 64;
const MAX_SCHEDULE: usize = 80;
const CRON_TZ: &str = "local";
/// Placeholder for a bot with no schedule: its cron row exists (disabled) only so
/// "run now" can go through the watchdog and land in the cron/task history.
const MANUAL_SCHEDULE: &str = "every 24h";

/// Serializes read-modify-write of the bots document.
static BOTS_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

type HttpResult<T = Json<Value>> = Result<T, (StatusCode, String)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotKind {
    Assistant,
    Researcher,
    Coder,
    Writer,
    Monitor,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotLook {
    Ring,
    /// The crew archetypes (dashboard/src/mascot/crew.ts).
    Pip,
    Sage,
    Grak,
    Wren,
    Rook,
    Nib,
    /// Legacy looks, kept so saved bots still load; the dashboard draws them as an archetype.
    Orb,
    Pixel,
    Bloom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bot {
    pub id: String,
    pub name: String,
    pub kind: BotKind,
    pub look: BotLook,
    /// Accent hue, 0..=359.
    pub hue: u16,
    pub persona: String,
    pub task_prompt: String,
    /// Routing role (`routing.roles` key) the run is sent to.
    pub role: String,
    pub tools: Vec<String>,
    pub schedule: Option<String>,
    pub schedule_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Deserialize)]
pub struct BotInput {
    name: String,
    kind: BotKind,
    look: BotLook,
    #[serde(default)]
    hue: u16,
    #[serde(default)]
    persona: String,
    #[serde(default)]
    task_prompt: String,
    role: String,
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    schedule: Option<String>,
    #[serde(default)]
    schedule_enabled: bool,
}

fn bad(msg: impl Into<String>) -> (StatusCode, String) {
    (StatusCode::UNPROCESSABLE_ENTITY, msg.into())
}

fn internal<E: std::fmt::Display>(e: E) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

fn cron_id_for(bot_id: &str) -> String {
    format!("bot_{bot_id}")
}

/// Validated, trimmed fields of a create/update request.
struct CleanInput {
    name: String,
    kind: BotKind,
    look: BotLook,
    hue: u16,
    persona: String,
    task_prompt: String,
    role: String,
    tools: Vec<String>,
    schedule: Option<String>,
    schedule_enabled: bool,
}

fn clean_input(input: BotInput, roles: &[String]) -> Result<CleanInput, (StatusCode, String)> {
    let name = input.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(bad(tr!("the name needs 1 to {MAX_NAME} characters", "nome precisa ter de 1 a {MAX_NAME} caracteres")));
    }
    if input.hue > 359 {
        return Err(bad(pick("hue outside 0..359", "hue fora de 0..359")));
    }
    let persona = input.persona.trim().to_owned();
    if persona.chars().count() > MAX_PERSONA {
        return Err(bad(tr!("the persona is over {MAX_PERSONA} characters", "persona passa de {MAX_PERSONA} caracteres")));
    }
    let task_prompt = input.task_prompt.trim().to_owned();
    if task_prompt.chars().count() > MAX_TASK {
        return Err(bad(tr!("the task is over {MAX_TASK} characters", "tarefa passa de {MAX_TASK} caracteres")));
    }
    let role = input.role.trim().to_owned();
    if !roles.iter().any(|r| r == &role) {
        return Err(bad(tr!("unknown routing role: `{role}`", "papel de roteamento desconhecido: `{role}`")));
    }
    let mut tools: Vec<String> = Vec::new();
    for t in input.tools {
        let t = t.trim();
        if t.is_empty() {
            continue;
        }
        if t.chars().count() > MAX_TOOL_LEN || t.chars().any(char::is_control) {
            return Err(bad(pick("invalid tool name", "nome de ferramenta inválido")));
        }
        if !tools.iter().any(|x| x == t) {
            tools.push(t.to_owned());
        }
    }
    if tools.len() > MAX_TOOLS {
        return Err(bad(tr!("at most {MAX_TOOLS} tools", "no máximo {MAX_TOOLS} ferramentas")));
    }
    let schedule = input
        .schedule
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    if let Some(s) = &schedule {
        if s.len() > MAX_SCHEDULE {
            return Err(bad(pick("the schedule is too long", "agenda longa demais")));
        }
        Schedule::parse(s)
            .and_then(|p| p.next_after(now_secs(), CRON_TZ))
            .map_err(|e| bad(tr!("invalid schedule: {e}", "agenda inválida: {e}")))?;
    }
    let schedule_enabled = input.schedule_enabled && schedule.is_some();
    if schedule_enabled && task_prompt.is_empty() {
        return Err(bad(pick("a scheduled bot needs a task", "um bot agendado precisa de uma tarefa")));
    }
    Ok(CleanInput {
        name,
        kind: input.kind,
        look: input.look,
        hue: input.hue,
        persona,
        task_prompt,
        role,
        tools,
        schedule,
        schedule_enabled,
    })
}

/// The prompt an agent cron run receives. `run_agent_job` fixes the system
/// prompt, so the persona travels in the user message.
pub fn compose_prompt(bot: &Bot) -> String {
    let mut out = format!("You are the bot \"{}\".", bot.name);
    if !bot.persona.is_empty() {
        out.push_str("\n\nPersona and instructions:\n");
        out.push_str(&bot.persona);
    }
    if !bot.tools.is_empty() {
        out.push_str("\n\nPreferred tools and skills:");
        out.push_str(&bot.tools.join(", "));
    }
    out.push_str("\n\nTask:\n");
    if bot.task_prompt.is_empty() {
        out.push_str("Introduce yourself in one sentence and say what you can do.");
    } else {
        out.push_str(&bot.task_prompt);
    }
    out
}

fn role_names(st: &DaemonState) -> Vec<String> {
    let mut roles: Vec<String> = st.router.config().routing.roles.keys().cloned().collect();
    roles.sort();
    roles
}

async fn load(ledger: &Ledger) -> HttpResult<Vec<Bot>> {
    match ledger
        .get_ui_preferences(BOTS_PROFILE_KEY)
        .await
        .map_err(internal)?
    {
        Some((raw, _)) => serde_json::from_str(&raw).map_err(internal),
        None => Ok(Vec::new()),
    }
}

async fn save(ledger: &Ledger, bots: &[Bot]) -> HttpResult<()> {
    let raw = serde_json::to_string(bots).map_err(internal)?;
    ledger
        .upsert_ui_preferences(BOTS_PROFILE_KEY, &raw, now_secs())
        .await
        .map_err(internal)
}

/// Mirrors a bot onto its `bot_<id>` agent cron row.
async fn sync_cron(ledger: &Ledger, bot: &Bot) -> HttpResult<()> {
    let cron_id = cron_id_for(&bot.id);
    let schedule = bot.schedule.as_deref().unwrap_or(MANUAL_SCHEDULE);
    let next_run_at = Schedule::parse(schedule)
        .and_then(|p| p.next_after(now_secs(), CRON_TZ))
        .map_err(|e| bad(tr!("invalid schedule: {e}", "agenda inválida: {e}")))?;
    let name = format!("bot · {}", bot.name);
    let prompt = compose_prompt(bot);
    ledger
        .upsert_cron_job(&UpsertCronJob {
            cron_id: &cron_id,
            name: &name,
            kind: CronKind::Agent,
            schedule_expr: schedule,
            timezone: CRON_TZ,
            project_id: None,
            role_profile: &bot.role,
            prompt_template: &prompt,
            script_path: None,
            working_dir: None,
            sensitivity: Sensitivity::Standard,
            missed_policy: "skip_missed",
            next_run_at,
            enabled: bot.schedule_enabled && bot.schedule.is_some(),
        })
        .await
        .map_err(internal)
}

/// Whether a cron row already carries this bot's current configuration.
fn cron_matches(row: &nexus_ledger::CronJob, bot: &Bot) -> bool {
    row.prompt_template == compose_prompt(bot)
        && row.role_profile == bot.role
        && row.schedule_expr == bot.schedule.as_deref().unwrap_or(MANUAL_SCHEDULE)
        && row.enabled == (bot.schedule_enabled && bot.schedule.is_some())
        && row.name == format!("bot · {}", bot.name)
}

fn bot_json(bot: &Bot) -> Value {
    let mut v = serde_json::to_value(bot).unwrap_or(Value::Null);
    if let Value::Object(map) = &mut v {
        map.insert("cron_id".into(), json!(cron_id_for(&bot.id)));
    }
    v
}

pub async fn http_list(State(st): State<DaemonState>) -> HttpResult {
    let bots = load(&st.ledger).await?;
    Ok(Json(json!({
        "bots": bots.iter().map(bot_json).collect::<Vec<_>>(),
        "roles": role_names(&st),
    })))
}

pub async fn http_create(
    State(st): State<DaemonState>,
    Json(input): Json<BotInput>,
) -> HttpResult<(StatusCode, Json<Value>)> {
    let c = clean_input(input, &role_names(&st))?;
    let _guard = BOTS_LOCK.lock().await;
    let mut bots = load(&st.ledger).await?;
    if bots.len() >= MAX_BOTS {
        return Err(bad(tr!("limit of {MAX_BOTS} bots", "limite de {MAX_BOTS} bots")));
    }
    let now = now_secs();
    let bot = Bot {
        id: new_id("bot"),
        name: c.name,
        kind: c.kind,
        look: c.look,
        hue: c.hue,
        persona: c.persona,
        task_prompt: c.task_prompt,
        role: c.role,
        tools: c.tools,
        schedule: c.schedule,
        schedule_enabled: c.schedule_enabled,
        created_at: now,
        updated_at: now,
    };
    // Save first: a failed cron sync then leaves a listed bot without a schedule
    // (fixed by the next save or run), never a cron row for a bot that does not exist.
    bots.push(bot.clone());
    save(&st.ledger, &bots).await?;
    sync_cron(&st.ledger, &bot).await?;
    Ok((StatusCode::CREATED, Json(json!({ "bot": bot_json(&bot) }))))
}

pub async fn http_update(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
    Json(input): Json<BotInput>,
) -> HttpResult {
    let c = clean_input(input, &role_names(&st))?;
    let _guard = BOTS_LOCK.lock().await;
    let mut bots = load(&st.ledger).await?;
    let Some(bot) = bots.iter_mut().find(|b| b.id == id) else {
        return Err((StatusCode::NOT_FOUND, tr!("bot `{id}` does not exist", "bot `{id}` não existe")));
    };
    bot.name = c.name;
    bot.kind = c.kind;
    bot.look = c.look;
    bot.hue = c.hue;
    bot.persona = c.persona;
    bot.task_prompt = c.task_prompt;
    bot.role = c.role;
    bot.tools = c.tools;
    bot.schedule = c.schedule;
    bot.schedule_enabled = c.schedule_enabled;
    bot.updated_at = now_secs();
    let bot = bot.clone();
    save(&st.ledger, &bots).await?;
    sync_cron(&st.ledger, &bot).await?;
    Ok(Json(json!({ "bot": bot_json(&bot) })))
}

pub async fn http_delete(State(st): State<DaemonState>, Path(id): Path<String>) -> HttpResult {
    let _guard = BOTS_LOCK.lock().await;
    let mut bots = load(&st.ledger).await?;
    let before = bots.len();
    bots.retain(|b| b.id != id);
    if bots.len() == before {
        return Err((StatusCode::NOT_FOUND, tr!("bot `{id}` does not exist", "bot `{id}` não existe")));
    }
    // Disable first: a failed save then leaves the bot listed with no live schedule,
    // never a deleted bot whose cron keeps firing.
    st.ledger
        .set_cron_enabled(&cron_id_for(&id), false)
        .await
        .map_err(internal)?;
    save(&st.ledger, &bots).await?;
    Ok(Json(json!({ "deleted": id })))
}

/// Starts one detached run through the cron watchdog (same path as a scheduled run).
pub async fn http_run(
    State(st): State<DaemonState>,
    Path(id): Path<String>,
) -> HttpResult<(StatusCode, Json<Value>)> {
    // Held to the end: a delete racing this run cannot be undone by the sync below.
    let _guard = BOTS_LOCK.lock().await;
    let bot = load(&st.ledger)
        .await?
        .into_iter()
        .find(|b| b.id == id)
        .ok_or_else(|| (StatusCode::NOT_FOUND, tr!("bot `{id}` does not exist", "bot `{id}` não existe")))?;
    let cron_id = cron_id_for(&bot.id);
    // Create/update keep the row in sync; rewrite it only when it is missing or stale
    // (a sync that failed after a save), so a run that fails (e.g. 409 already
    // running) never moves the schedule's next_run_at for nothing.
    let in_sync = st
        .ledger
        .get_cron_job(&cron_id)
        .await
        .map_err(internal)?
        .is_some_and(|row| cron_matches(&row, &bot));
    if !in_sync {
        sync_cron(&st.ledger, &bot).await?;
    }
    st.watchdog
        .spawn_now(&cron_id, now_secs())
        .await
        .map_err(|e| match e {
            nexus_orchestrator::OrchestratorError::CronAlreadyRunning(_) => {
                (StatusCode::CONFLICT, pick("this bot is already running", "esse bot já está rodando").to_owned())
            }
            other => internal(other),
        })?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": cron_id }))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_round_trip_including_legacy() {
        for (look, name) in [
            (BotLook::Sage, "sage"),
            (BotLook::Nib, "nib"),
            (BotLook::Ring, "ring"),
            (BotLook::Bloom, "bloom"),
        ] {
            assert_eq!(serde_json::to_value(look).unwrap(), json!(name));
            assert_eq!(serde_json::from_value::<BotLook>(json!(name)).unwrap(), look);
        }
    }

    fn bot(id: &str, schedule: Option<&str>, enabled: bool) -> Bot {
        Bot {
            id: id.into(),
            name: "Ana".into(),
            kind: BotKind::Writer,
            look: BotLook::Bloom,
            hue: 10,
            persona: "Escreve curto.".into(),
            task_prompt: "Rascunhe o post.".into(),
            role: "chat".into(),
            tools: vec!["proofread".into()],
            schedule: schedule.map(str::to_owned),
            schedule_enabled: enabled,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[tokio::test]
    async fn bots_round_trip_and_mirror_onto_agent_crons() {
        let tmp = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        assert!(load(&ledger).await.unwrap().is_empty());

        let scheduled = bot("bot_a", Some("every day at 9am"), true);
        let manual = bot("bot_b", None, false);
        for b in [&scheduled, &manual] {
            sync_cron(&ledger, b).await.unwrap();
        }
        save(&ledger, &[scheduled.clone(), manual.clone()]).await.unwrap();
        assert_eq!(load(&ledger).await.unwrap(), vec![scheduled.clone(), manual.clone()]);

        let a = ledger.get_cron_job("bot_bot_a").await.unwrap().unwrap();
        assert_eq!(a.kind, CronKind::Agent);
        assert!(a.enabled);
        assert_eq!(a.role_profile, "chat");
        assert!(a.prompt_template.contains("Rascunhe o post."));
        let b = ledger.get_cron_job("bot_bot_b").await.unwrap().unwrap();
        assert!(!b.enabled, "a manual bot's cron row must never fire on its own");
        assert_eq!(b.schedule_expr, MANUAL_SCHEDULE);

        // Run-now rewrites a row only when it no longer matches the saved bot.
        assert!(cron_matches(&a, &scheduled) && cron_matches(&b, &manual));
        let mut edited = scheduled.clone();
        edited.task_prompt = "Outra tarefa.".into();
        assert!(!cron_matches(&a, &edited));
    }

    fn input() -> BotInput {
        BotInput {
            name: "  Pesquisador  ".into(),
            kind: BotKind::Researcher,
            look: BotLook::Orb,
            hue: 200,
            persona: "Curioso e direto.".into(),
            task_prompt: String::new(),
            role: "chat".into(),
            tools: vec!["web".into(), " web ".into(), "".into(), "crawler".into()],
            schedule: Some("  ".into()),
            schedule_enabled: true,
        }
    }

    #[test]
    fn clean_input_trims_dedupes_and_drops_empty_schedule() {
        let c = clean_input(input(), &["chat".into()]).unwrap();
        assert_eq!(c.name, "Pesquisador");
        assert_eq!(c.tools, vec!["web", "crawler"]);
        assert_eq!(c.schedule, None);
        assert!(!c.schedule_enabled, "no schedule means nothing to enable");
    }

    #[test]
    fn clean_input_rejects_unknown_role_and_bad_schedule() {
        assert!(clean_input(input(), &["code".into()]).is_err());
        let mut i = input();
        i.schedule = Some("whenever".into());
        assert!(clean_input(i, &["chat".into()]).is_err());
    }

    #[test]
    fn enabled_schedule_needs_a_task() {
        let mut i = input();
        i.schedule = Some("every day at 9am".into());
        assert!(clean_input(i, &["chat".into()]).is_err());
        let mut i = input();
        i.schedule = Some("every day at 9am".into());
        i.task_prompt = "Resuma as notícias.".into();
        let c = clean_input(i, &["chat".into()]).unwrap();
        assert!(c.schedule_enabled);
    }

    #[test]
    fn prompt_carries_persona_tools_and_task() {
        let bot = bot("bot_1", None, false);
        let p = compose_prompt(&bot);
        assert!(p.contains("\"Ana\""));
        assert!(p.contains("Escreve curto."));
        assert!(p.contains("proofread"));
        assert!(p.ends_with("Rascunhe o post."));
    }
}
