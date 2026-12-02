mod config;
mod pairing;
pub use config::{Access, Project, SetupError};
pub use pairing::Pairing;

use runtime_protocol::{
    Capability, Command, Data, ErrorCode, Role, RuntimeError, RuntimeInfo, valid_id,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    process::Child,
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    time::{Instant, sleep, timeout},
};
use uuid::Uuid;

pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);
pub type RegisteredRuntime = (RuntimeInfo, mpsc::Receiver<Pending>);

#[derive(Clone)]
struct Runtime {
    info: RuntimeInfo,
    sender: mpsc::Sender<Pending>,
    gate: Arc<Semaphore>,
}

pub struct Pending {
    pub command: Command,
    pub deadline: Instant,
    pub reply: oneshot::Sender<Result<Data, RuntimeError>>,
}

struct Process {
    info: LaunchInfo,
    child: Child,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct LaunchInfo {
    pub launch_id: String,
    pub project_id: String,
    pub profile: String,
    pub pid: u32,
    pub role: Role,
}

#[derive(Clone)]
pub struct Registry {
    projects: Arc<BTreeMap<String, Arc<Project>>>,
    runtimes: Arc<Mutex<BTreeMap<String, Runtime>>>,
    processes: Arc<Mutex<BTreeMap<String, Process>>>,
    browser_credentials: Arc<Mutex<pairing::BrowserCredentials>>,
    bridge_addr: std::net::SocketAddr,
}

impl Registry {
    pub fn new(
        projects: Vec<Project>,
        bridge_addr: std::net::SocketAddr,
    ) -> Result<Self, SetupError> {
        let mut map: BTreeMap<String, Arc<Project>> = BTreeMap::new();
        for project in projects {
            if map.contains_key(&project.id)
                || map
                    .values()
                    .any(|other| other.authenticates(project.token()))
            {
                return Err("project IDs and tokens must be distinct".into());
            }
            map.insert(project.id.clone(), Arc::new(project));
        }
        if !(1..=16).contains(&map.len()) || !bridge_addr.ip().is_loopback() {
            return Err("configure 1–16 projects and a loopback bridge".into());
        }
        Ok(Self {
            projects: Arc::new(map),
            runtimes: Arc::default(),
            processes: Arc::default(),
            browser_credentials: Arc::default(),
            bridge_addr,
        })
    }

    pub fn project(&self, id: &str) -> Result<Arc<Project>, RuntimeError> {
        self.projects
            .get(id)
            .cloned()
            .ok_or_else(|| RuntimeError::new(ErrorCode::NotFound, "unknown project"))
    }

    pub fn projects(&self) -> impl Iterator<Item = &Arc<Project>> {
        self.projects.values()
    }

    pub fn register(&self, mut info: RuntimeInfo) -> Result<RegisteredRuntime, RuntimeError> {
        let project = self.project(&info.project_id)?;
        if info.engine != project.engine || !valid_id(&info.runtime_id) || !valid_id(&info.build_id)
        {
            return Err(RuntimeError::new(
                ErrorCode::InvalidArgument,
                "invalid runtime identity or mismatched engine",
            ));
        }
        if let Some(process) = self.processes.lock().unwrap().get(&info.runtime_id)
            && (process.info.project_id != info.project_id || process.info.role != info.role)
        {
            return Err(RuntimeError::new(
                ErrorCode::AccessDenied,
                "runtime registration does not match the managed launch",
            ));
        }
        info.capabilities.sort_unstable();
        info.capabilities.dedup();
        info.capabilities.retain(|cap| {
            project.capabilities.contains(cap)
                && (!cap.mutates() || project.access == Access::ReadWrite)
        });
        let mut runtimes = self.runtimes.lock().unwrap();
        if runtimes.contains_key(&info.runtime_id) {
            return Err(RuntimeError::new(
                ErrorCode::Busy,
                "runtime ID is already connected",
            ));
        }
        if runtimes
            .values()
            .filter(|entry| entry.info.project_id == info.project_id)
            .count()
            >= project.max_instances
        {
            return Err(RuntimeError::new(
                ErrorCode::Busy,
                "project runtime limit reached",
            ));
        }
        let (sender, receiver) = mpsc::channel(1);
        runtimes.insert(
            info.runtime_id.clone(),
            Runtime {
                info: info.clone(),
                sender,
                gate: Arc::new(Semaphore::new(1)),
            },
        );
        Ok((info, receiver))
    }

