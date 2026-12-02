use crate::Registry;
use runtime_protocol::{ErrorCode, Role, RuntimeError, RuntimeInfo, unix_ms};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, time::Duration};
use subtle::ConstantTimeEq;
use tokio::time::Instant;
use uuid::Uuid;

const MAX_GRANTS: usize = 32;
const MAX_SESSIONS: usize = 128;
const GRANT_TTL: Duration = Duration::from_secs(90);
const SESSION_TTL: Duration = Duration::from_secs(8 * 60 * 60);

#[derive(Default)]
pub(crate) struct BrowserCredentials {
    grants: BTreeMap<String, Grant>,
    sessions: BTreeMap<String, Session>,
}

struct Grant {
    project_id: String,
    origin: String,
    expires: Instant,
}

struct Session {
    project_id: String,
    origin: String,
    runtime_id: String,
    build_id: String,
    role: Role,
    expires: Instant,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct Pairing {
    pub code: String,
    pub project_id: String,
    pub origin: String,
    pub bridge_url: String,
    pub expires_at_ms: u64,
}

impl Registry {
    pub fn issue_pairing(&self, project_id: &str, origin: &str) -> Result<Pairing, RuntimeError> {
        let project = self.project(project_id)?;
        if !project.origins.contains(origin) {
            return Err(RuntimeError::new(
                ErrorCode::AccessDenied,
                "browser origin is not enabled for this project",
            ));
        }
        let mut credentials = self.browser_credentials.lock().unwrap();
        let now = Instant::now();
        credentials.grants.retain(|_, grant| grant.expires > now);
        if credentials.grants.len() >= MAX_GRANTS {
            return Err(RuntimeError::new(
                ErrorCode::Busy,
                "pending browser pairing limit reached",
            ));
        }
        let code = credential("grmp");
        credentials.grants.insert(
            code.clone(),
            Grant {
                project_id: project_id.into(),
                origin: origin.into(),
                expires: now + GRANT_TTL,
            },
        );
        Ok(Pairing {
            code,
            project_id: project_id.into(),
            origin: origin.into(),
            bridge_url: format!("ws://{}/runtime", self.bridge_addr),
            expires_at_ms: unix_ms() + GRANT_TTL.as_millis() as u64,
        })
    }

    /// A valid grant is consumed atomically with successful runtime admission.
    pub fn register_browser(
        &self,
        info: RuntimeInfo,
        origin: &str,
        token: &str,
    ) -> Result<(crate::RegisteredRuntime, Option<String>), RuntimeError> {
        let project = self.project(&info.project_id).map_err(|_| unauthorized())?;
        if !project.origins.contains(origin) {
            return Err(unauthorized());
        }
        let mut credentials = self.browser_credentials.lock().unwrap();
        let now = Instant::now();
        credentials.grants.retain(|_, grant| grant.expires > now);
        credentials
            .sessions
            .retain(|_, session| session.expires > now);

        if let Some((_, session)) = credentials
            .sessions
            .iter()
            .find(|(key, _)| matches(key, token))
        {
            if session.project_id != info.project_id
                || session.origin != origin
                || session.runtime_id != info.runtime_id
                || session.build_id != info.build_id
                || session.role != info.role
            {
                return Err(unauthorized());
            }
            return self.register(info).map(|registration| (registration, None));
        }

        let Some((key, grant)) = credentials
            .grants
            .iter()
            .find(|(key, _)| matches(key, token))
        else {
            return Err(unauthorized());
        };
        if grant.project_id != info.project_id || grant.origin != origin {
            return Err(unauthorized());
        }
        if credentials.sessions.len() >= MAX_SESSIONS {
            return Err(RuntimeError::new(
                ErrorCode::Busy,
                "browser reconnect credential limit reached",
            ));
        }
        let key = key.clone();
        let registration = self.register(info)?;
        let info = &registration.0;
        let session_token = credential("grms");
        credentials.grants.remove(&key);
        credentials.sessions.insert(
            session_token.clone(),
            Session {
                project_id: info.project_id.clone(),
                origin: origin.into(),
                runtime_id: info.runtime_id.clone(),
                build_id: info.build_id.clone(),
                role: info.role,
                expires: now + SESSION_TTL,
            },
        );
        Ok((registration, Some(session_token)))
    }
}

fn credential(prefix: &str) -> String {
    format!(
        "{prefix}_{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    )
}

fn matches(key: &str, token: &str) -> bool {
    bool::from(key.as_bytes().ct_eq(token.as_bytes()))
}

fn unauthorized() -> RuntimeError {
    RuntimeError::new(
        ErrorCode::Unauthorized,
        "valid browser pairing or reconnect credential required",
    )
}
