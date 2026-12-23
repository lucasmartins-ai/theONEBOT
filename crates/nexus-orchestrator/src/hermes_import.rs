//! Importer for Hermes `~/.hermes/cron/jobs.json` supporting both
//! deterministic 0-token script jobs (`no_agent: true`) and agent jobs
//! (migrated off paid APIs onto subscription role `automation`).

use std::fs;
use std::path::{Path, PathBuf};

use nexus_ledger::{Ledger, UpsertCronJob};
use nexus_protocol::{CronKind, Sensitivity};
use serde::Deserialize;

use crate::schedule::Schedule;
use crate::{OrchestratorError, Result};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HermesImportReport {
    pub total: usize,
    pub imported_scripts: usize,
    pub imported_agents: usize,
    pub skipped: usize,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum JobsFile {
    Wrapped { jobs: Vec<HermesJob> },
    List(Vec<HermesJob>),
}

#[derive(Debug, Deserialize)]
struct HermesSchedule {
    expr: Option<String>,
    display: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HermesJob {
    id: Option<String>,
    name: Option<String>,
    prompt: Option<String>,
    script: Option<String>,
    #[serde(default)]
    no_agent: bool,
    schedule: Option<HermesSchedule>,
    schedule_display: Option<String>,
    #[serde(default = "default_enabled")]
    enabled: bool,
    timezone: Option<String>,
}

fn default_enabled() -> bool {
    true
}

/// Imports Hermes cron jobs from `jobs_json_path` into `ledger`.
/// Agent jobs are assigned `role_profile = "automation"` (subscription-first,
/// $0 API); script jobs keep `kind = script` and resolve relative script names
/// under `<hermes_root>/scripts/`.
pub async fn import_hermes_crons(
    ledger: &Ledger,
    jobs_json_path: &Path,
    now: i64,
) -> Result<HermesImportReport> {
    let raw = fs::read_to_string(jobs_json_path)?;
    let parsed: JobsFile = serde_json::from_str(&raw)?;
    let jobs = match parsed {
        JobsFile::Wrapped { jobs } => jobs,
        JobsFile::List(jobs) => jobs,
    };

    // Derive `<hermes_root>/scripts` from `~/.hermes/cron/jobs.json`.
    let scripts_dir = jobs_json_path
        .parent()
        .and_then(Path::parent)
        .map(|root| root.join("scripts"));

    let mut report = HermesImportReport {
        total: jobs.len(),
        ..HermesImportReport::default()
    };

    for (idx, job) in jobs.into_iter().enumerate() {
        let name = job
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("hermes-job-{idx}"));

        let expr = job
            .schedule
            .as_ref()
            .and_then(|s| s.expr.as_deref().or(s.display.as_deref()))
            .or(job.schedule_display.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let Some(expr) = expr else {
            report.skipped += 1;
            continue;
        };
        let tz = job.timezone.as_deref().unwrap_or("local");
        let Ok(sched) = Schedule::parse(expr) else {
            tracing::warn!(job = %name, expr, "skipping Hermes cron with unsupported schedule");
            report.skipped += 1;
            continue;
        };
        let Ok(next_run_at) = sched.next_after(now, tz) else {
            report.skipped += 1;
            continue;
        };

        let cron_id = job
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|id| format!("hermes_{id}"))
            .unwrap_or_else(|| format!("hermes_{}", slugify(&name)));

        let is_script = job.no_agent && job.script.as_deref().is_some_and(|s| !s.trim().is_empty());
        let (kind, role_profile, script_path, prompt_template) = if is_script {
            let raw_script = job.script.as_deref().unwrap_or("").trim();
            let resolved = resolve_script_path(raw_script, scripts_dir.as_deref());
            report.imported_scripts += 1;
            (
                CronKind::Script,
                "script",
                Some(resolved.to_string_lossy().into_owned()),
                job.prompt.unwrap_or_default(),
            )
        } else {
            let prompt = job.prompt.unwrap_or_default();
            if prompt.trim().is_empty() {
                report.skipped += 1;
                continue;
            }
            report.imported_agents += 1;
            (CronKind::Agent, "automation", None, prompt)
        };

        ledger
            .upsert_cron_job(&UpsertCronJob {
                cron_id: &cron_id,
                name: &name,
                kind,
                schedule_expr: expr,
                timezone: tz,
                project_id: None,
                role_profile,
                prompt_template: &prompt_template,
                script_path: script_path.as_deref(),
                working_dir: None,
                sensitivity: Sensitivity::Standard,
                missed_policy: "skip_missed",
                next_run_at,
                enabled: job.enabled,
            })
            .await
            .map_err(OrchestratorError::Ledger)?;
    }

    Ok(report)
}

fn resolve_script_path(raw: &str, scripts_dir: Option<&Path>) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(dir) = scripts_dir {
        dir.join(p)
    } else {
        p.to_path_buf()
    }
}

fn slugify(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn imports_both_script_and_agent_hermes_jobs() {
        let tmp = tempfile::tempdir().unwrap();
        let cron_dir = tmp.path().join("cron");
        fs::create_dir_all(&cron_dir).unwrap();
        let jobs_json = cron_dir.join("jobs.json");
        fs::write(
            &jobs_json,
            r#"{
              "jobs": [
                {
                  "id": "j1",
                  "name": "morning-briefing",
                  "no_agent": true,
                  "script": "morning.sh",
                  "schedule": {"expr": "30 7 * * *"},
                  "enabled": true
                },
                {
                  "id": "j2",
                  "name": "weekly-review",
                  "no_agent": false,
                  "prompt": "Review the week and summarize wins.",
                  "schedule_display": "every 360m",
                  "enabled": true
                }
              ]
            }"#,
        )
        .unwrap();

        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let rep = import_hermes_crons(&ledger, &jobs_json, 1_700_000_000)
            .await
            .unwrap();
        assert_eq!(rep.total, 2);
        assert_eq!(rep.imported_scripts, 1);
        assert_eq!(rep.imported_agents, 1);
        assert_eq!(rep.skipped, 0);

        let j1 = ledger.get_cron_job("hermes_j1").await.unwrap().unwrap();
        assert_eq!(j1.kind, CronKind::Script);
        assert!(Path::new(&j1.script_path.unwrap()).ends_with("scripts/morning.sh"));

        let j2 = ledger.get_cron_job("hermes_j2").await.unwrap().unwrap();
        assert_eq!(j2.kind, CronKind::Agent);
        assert_eq!(j2.role_profile, "automation");
    }
}
