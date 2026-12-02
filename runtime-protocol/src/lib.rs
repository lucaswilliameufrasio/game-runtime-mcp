use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

pub const VERSION: u16 = 1;
pub const MAX_MESSAGE: usize = 4 * 1024 * 1024;
pub const MAX_REQUEST: usize = 32 * 1024;
pub const MAX_SCREENSHOT: usize = 2 * 1024 * 1024;
pub const MAX_DIMENSION: u32 = 2048;

pub fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    State,
    Entities,
    Screenshot,
    Input,
    Reset,
    Metrics,
    Logs,
    Seed,
}

impl Capability {
    pub fn mutates(self) -> bool {
        matches!(self, Self::Input | Self::Reset | Self::Seed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Game,
    Client,
    Server,
    TestPlayer,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Game => "game",
            Self::Client => "client",
            Self::Server => "server",
            Self::TestPlayer => "test_player",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuntimeInfo {
    pub runtime_id: String,
    pub project_id: String,
    pub engine: String,
    pub build_id: String,
    pub role: Role,
    pub capabilities: Vec<Capability>,
    pub connection_state: ConnectionState,
    pub connection_id: String,
    pub connected_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    Connected,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AdapterMessage {
    Register {
        version: u16,
        token: String,
        runtime_id: String,
        project_id: String,
        engine: String,
        build_id: String,
        role: Role,
        capabilities: Vec<Capability>,
    },
    Heartbeat,
    Response {
        id: String,
        response: Box<Response>,
    },
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum BridgeMessage {
    Registered {
        version: u16,
        runtime_id: String,
        capabilities: Vec<Capability>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reconnect_token: Option<String>,
    },
    Request {
        id: String,
        timeout_ms: u64,
        command: Command,
    },
    Cancel {
        id: String,
    },
    Error {
        error: RuntimeError,
    },
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    State,
    Entities {
        offset: u32,
        limit: u32,
        component: Option<String>,
        within: Option<Region>,
        entity_id: Option<String>,
    },
    Screenshot {
        max_width: u32,
        max_height: u32,
    },
    Input {
        steps: Vec<InputStep>,
    },
    Reset,
    Seed {
        seed: u32,
    },
    Metrics,
    Logs {
        after: u64,
        limit: u32,
    },
}

impl Command {
    pub fn capability(&self) -> Capability {
        match self {
            Self::State => Capability::State,
            Self::Entities { .. } => Capability::Entities,
            Self::Screenshot { .. } => Capability::Screenshot,
            Self::Input { .. } => Capability::Input,
            Self::Reset => Capability::Reset,
            Self::Seed { .. } => Capability::Seed,
            Self::Metrics => Capability::Metrics,
            Self::Logs { .. } => Capability::Logs,
        }
    }

    pub fn validate(&self) -> Result<(), RuntimeError> {
        let valid = match self {
            Self::Entities {
                offset,
                limit,
                component,
                within,
                entity_id,
            } => {
                *offset <= 100_000
                    && (1..=100).contains(limit)
                    && component.as_deref().is_none_or(valid_id)
                    && entity_id.as_deref().is_none_or(valid_id)
                    && within.as_ref().is_none_or(Region::valid)
            }
            Self::Screenshot {
                max_width,
                max_height,
            } => {
                (1..=MAX_DIMENSION).contains(max_width) && (1..=MAX_DIMENSION).contains(max_height)
            }
            Self::Input { steps } => {
                (1..=32).contains(&steps.len())
                    && steps.iter().all(|step| (1..=120).contains(&step.frames))
                    && steps.iter().map(|step| u32::from(step.frames)).sum::<u32>() <= 300
            }
            Self::Logs { limit, .. } => (1..=100).contains(limit),
            _ => true,
        };
        if !valid {
            return Err(RuntimeError::new(
                ErrorCode::InvalidArgument,
                "command exceeds limits or has invalid filters",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Region {
    fn valid(&self) -> bool {
        self.min
            .iter()
            .zip(self.max)
            .all(|(min, max)| min.is_finite() && max.is_finite() && *min <= max)
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Left,
    Right,
    Up,
    Down,
    Interact,
    Idle,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputStep {
    pub action: Action,
    #[schemars(range(min = 1, max = 120))]
    pub frames: u16,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum Response {
    Ok { data: Data },
    Error { error: RuntimeError },
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Data {
    State(Snapshot),
    Entities(EntityPage),
    Screenshot(Capture),
    Input(InputResult),
    Reset(ResetResult),
    Seed(SeedResult),
    Metrics(Metrics),
    Logs(LogPage),
}

impl Data {
    pub fn capability(&self) -> Capability {
        match self {
            Self::State(_) => Capability::State,
            Self::Entities(_) => Capability::Entities,
            Self::Screenshot(_) => Capability::Screenshot,
            Self::Input(_) => Capability::Input,
            Self::Reset(_) => Capability::Reset,
            Self::Seed(_) => Capability::Seed,
            Self::Metrics(_) => Capability::Metrics,
            Self::Logs(_) => Capability::Logs,
        }
    }
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub timestamp_ms: u64,
    pub frame: u64,
    pub fields: BTreeMap<String, Value>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityPage {
    pub timestamp_ms: u64,
    pub coordinate_system: String,
    pub unit: String,
    pub entities: Vec<Entity>,
    pub next_offset: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Entity {
    pub id: String,
    pub name: String,
    pub world_position: [f64; 3],
    pub world_rotation_xyzw: [f64; 4],
    pub world_bounds: Region,
    pub components: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub timestamp_ms: u64,
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub png_base64: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputResult {
    pub frames: u32,
    pub end_frame: u64,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResetResult {
    pub frame: u64,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SeedResult {
    pub frame: u64,
    pub seed: u32,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Metrics {
    pub timestamp_ms: u64,
    pub frame: u64,
    pub samples: BTreeMap<String, Metric>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Metric {
    pub value: f64,
    pub unit: String,
    pub source: MetricSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MetricSource {
    Measured,
    Estimate,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogPage {
    pub entries: Vec<LogEntry>,
    pub next_after: u64,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogEntry {
    pub sequence: u64,
    pub timestamp_ms: u64,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidArgument,
    Unauthorized,
    IncompatibleVersion,
    UnsupportedCapability,
    NotFound,
    AccessDenied,
    Disconnected,
    Busy,
    Timeout,
    Cancelled,
    Protocol,
    Runtime,
    Storage,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuntimeError {
    pub code: ErrorCode,
    pub message: String,
}

impl RuntimeError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for RuntimeError {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn v1_command_discriminators_and_fields_are_strict() {
        let request = json!({
            "type": "request",
            "id": "correlation",
            "timeout_ms": 900,
            "command": {"operation": "input", "steps": [{"action": "right", "frames": 4}]},
        });
        let decoded: BridgeMessage = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), request);
        let script = json!({"operation": "input", "steps": [{"action": "right", "frames": 1}], "script": "arbitrary"});
        assert!(serde_json::from_value::<Command>(script).is_err());
        assert!(serde_json::from_value::<Command>(json!({"operation": "eval"})).is_err());
    }

    #[test]
    fn rejects_excessive_input_budget_and_inverted_spatial_filters() {
        let step = InputStep {
            action: Action::Right,
            frames: 120,
        };
        assert!(
            Command::Input {
                steps: vec![step.clone(), step.clone()]
            }
            .validate()
            .is_ok()
        );
        assert_eq!(
            Command::Input {
                steps: vec![step; 3]
            }
            .validate()
            .unwrap_err()
            .code,
            ErrorCode::InvalidArgument
        );
        let invalid = Command::Entities {
            offset: 0,
            limit: 10,
            component: None,
            entity_id: None,
            within: Some(Region {
                min: [0.0, 3.0, 0.0],
                max: [1.0, 2.0, 1.0],
            }),
        };
        assert_eq!(
            invalid.validate().unwrap_err().code,
            ErrorCode::InvalidArgument
        );
    }
}