    pub fn unregister(&self, id: &str) {
        self.runtimes.lock().unwrap().remove(id);
    }

    fn runtime(&self, id: &str) -> Result<Runtime, RuntimeError> {
        self.runtimes
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| RuntimeError::new(ErrorCode::NotFound, "runtime is not connected"))
    }

    pub fn info(&self, id: &str) -> Result<RuntimeInfo, RuntimeError> {
        Ok(self.runtime(id)?.info)
    }

    pub fn list(&self, project: Option<&str>) -> Vec<RuntimeInfo> {
        self.runtimes
            .lock()
            .unwrap()
            .values()
            .filter(|runtime| project.is_none_or(|id| runtime.info.project_id == id))
            .map(|runtime| runtime.info.clone())
            .collect()
    }

    pub fn lease(&self, id: &str) -> Result<Lease, RuntimeError> {
        let runtime = self.runtime(id)?;
        let permit = runtime.gate.clone().try_acquire_owned().map_err(|_| {
            RuntimeError::new(ErrorCode::Busy, "runtime is executing another operation")
        })?;
        Ok(Lease {
            runtime,
            _permit: permit,
        })
    }

    pub async fn ready(&self, id: &str, wait_ms: u64) -> Result<RuntimeInfo, RuntimeError> {
        if !valid_id(id) || !(1..=30_000).contains(&wait_ms) {
            return Err(RuntimeError::new(
                ErrorCode::InvalidArgument,
                "invalid runtime ID or wait duration",
            ));
        }
        timeout(Duration::from_millis(wait_ms), async {
            loop {
                if let Ok(info) = self.info(id) {
                    return info;
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .map_err(|_| {
            RuntimeError::new(
                ErrorCode::Timeout,
                "runtime did not register before the deadline",
            )
        })
    }

    pub fn launch(&self, project_id: &str, name: &str) -> Result<LaunchInfo, RuntimeError> {
        self.launch_profile(project_id, name, false)
    }

    pub fn launch_test_client(
        &self,
        project_id: &str,
        name: &str,
    ) -> Result<LaunchInfo, RuntimeError> {
        self.launch_profile(project_id, name, true)
    }

    fn launch_profile(
        &self,
        project_id: &str,
        name: &str,
        require_test_client: bool,
    ) -> Result<LaunchInfo, RuntimeError> {
        let project = self.project(project_id)?;
        if project.access != Access::ReadWrite {
            return Err(RuntimeError::new(
                ErrorCode::AccessDenied,
                "launch requires read_write",
            ));
        }
        let profile = project.profiles.get(name).ok_or_else(|| {
            RuntimeError::new(ErrorCode::NotFound, "unknown trusted launch profile")
        })?;
        if (require_test_client && profile.role != Role::TestPlayer)
            || (profile.role == Role::TestPlayer && !project.multiplayer)
        {
            return Err(RuntimeError::new(
                ErrorCode::AccessDenied,
                "test clients require a test_player launch profile and multiplayer opt-in",
            ));
        }
        let (executable, cwd) = project
            .profile_paths(profile)
            .map_err(|error| RuntimeError::new(ErrorCode::InvalidArgument, error.to_string()))?;
        let mut processes = self.processes.lock().unwrap();
        processes.retain(|_, process| !matches!(process.child.try_wait(), Ok(Some(_))));
        if processes
            .values()
            .filter(|process| process.info.project_id == project_id)
            .count()
            >= project.max_instances
        {
            return Err(RuntimeError::new(
                ErrorCode::Busy,
                "project managed-process limit reached",
            ));
        }
        let launch_id = Uuid::new_v4().to_string();
        let mut command = tokio::process::Command::new(executable);
        command
            .current_dir(cwd)
            .args(&profile.args)
            .env_clear()
            .env("GAME_RUNTIME_DEV", "1")
            .env("GAME_RUNTIME_TOKEN", project.token())
            .env("GAME_RUNTIME_INSTANCE", &launch_id)
            .env("GAME_RUNTIME_PROJECT", project_id)
            .env("GAME_RUNTIME_ROLE", profile.role.as_str())
            .env(
                "GAME_RUNTIME_URL",
                format!("ws://{}/runtime", self.bridge_addr),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for name in [
            "PATH",
            "HOME",
            "USERPROFILE",
            "SystemRoot",
            "DISPLAY",
            "XAUTHORITY",
            "WAYLAND_DISPLAY",
            "XDG_RUNTIME_DIR",
            "TMP",
            "TEMP",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        let child = command.spawn().map_err(|error| {
            RuntimeError::new(ErrorCode::Runtime, format!("cannot start profile: {error}"))
        })?;
        let info = LaunchInfo {
            launch_id: launch_id.clone(),
            project_id: project_id.into(),
            profile: name.into(),
            pid: child.id().unwrap_or_default(),
            role: profile.role,
        };
        processes.insert(
            launch_id,
            Process {
                info: info.clone(),
                child,
            },
        );
        Ok(info)
    }

    pub async fn stop(&self, id: &str) -> Result<LaunchInfo, RuntimeError> {
        self.stop_process(id, false).await
    }

    pub async fn stop_test_client(&self, id: &str) -> Result<LaunchInfo, RuntimeError> {
        self.stop_process(id, true).await
    }

    async fn stop_process(
        &self,
        id: &str,
        require_test_client: bool,
    ) -> Result<LaunchInfo, RuntimeError> {
        let mut process = {
            let mut processes = self.processes.lock().unwrap();
            if require_test_client
                && processes
                    .get(id)
                    .is_some_and(|process| process.info.role != Role::TestPlayer)
            {
                return Err(RuntimeError::new(
                    ErrorCode::AccessDenied,
                    "launch is not a managed test client",
                ));
            }
            processes
                .remove(id)
                .ok_or_else(|| RuntimeError::new(ErrorCode::NotFound, "unknown managed launch"))?
        };
        process.child.kill().await.map_err(|error| {
            RuntimeError::new(ErrorCode::Runtime, format!("cannot stop launch: {error}"))
        })?;
        Ok(process.info)
    }

    pub async fn restart(&self, id: &str) -> Result<LaunchInfo, RuntimeError> {
        let info = self.stop(id).await?;
        self.launch(&info.project_id, &info.profile)
    }
}

pub struct Lease {
    runtime: Runtime,
    _permit: OwnedSemaphorePermit,
}

impl Lease {
    pub fn info(&self) -> &RuntimeInfo {
        &self.runtime.info
    }

    pub async fn call(&self, command: Command) -> Result<Data, RuntimeError> {
        command.validate()?;
        let capability = command.capability();
        if !self.runtime.info.capabilities.contains(&capability) {
            return Err(unsupported(capability));
        }
        let (reply, response) = oneshot::channel();
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        self.runtime
            .sender
            .try_send(Pending {
                command,
                deadline,
                reply,
            })
            .map_err(|error| match error {
                mpsc::error::TrySendError::Closed(_) => {
                    RuntimeError::new(ErrorCode::Disconnected, "runtime disconnected")
                }
                mpsc::error::TrySendError::Full(_) => {
                    RuntimeError::new(ErrorCode::Busy, "runtime command queue is full")
                }
            })?;
        tokio::time::timeout_at(deadline, response)
            .await
            .map_err(|_| RuntimeError::new(ErrorCode::Timeout, "runtime command timed out"))?
            .map_err(|_| {
                RuntimeError::new(
                    ErrorCode::Disconnected,
                    "runtime disconnected before responding",
                )
            })?
    }
}

pub fn unsupported(capability: Capability) -> RuntimeError {
    RuntimeError::new(
        ErrorCode::UnsupportedCapability,
        format!("{capability:?} is not enabled and advertised for this runtime"),
    )
}

pub fn load_projects(paths: &[std::path::PathBuf]) -> Result<Vec<Project>, SetupError> {
    paths
        .iter()
        .map(|path| Project::load(Path::new(path)))
        .collect()
}
