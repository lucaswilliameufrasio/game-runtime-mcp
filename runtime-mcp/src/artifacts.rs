use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader, RgbaImage};
use runtime_core::Project;
use runtime_protocol::{Capture, ErrorCode, MAX_DIMENSION, MAX_SCREENSHOT, RuntimeError, valid_id};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{Cursor, Read, Write};
use std::time::Duration;
use uuid::Uuid;

pub const MAX_JSON: usize = 128 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Artifact {
    pub project_id: String,
    pub id: String,
    pub mime_type: String,
    pub bytes: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Screenshot {
    pub timestamp_ms: u64,
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    pub artifact: Artifact,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct Comparison {
    pub width: u32,
    pub height: u32,
    pub changed_pixels: usize,
    pub changed_fraction: f64,
    pub channel_tolerance: u8,
}

pub fn screenshot(
    project: &Project,
    capture: Capture,
    max_width: u32,
    max_height: u32,
) -> Result<(Screenshot, String), RuntimeError> {
    if capture.png_base64.len() > MAX_SCREENSHOT.div_ceil(3) * 4 {
        return Err(storage("screenshot exceeds size limit"));
    }
    let png = STANDARD
        .decode(&capture.png_base64)
        .map_err(|_| storage("invalid screenshot encoding"))?;
    let image = decode(&png)?;
    if image.dimensions() != (capture.width, capture.height)
        || capture.width > max_width
        || capture.height > max_height
    {
        return Err(storage(
            "screenshot dimensions do not match metadata or request",
        ));
    }
    let artifact = write(project, "png", &png)?;
    Ok((
        Screenshot {
            width: capture.width,
            height: capture.height,
            timestamp_ms: capture.timestamp_ms,
            frame: capture.frame,
            artifact,
        },
        capture.png_base64,
    ))
}

pub fn compare(
    project: &Project,
    before: &str,
    after: &str,
    tolerance: u8,
) -> Result<Comparison, RuntimeError> {
    let before = decode(&read(project, before, "png")?)?;
    let after = decode(&read(project, after, "png")?)?;
    let (width, height) = before.dimensions();
    if (width, height) != after.dimensions() {
        return Err(RuntimeError::new(
            ErrorCode::InvalidArgument,
            "screenshots must have identical dimensions",
        ));
    }
    let changed_pixels = before
        .pixels()
        .zip(after.pixels())
        .filter(|(left, right)| {
            left.0
                .iter()
                .zip(right.0)
                .any(|(a, b)| a.abs_diff(b) > tolerance)
        })
        .count();
    Ok(Comparison {
        width,
        height,
        changed_pixels,
        changed_fraction: changed_pixels as f64 / f64::from(width * height),
        channel_tolerance: tolerance,
    })
}

fn decode(bytes: &[u8]) -> Result<RgbaImage, RuntimeError> {
    if bytes.len() > MAX_SCREENSHOT {
        return Err(storage("PNG exceeds storage limit"));
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .map(|image| image.into_rgba8())
        .map_err(|_| storage("invalid or oversized PNG"))
}

pub fn write(project: &Project, extension: &str, bytes: &[u8]) -> Result<Artifact, RuntimeError> {
    let mime = kind(extension)?;
    let limit = if extension == "png" {
        MAX_SCREENSHOT
    } else {
        MAX_JSON
    };
    if bytes.len() > limit {
        return Err(storage("artifact exceeds storage limit"));
    }
    let _guard = WRITE_LOCK.lock().unwrap();
    let dir = project
        .open_dir(&project.artifacts, true)
        .map_err(|_| storage("cannot open artifact directory"))?;
    enforce_retention(project, &dir)?;
    let id = Uuid::new_v4().to_string();
    let name = format!("{id}.{extension}");
    let mut file = dir
        .open_with(&name, cap_options())
        .map_err(|_| storage("cannot create artifact"))?;
    if file.write_all(bytes).is_err() || file.sync_all().is_err() {
        drop(file);
        let _ = dir.remove_file(name);
        return Err(storage("could not finish artifact write"));
    }
    Ok(Artifact {
        project_id: project.id.clone(),
        id,
        mime_type: mime.into(),
        bytes: bytes.len(),
    })
}

static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn enforce_retention(project: &Project, dir: &cap_std::fs::Dir) -> Result<(), RuntimeError> {
    let entries = dir
        .entries()
        .map_err(|_| storage("cannot list artifacts"))?;
    let age = project
        .artifact_retention_days
        .map(|days| Duration::from_secs(u64::from(days) * 86_400));
    let mut retained = 0;
    for (index, entry) in entries.enumerate() {
        let entry = entry.map_err(|_| storage("artifact directory entry is inaccessible"))?;
        if index >= 1024 {
            return Err(storage("artifact directory exceeds its scan limit"));
        }
        let name = entry.file_name();
        let expired = age.is_some_and(|age| {
            let recognized = name
                .to_str()
                .and_then(|name| name.rsplit_once('.'))
                .is_some_and(|(id, extension)| artifact_id(id) && kind(extension).is_ok());
            recognized
                && dir.symlink_metadata(&name).is_ok_and(|metadata| {
                    metadata.is_file()
                        && metadata
                            .modified()
                            .ok()
                            .and_then(|modified| modified.into_std().elapsed().ok())
                            .is_some_and(|elapsed| elapsed >= age)
                })
        });
        if expired {
            dir.remove_file(&name)
                .map_err(|_| storage("cannot prune expired artifact"))?;
        } else {
            retained += 1;
        }
    }
    if retained >= project.artifact_max_files {
        return Err(storage(
            "artifact directory reached its configured entry quota",
        ));
    }
    Ok(())
}

fn cap_options() -> &'static cap_std::fs::OpenOptions {
    static OPTIONS: std::sync::LazyLock<cap_std::fs::OpenOptions> =
        std::sync::LazyLock::new(|| {
            let mut options = cap_std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            options
        });
    &OPTIONS
}

fn kind(extension: &str) -> Result<&'static str, RuntimeError> {
    match extension {
        "png" => Ok("image/png"),
        "json" => Ok("application/json"),
        _ => Err(storage("unknown artifact type")),
    }
}

pub fn read(project: &Project, id: &str, extension: &str) -> Result<Vec<u8>, RuntimeError> {
    kind(extension)?;
    if !artifact_id(id) {
        return Err(RuntimeError::new(
            ErrorCode::InvalidArgument,
            "artifact ID must be a canonical UUID",
        ));
    }
    let limit = if extension == "png" {
        MAX_SCREENSHOT
    } else {
        MAX_JSON
    };
    read_file(
        project,
        &project.artifacts,
        &format!("{id}.{extension}"),
        limit,
    )
}

pub fn read_png(project: &Project, id: &str) -> Result<Vec<u8>, RuntimeError> {
    let bytes = read(project, id, "png")?;
    decode(&bytes)?;
    Ok(bytes)
}

pub fn load_scenario<T: DeserializeOwned>(project: &Project, id: &str) -> Result<T, RuntimeError> {
    if !valid_id(id) {
        return Err(RuntimeError::new(
            ErrorCode::InvalidArgument,
            "invalid scenario ID",
        ));
    }
    let bytes = read_file(project, &project.scenarios, &format!("{id}.json"), MAX_JSON)?;
    serde_json::from_slice(&bytes).map_err(|error| {
        RuntimeError::new(
            ErrorCode::InvalidArgument,
            format!(
                "invalid scenario JSON near line {} column {}",
                error.line(),
                error.column()
            ),
        )
    })
}

fn read_file(
    project: &Project,
    directory: &std::path::Path,
    name: &str,
    limit: usize,
) -> Result<Vec<u8>, RuntimeError> {
    let _guard = WRITE_LOCK.lock().unwrap();
    let dir = project.open_dir(directory, false).map_err(|_| {
        RuntimeError::new(
            ErrorCode::NotFound,
            "project directory does not exist or is inaccessible",
        )
    })?;
    let metadata = dir
        .symlink_metadata(name)
        .map_err(|_| RuntimeError::new(ErrorCode::NotFound, "project file is unavailable"))?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(storage("expected a regular file within the size limit"));
    }
    let mut bytes = Vec::new();
    dir.open(name)
        .map_err(|_| storage("cannot open project file"))?
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| storage("cannot read project file"))?;
    if bytes.len() > limit {
        return Err(storage("project file exceeds size limit"));
    }
    Ok(bytes)
}

