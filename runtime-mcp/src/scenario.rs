use crate::artifacts::{self, Artifact, Screenshot};
use runtime_core::{Lease, Project};
use runtime_protocol::{
    Command, Data, ErrorCode, InputStep, MAX_DIMENSION, RuntimeError, Snapshot, unix_ms, valid_id,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::watch,
    time::{Instant, sleep, timeout},
};
use uuid::Uuid;

const MAX_JOBS: usize = 32;
const ACTIVE_JOBS: usize = 4;
const TOTAL_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub version: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u32>,
    #[serde(default)]
    pub reset_before: bool,
    #[serde(default)]
    pub reset_after: bool,
    #[serde(default)]
    pub capture_on_failure: bool,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Input {
        sequence: Vec<InputStep>,
    },
    Assert {
        condition: Condition,
    },
    Wait {
        condition: Condition,
        timeout_ms: u64,
    },
    Screenshot {
        max_width: u32,
        max_height: u32,
    },
    PerformanceBudget {
        metric: String,
        max: Option<f64>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub field: String,
    pub equals: Scalar,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Scalar {
    Boolean(bool),
    Number(serde_json::Number),
    Text(String),
    Null,
}

impl Condition {
    pub fn valid(&self) -> bool {
        valid_id(&self.field) && !matches!(&self.equals, Scalar::Text(text) if text.len() > 128)
    }

    pub fn evaluate(&self, state: &Snapshot) -> Assertion {
        let observed = match state.fields.get(&self.field) {
            Some(Value::Bool(value)) => Some(Scalar::Boolean(*value)),
            Some(Value::Number(value)) => Some(Scalar::Number(value.clone())),
            Some(Value::String(value)) if value.len() <= 128 => Some(Scalar::Text(value.clone())),
            Some(Value::Null) => Some(Scalar::Null),
            _ => None,
        };
        Assertion {
            field: self.field.clone(),
            passed: observed.as_ref() == Some(&self.equals),
            observed,
            expected: self.equals.clone(),
            frame: state.frame,
        }
    }
}

impl Scenario {
    pub fn validate(&self) -> Result<(), RuntimeError> {
        if self.version != 1
            || !(1..=32).contains(&self.steps.len())
            || self
                .steps
                .iter()
                .filter(|step| matches!(step, Step::Screenshot { .. }))
                .count()
                > 8
        {
            return Err(invalid(
                "scenario version must be 1, with 1–32 steps and at most eight screenshots",
            ));
        }
        for step in &self.steps {
            match step {
                Step::Input { sequence } => Command::Input {
                    steps: sequence.clone(),
                }
                .validate()?,
                Step::Assert { condition } if condition.valid() => {}
                Step::Wait {
                    condition,
                    timeout_ms,
                } if condition.valid() && (1..=10_000).contains(timeout_ms) => {}
                Step::Screenshot {
                    max_width,
                    max_height,
                } if (1..=MAX_DIMENSION).contains(max_width)
                    && (1..=MAX_DIMENSION).contains(max_height) => {}
                Step::PerformanceBudget { metric, max }
                    if valid_id(metric)
                        && max.is_none_or(|value| value.is_finite() && value >= 0.0) => {}
                _ => return Err(invalid("invalid scenario step")),
            }
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct Assertion {
    pub field: String,
    pub passed: bool,
    pub observed: Option<Scalar>,
    pub expected: Scalar,
    pub frame: u64,
}

pub async fn assert(lease: &Lease, condition: &Condition) -> Result<Assertion, RuntimeError> {
    if !condition.valid() {
        return Err(invalid("invalid condition"));
    }
    Ok(condition.evaluate(&snapshot(lease).await?))
}

async fn snapshot(lease: &Lease) -> Result<Snapshot, RuntimeError> {
    let Data::State(state) = lease.call(Command::State).await? else {
        return Err(invalid("unexpected state response"));
    };
    Ok(state)
}

pub async fn wait(
    lease: &Lease,
    condition: &Condition,
    timeout_ms: u64,
) -> Result<Assertion, RuntimeError> {
    if !condition.valid() || !(1..=10_000).contains(&timeout_ms) {
        return Err(invalid("condition wait must be 1–10000 ms"));
    }
    timeout(Duration::from_millis(timeout_ms), async {
        loop {
            let result = assert(lease, condition).await?;
            if result.passed {
                return Ok(result);
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .map_err(|_| {
        RuntimeError::new(
            ErrorCode::Timeout,
            format!("condition on {} was not satisfied", condition.field),
        )
    })?
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Passed,
    Failed,
    Cancelled,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct JobStatus {
    pub job_id: String,
    pub runtime_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub participants: Vec<String>,
    pub project_id: String,
    pub state: JobState,
    pub started_at_ms: u64,
    pub report: Option<Artifact>,
    pub error: Option<RuntimeError>,
}

struct Entry {
    status: JobStatus,
    cancel: watch::Sender<bool>,
}

#[derive(Clone, Default)]
pub struct Jobs(Arc<Mutex<BTreeMap<String, Entry>>>);

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub version: u16,
    pub job: JobStatus,
    pub scenario: Scenario,
    pub build_id: String,
    pub engine: String,
    pub finished_at_ms: u64,
    pub steps: Vec<StepResult>,
    pub failure_screenshot: Option<Screenshot>,
    pub evidence_error: Option<RuntimeError>,
    pub teardown_error: Option<RuntimeError>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct StepResult {
    pub index: usize,
    pub elapsed_ms: u64,
    pub outcome: Option<Evidence>,
    pub error: Option<RuntimeError>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Evidence {
    Input(runtime_protocol::InputResult),
    Assertion(Assertion),
    Screenshot(Screenshot),
    Budget {
        metric: String,
        value: f64,
        unit: String,
        max: f64,
        source: runtime_protocol::MetricSource,
        passed: bool,
    },
}

impl Jobs {
    pub fn start(
        &self,
        lease: Lease,
        project: Arc<Project>,
        scenario: Scenario,
    ) -> Result<JobStatus, RuntimeError> {
        scenario.validate()?;
        preflight(&lease, &project, &scenario)?;
        let id = lease.info().runtime_id.clone();
        self.spawn(
            project.clone(),
            &id,
            Vec::new(),
            move |status, receiver| async move {
                let report = run(&lease, &project, scenario, status, receiver).await;
                (report.job.clone(), report)
            },
        )
    }

    pub(crate) fn spawn<R, F, Task>(
        &self,
        project: Arc<Project>,
        id: &str,
        participants: Vec<String>,
        task: F,
    ) -> Result<JobStatus, RuntimeError>
    where
        R: Serialize + Send + 'static,
        F: FnOnce(JobStatus, watch::Receiver<bool>) -> Task,
        Task: Future<Output = (JobStatus, R)> + Send + 'static,
    {
        let mut jobs = self.0.lock().unwrap();
        if jobs
            .values()
            .filter(|entry| entry.status.state == JobState::Running)
            .count()
            >= ACTIVE_JOBS
        {
            return Err(RuntimeError::new(
                ErrorCode::Busy,
                "scenario job limit reached",
            ));
        }
        if jobs.len() >= MAX_JOBS
            && let Some(id) = jobs
                .iter()
                .filter(|(_, entry)| entry.status.state != JobState::Running)
                .min_by_key(|(_, entry)| entry.status.started_at_ms)
                .map(|(id, _)| id.clone())
        {
            jobs.remove(&id);
        }
        let status = JobStatus {
            job_id: Uuid::new_v4().to_string(),
            runtime_id: id.into(),
            participants,
            project_id: project.id.clone(),
            state: JobState::Running,
            started_at_ms: unix_ms(),
            report: None,
            error: None,
        };
        let (cancel, receiver) = watch::channel(false);
        jobs.insert(
            status.job_id.clone(),
            Entry {
                status: status.clone(),
                cancel,
            },
        );
        let owner = self.clone();
        let task = task(status.clone(), receiver);
        tokio::spawn(async move {
            let (mut status, report) = task.await;
            match serde_json::to_vec_pretty(&report)
                .map_err(|_| artifacts::storage("could not serialize report"))
                .and_then(|bytes| artifacts::write(&project, "json", &bytes))
            {
                Ok(artifact) => status.report = Some(artifact),
                Err(error) => {
                    if status.state == JobState::Passed {
                        status.state = JobState::Failed;
                    }
                    status.error.get_or_insert(error);
                }
            }
            if let Some(entry) = owner.0.lock().unwrap().get_mut(&status.job_id) {
                entry.status = status;
            }
        });
        Ok(status)
    }

    pub fn status(&self, id: &str, cancel: bool) -> Result<JobStatus, RuntimeError> {
        let jobs = self.0.lock().unwrap();
        let entry = jobs
            .get(id)
            .ok_or_else(|| RuntimeError::new(ErrorCode::NotFound, "unknown job"))?;
        if cancel && entry.status.state == JobState::Running {
            entry.cancel.send_replace(true);
        }
        Ok(entry.status.clone())
    }
}

pub(crate) fn preflight(
    lease: &Lease,
    project: &Project,
    scenario: &Scenario,
) -> Result<(), RuntimeError> {
    use runtime_protocol::Capability;
    let mut required = Vec::new();
    if scenario.reset_before || scenario.reset_after {
        required.push(Capability::Reset);
    }
    if scenario.seed.is_some() {
        required.push(Capability::Seed);
    }
    for step in &scenario.steps {
        required.push(match step {
            Step::Input { .. } => Capability::Input,
            Step::Assert { .. } | Step::Wait { .. } => Capability::State,
            Step::Screenshot { .. } => Capability::Screenshot,
            Step::PerformanceBudget { metric, max } => {
                if max.is_none() && !project.performance_budgets.contains_key(metric) {
                    return Err(invalid("missing configured performance budget"));
                }
                Capability::Metrics
            }
        });
    }
    for capability in required {
        if !lease.info().capabilities.contains(&capability) {
            return Err(runtime_core::unsupported(capability));
        }
    }
    Ok(())
}

async fn run(
    lease: &Lease,
    project: &Project,
    scenario: Scenario,
    mut job: JobStatus,
    mut cancel: watch::Receiver<bool>,
) -> Report {
    let mut steps = Vec::new();
    let execution = tokio::select! {
        biased;
        _ = cancel.wait_for(|value| *value) => Err(RuntimeError::new(ErrorCode::Cancelled, "scenario cancelled")),
        result = timeout(TOTAL_TIMEOUT, execute(lease, project, &scenario, &mut steps)) => {
            result.unwrap_or_else(|_| Err(RuntimeError::new(ErrorCode::Timeout, "scenario deadline elapsed")))
        }
    };
    let mut evidence_error = None;
    let mut failure_screenshot = None;
    let interrupted = execution.as_ref().is_err_and(|error| {
        matches!(
            error.code,
            ErrorCode::Cancelled | ErrorCode::Timeout | ErrorCode::Disconnected
        )
    });
    let mut teardown_error = None;
    if !interrupted {
        tokio::select! {
            _ = cancel.wait_for(|value| *value) => {
                job.error = Some(RuntimeError::new(ErrorCode::Cancelled, "scenario cancelled during cleanup"));
            }
            _ = async {
                if execution.is_err() && scenario.capture_on_failure {
                    match capture(lease, project, 960, 540).await {
                        Ok((image, _)) => failure_screenshot = Some(image),
                        Err(error) => evidence_error = Some(error),
                    }
                }
                if scenario.reset_after {
                    teardown_error = lease.call(Command::Reset).await.err();
                }
            } => {}
        }
    }
    job.error = job
        .error
        .or_else(|| execution.err())
        .or_else(|| teardown_error.clone());
    job.state = match job.error.as_ref().map(|error| error.code) {
        None => JobState::Passed,
        Some(ErrorCode::Cancelled) => JobState::Cancelled,
        Some(_) => JobState::Failed,
    };
    Report {
        version: 1,
        job,
        scenario,
        build_id: lease.info().build_id.clone(),
        engine: lease.info().engine.clone(),
        finished_at_ms: unix_ms(),
        steps,
        failure_screenshot,
        evidence_error,
        teardown_error,
    }
}

async fn execute(
    lease: &Lease,
    project: &Project,
    scenario: &Scenario,
    results: &mut Vec<StepResult>,
) -> Result<(), RuntimeError> {
    if scenario.reset_before {
        lease.call(Command::Reset).await?;
    }
    if let Some(seed) = scenario.seed {
        lease.call(Command::Seed { seed }).await?;
    }
    for (index, step) in scenario.steps.iter().enumerate() {
        let result = checked_step(lease, project, index, step).await;
        let error = result.error.clone();
        results.push(result);
        if let Some(error) = error {
            return Err(error);
        }
    }
    Ok(())
}

pub(crate) async fn checked_step(
    lease: &Lease,
    project: &Project,
    index: usize,
    step: &Step,
) -> StepResult {
    let start = Instant::now();
    let (outcome, error) = match run_step(lease, project, step).await {
        Ok(evidence) => {
            let passed = match &evidence {
                Evidence::Assertion(assertion) => assertion.passed,
                Evidence::Budget { passed, .. } => *passed,
                _ => true,
            };
            (
                Some(evidence),
                (!passed).then(|| {
                    RuntimeError::new(
                        ErrorCode::Runtime,
                        format!("scenario check failed at step {index}"),
                    )
                }),
            )
        }
        Err(error) => (None, Some(error)),
    };
    StepResult {
        index,
        elapsed_ms: start.elapsed().as_millis() as u64,
        outcome,
        error,
    }
}

async fn run_step(lease: &Lease, project: &Project, step: &Step) -> Result<Evidence, RuntimeError> {
    match step {
        Step::Input { sequence } => {
            let Data::Input(result) = lease
                .call(Command::Input {
                    steps: sequence.clone(),
                })
                .await?
            else {
                return Err(invalid("unexpected input response"));
            };
            Ok(Evidence::Input(result))
        }
        Step::Assert { condition } => Ok(Evidence::Assertion(assert(lease, condition).await?)),
        Step::Wait {
            condition,
            timeout_ms,
        } => Ok(Evidence::Assertion(
            wait(lease, condition, *timeout_ms).await?,
        )),
        Step::Screenshot {
            max_width,
            max_height,
        } => Ok(Evidence::Screenshot(
            capture(lease, project, *max_width, *max_height).await?.0,
        )),
        Step::PerformanceBudget { metric, max } => {
            let max = max
                .or_else(|| project.performance_budgets.get(metric).copied())
                .ok_or_else(|| invalid("missing performance budget"))?;
            let Data::Metrics(mut metrics) = lease.call(Command::Metrics).await? else {
                return Err(invalid("unexpected metrics response"));
            };
            let sample = metrics.samples.remove(metric).ok_or_else(|| {
                RuntimeError::new(
                    ErrorCode::UnsupportedCapability,
                    "requested metric is unavailable",
                )
            })?;
            Ok(Evidence::Budget {
                metric: metric.clone(),
                value: sample.value,
                unit: sample.unit,
                max,
                source: sample.source,
                passed: sample.value <= max,
            })
        }
    }
}

pub async fn capture(
    lease: &Lease,
    project: &Project,
    max_width: u32,
    max_height: u32,
) -> Result<(Screenshot, String), RuntimeError> {
    let Data::Screenshot(capture) = lease
        .call(Command::Screenshot {
            max_width,
            max_height,
        })
        .await?
    else {
        return Err(invalid("unexpected screenshot response"));
    };
    artifacts::screenshot(project, capture, max_width, max_height)
}

fn invalid(message: &str) -> RuntimeError {
    RuntimeError::new(ErrorCode::InvalidArgument, message)
}
