use crate::{
    artifacts::{self, Screenshot},
    scenario::{self, JobState, JobStatus, Jobs, Scenario, Step, StepResult},
};
use futures_util::future::join_all;
use runtime_core::{Lease, Project, Registry};
use runtime_protocol::{Command, ErrorCode, Role, RuntimeError, RuntimeInfo, unix_ms, valid_id};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::{sync::watch, time::timeout};

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    version: u16,
    #[serde(default)]
    reset_before: bool,
    #[serde(default)]
    reset_after: bool,
    #[serde(default)]
    capture_on_failure: bool,
    rounds: Vec<BTreeMap<String, Step>>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
pub struct GroupReport {
    pub version: u16,
    pub job: JobStatus,
    pub participants: BTreeMap<String, RuntimeInfo>,
    pub finished_at_ms: u64,
    pub rounds: Vec<BTreeMap<String, StepResult>>,
    pub failure_screenshots: BTreeMap<String, Screenshot>,
    pub cleanup_errors: Vec<CleanupError>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
pub struct CleanupError {
    pub participant: String,
    pub operation: String,
    pub error: RuntimeError,
}

pub fn start(
    jobs: &Jobs,
    registry: &Registry,
    project_id: &str,
    scenario_id: &str,
    participants: BTreeMap<String, String>,
) -> Result<JobStatus, RuntimeError> {
    let project = registry.project(project_id)?;
    if !project.multiplayer {
        return Err(RuntimeError::new(
            ErrorCode::AccessDenied,
            "project must explicitly enable multiplayer testing",
        ));
    }
    let unique = participants.values().collect::<BTreeSet<_>>();
    if !(2..=4).contains(&participants.len())
        || unique.len() != participants.len()
        || participants
            .iter()
            .any(|(label, id)| !valid_id(label) || !valid_id(id))
    {
        return Err(invalid(
            "provide 2–4 unique participants with valid labels and runtime IDs",
        ));
    }
    let plan: Plan = artifacts::load_scenario(&project, scenario_id)?;
    if plan.version != 1
        || !(1..=12).contains(&plan.rounds.len())
        || plan.rounds.iter().any(|round| {
            round.is_empty() || round.keys().any(|label| !participants.contains_key(label))
        })
    {
        return Err(invalid(
            "a multiplayer plan requires version 1, 1–12 nonempty rounds, and only declared participant labels",
        ));
    }
    let mut leases = BTreeMap::new();
    for (label, id) in &participants {
        let lease = registry.lease(id)?;
        if lease.info().project_id != project_id
            || !matches!(
                lease.info().role,
                Role::Client | Role::Server | Role::TestPlayer
            )
        {
            return Err(RuntimeError::new(
                ErrorCode::AccessDenied,
                "all participants must be client, server or test_player runtimes of the same opted-in project",
            ));
        }
        let scenario = Scenario {
            version: 1,
            seed: None,
            reset_before: plan.reset_before,
            reset_after: plan.reset_after,
            capture_on_failure: plan.capture_on_failure,
            steps: plan
                .rounds
                .iter()
                .filter_map(|round| round.get(label).cloned())
                .collect(),
        };
        scenario.validate()?;
        scenario::preflight(&lease, &project, &scenario)?;
        leases.insert(label.clone(), lease);
    }
    let ids: Vec<_> = participants.into_values().collect();
    let primary = ids[0].clone();
    jobs.spawn(
        project.clone(),
        &primary,
        ids,
        move |status, cancel| async move {
            let report = execute(&project, &leases, plan, status, cancel).await;
            (report.job.clone(), report)
        },
    )
}

async fn execute(
    project: &Project,
    leases: &BTreeMap<String, Lease>,
    plan: Plan,
    mut job: JobStatus,
    mut cancel: watch::Receiver<bool>,
) -> GroupReport {
    let mut rounds = Vec::new();
    let run = async {
        if plan.reset_before {
            for (_, result) in reset_all(leases).await {
                result?;
            }
        }
        for (index, round) in plan.rounds.iter().enumerate() {
            let results = join_all(round.iter().map(|(label, step)| async move {
                (
                    label.clone(),
                    scenario::checked_step(&leases[label], project, index, step).await,
                )
            }))
            .await;
            let error = results.iter().find_map(|(_, result)| result.error.clone());
            rounds.push(results.into_iter().collect());
            if let Some(error) = error {
                return Err(error);
            }
        }
        Ok(())
    };
    let mut result = tokio::select! {
        biased;
        _ = cancel.wait_for(|value| *value) => Err(cancelled()),
        result = timeout(Duration::from_secs(90), run) => result.unwrap_or_else(|_| {
            Err(RuntimeError::new(ErrorCode::Timeout, "multiplayer scenario deadline elapsed"))
        }),
    };
    let mut cleanup_errors = Vec::new();
    let mut failure_screenshots = BTreeMap::new();
    if !result.as_ref().is_err_and(|error| {
        matches!(
            error.code,
            ErrorCode::Cancelled | ErrorCode::Timeout | ErrorCode::Disconnected
        )
    }) {
        let capture_failure = result.is_err() && plan.capture_on_failure;
        tokio::select! {
            biased;
            _ = cancel.wait_for(|value| *value) => result = Err(cancelled()),
            _ = async {
                if capture_failure {
                    for (label, screenshot) in join_all(leases.iter().map(|(label, lease)| async move {
                        (label, scenario::capture(lease, project, 960, 540).await)
                    })).await {
                        match screenshot {
                            Ok((metadata, _)) => { failure_screenshots.insert(label.clone(), metadata); }
                            Err(error) => cleanup_errors.push(CleanupError { participant: label.clone(), operation: "screenshot".into(), error }),
                        }
                    }
                }
                if plan.reset_after {
                    for (label, reset) in reset_all(leases).await {
                        if let Err(error) = reset {
                            cleanup_errors.push(CleanupError { participant: label.clone(), operation: "reset".into(), error });
                        }
                    }
                }
            } => {}
        }
    }
    job.error = result
        .err()
        .or_else(|| cleanup_errors.first().map(|cleanup| cleanup.error.clone()));
    job.state = match job.error.as_ref().map(|error| error.code) {
        None => JobState::Passed,
        Some(ErrorCode::Cancelled) => JobState::Cancelled,
        Some(_) => JobState::Failed,
    };
    GroupReport {
        version: 1,
        job,
        participants: leases
            .iter()
            .map(|(label, lease)| (label.clone(), lease.info().clone()))
            .collect(),
        finished_at_ms: unix_ms(),
        rounds,
        failure_screenshots,
        cleanup_errors,
    }
}

async fn reset_all(leases: &BTreeMap<String, Lease>) -> Vec<(&String, Result<(), RuntimeError>)> {
    join_all(
        leases.iter().map(|(label, lease)| async move {
            (label, lease.call(Command::Reset).await.map(|_| ()))
        }),
    )
    .await
}

fn invalid(message: &str) -> RuntimeError {
    RuntimeError::new(ErrorCode::InvalidArgument, message)
}

fn cancelled() -> RuntimeError {
    RuntimeError::new(ErrorCode::Cancelled, "multiplayer scenario cancelled")
}
