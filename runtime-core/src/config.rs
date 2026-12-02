use cap_std::{ambient_authority, fs::Dir};
use runtime_protocol::{Capability, Role, valid_id};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fs, io,
    path::{Component, Path, PathBuf},
};
use subtle::ConstantTimeEq;

pub type SetupError = Box<dyn Error + Send + Sync>;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    #[default]
    ReadOnly,
    ReadWrite,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub executable: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_cwd")]
    pub cwd: PathBuf,
    #[serde(default = "default_role")]
    pub role: Role,
}

fn default_role() -> Role {
    Role::Game
}
fn default_cwd() -> PathBuf {
    PathBuf::from(".")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    development: bool,
    project_id: String,
    engine: String,
    token_env: String,
    #[serde(default)]
    access: Access,
    capabilities: BTreeSet<Capability>,
    #[serde(default)]
    origins: BTreeSet<String>,
    #[serde(default = "default_slots")]
    max_instances: usize,
    #[serde(default = "default_artifacts")]
    artifacts: PathBuf,
    #[serde(default = "default_artifact_max_files")]
    artifact_max_files: usize,
    artifact_retention_days: Option<u32>,
    #[serde(default = "default_scenarios")]
    scenarios: PathBuf,
    #[serde(default)]
    performance_budgets: BTreeMap<String, f64>,
    #[serde(default)]
    profiles: BTreeMap<String, Profile>,
    #[serde(default)]
    multiplayer: bool,
}

fn default_slots() -> usize {
    4
}

fn default_artifacts() -> PathBuf {
    ".runtime-artifacts".into()
}

fn default_artifact_max_files() -> usize {
    256
}

fn default_scenarios() -> PathBuf {
    "scenarios".into()
}

pub struct Project {
    pub id: String,
    pub engine: String,
    pub root: PathBuf,
    pub access: Access,
    pub capabilities: BTreeSet<Capability>,
    pub origins: BTreeSet<String>,
    pub max_instances: usize,
    pub artifacts: PathBuf,
    pub artifact_max_files: usize,
    pub artifact_retention_days: Option<u32>,
    pub scenarios: PathBuf,
    pub performance_budgets: BTreeMap<String, f64>,
    pub profiles: BTreeMap<String, Profile>,
    pub multiplayer: bool,
    pub token_env: String,
    token: String,
}

impl Project {
    pub fn load(path: &Path) -> Result<Self, SetupError> {
        let path = path.canonicalize()?;
        let root = path
            .parent()
            .ok_or("config has no workspace parent")?
            .to_owned();
        let config: FileConfig = toml::from_str(&fs::read_to_string(&path)?)
            .map_err(|error| format!("{}: invalid TOML: {}", path.display(), error.message()))?;
        if !config.development {
            return Err(
                format!("{}: development must be explicitly enabled", path.display()).into(),
            );
        }
        if !valid_id(&config.project_id)
            || !valid_id(&config.engine)
            || !(1..=32).contains(&config.max_instances)
            || !(1..=256).contains(&config.artifact_max_files)
            || config
                .artifact_retention_days
                .is_some_and(|days| !(1..=3650).contains(&days))
            || !valid_id(&config.token_env)
            || config.token_env.contains('-')
            || config.origins.iter().any(|origin| !valid_origin(origin))
            || config
                .performance_budgets
                .iter()
                .any(|(key, value)| !valid_id(key) || !value.is_finite() || *value < 0.0)
        {
            return Err(format!("{}: invalid project settings", path.display()).into());
        }
        let token = std::env::var(&config.token_env)
            .map_err(|_| format!("set {} to a distinct random token", config.token_env))?;
        if !(32..=128).contains(&token.len()) || !token.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(format!(
                "{} must contain 32–128 printable non-space ASCII characters",
                config.token_env
            )
            .into());
        }
        let project = Self {
            id: config.project_id,
            engine: config.engine,
            root,
            access: config.access,
            capabilities: config.capabilities,
            origins: config.origins,
            max_instances: config.max_instances,
            artifacts: config.artifacts,
            artifact_max_files: config.artifact_max_files,
            artifact_retention_days: config.artifact_retention_days,
            scenarios: config.scenarios,
            performance_budgets: config.performance_budgets,
            profiles: config.profiles,
            multiplayer: config.multiplayer,
            token_env: config.token_env,
            token,
        };
        let artifacts = project.checked_path(&project.artifacts)?;
        let scenarios = project.checked_path(&project.scenarios)?;
        if artifacts == project.root
            || scenarios == project.root
            || artifacts.starts_with(&scenarios)
            || scenarios.starts_with(&artifacts)
        {
            return Err(
                "artifact and scenario directories must be distinct workspace subdirectories"
                    .into(),
            );
        }
        for (name, profile) in &project.profiles {
            if !valid_id(name)
                || profile.args.len() > 64
                || profile
                    .args
                    .iter()
                    .any(|arg| arg.len() > 4096 || arg.contains('\0'))
            {
                return Err("invalid trusted launch profile".into());
            }
            project.profile_paths(profile)?;
        }
        Ok(project)
    }

    pub fn authenticates(&self, candidate: &str) -> bool {
        bool::from(self.token.as_bytes().ct_eq(candidate.as_bytes()))
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn checked_path(&self, path: &Path) -> io::Result<PathBuf> {
        let mut full = self.root.clone();
        for component in path.components() {
            match component {
                Component::Normal(name) => full.push(name),
                Component::CurDir => continue,
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "workspace-relative path required",
                    ));
                }
            }
            match fs::symlink_metadata(&full) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "symlinks are not permitted",
                    ));
                }
                Ok(_) if !full.canonicalize()?.starts_with(&self.root) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "path escapes workspace",
                    ));
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(full)
    }

    pub fn profile_paths(&self, profile: &Profile) -> io::Result<(PathBuf, PathBuf)> {
        let executable = self.checked_path(&profile.executable)?;
        let cwd = self.checked_path(&profile.cwd)?;
        if !executable.is_file()
            || !cwd.is_dir()
            || (cfg!(windows)
                && !executable
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "profile requires an existing workspace executable and directory; Windows requires .exe",
            ));
        }
        Ok((executable, cwd))
    }

    pub fn open_dir(&self, path: &Path, create: bool) -> io::Result<Dir> {
        self.checked_path(path)?;
        let root = Dir::open_ambient_dir(&self.root, ambient_authority())?;
        if create {
            root.create_dir_all(path)?;
        }
        root.open_dir(path)
    }
}

fn valid_origin(origin: &str) -> bool {
    ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"]
        .iter()
        .any(|prefix| {
            origin
                .strip_prefix(prefix)
                .is_some_and(|port| port.parse::<u16>().is_ok_and(|port| port != 0))
        })
}