pub fn manifest(project: &Project) -> Vec<Artifact> {
    let mut items = Vec::new();
    let Ok(dir) = project.open_dir(&project.artifacts, false) else {
        return items;
    };
    let Ok(entries) = dir.entries() else {
        return items;
    };
    for entry in entries.take(256).flatten() {
        let name = entry.file_name();
        let Some((id, extension)) = name.to_str().and_then(|name| name.rsplit_once('.')) else {
            continue;
        };
        let Ok(mime) = kind(extension) else {
            continue;
        };
        if artifact_id(id)
            && let Ok(metadata) = dir.symlink_metadata(&name)
            && metadata.is_file()
        {
            items.push(Artifact {
                project_id: project.id.clone(),
                id: id.into(),
                mime_type: mime.into(),
                bytes: metadata.len() as usize,
            });
        }
    }
    items.sort_by(|left, right| left.id.cmp(&right.id));
    items
}

pub fn artifact_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
}

pub fn scenario_ids(project: &Project) -> Vec<String> {
    let Ok(dir) = project.open_dir(&project.scenarios, false) else {
        return Vec::new();
    };
    let Ok(entries) = dir.entries() else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for entry in entries.take(100).flatten() {
        let name = entry.file_name();
        if let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".json"))
            && valid_id(id)
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            ids.push(id.to_owned());
        }
    }
    ids.sort();
    ids
}

pub fn storage(message: &str) -> RuntimeError {
    RuntimeError::new(ErrorCode::Storage, message)
}
