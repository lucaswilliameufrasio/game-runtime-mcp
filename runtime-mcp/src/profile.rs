use runtime_core::Registry;
use runtime_protocol::{Command, Data, ErrorCode, MetricSource, RuntimeError, unix_ms};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::watch,
    time::{Instant, MissedTickBehavior, interval, sleep_until},
};
use uuid::Uuid;

const ACTIVE_LIMIT: usize = 4;
const HISTORY_LIMIT: usize = 32;

#[derive(Default, Clone)]
pub struct Profiles(Arc<Mutex<BTreeMap<String, Entry>>>);

struct Entry {
    summary: Summary,
    stop: watch::Sender<bool>,
}

#[derive(JsonSchema, Serialize, Deserialize, Clone)]
pub struct Summary {
    pub profile_id: String,
    pub runtime_id: String,
    pub connection_id: String,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub sampling_interval_ms: u64,
    pub batches: u32,
    pub missed: u32,
    pub metrics: BTreeMap<String, Distribution>,
    pub error: Option<RuntimeError>,
}

#[derive(JsonSchema, Serialize, Deserialize, Clone)]
pub struct Distribution {
    pub unit: String,
    pub source: MetricSource,
    pub samples: usize,
    pub min: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

struct Samples {
    unit: String,
    source: MetricSource,
    values: Vec<f64>,
}

impl Profiles {
    pub fn start(
        &self,
        registry: &Registry,
        runtime_id: &str,
        duration_ms: u64,
        interval_ms: u64,
    ) -> Result<Summary, RuntimeError> {
        if !(250..=5000).contains(&interval_ms) || !(interval_ms..=60_000).contains(&duration_ms) {
            return Err(RuntimeError::new(
                ErrorCode::InvalidArgument,
                "profile requires a 250–5000 ms interval and a duration from that interval through 60000 ms",
            ));
        }
        let info = registry.info(runtime_id)?;
        if !info
            .capabilities
            .contains(&runtime_protocol::Capability::Metrics)
        {
            return Err(runtime_core::unsupported(
                runtime_protocol::Capability::Metrics,
            ));
        }
        let mut profiles = self.0.lock().unwrap();
        let mut active = 0;
        for entry in profiles
            .values()
            .filter(|entry| entry.summary.finished_at_ms.is_none())
        {
            if entry.summary.runtime_id == runtime_id {
                return Err(RuntimeError::new(
                    ErrorCode::Busy,
                    "runtime already has an active profile",
                ));
            }
            active += 1;
        }
        if active >= ACTIVE_LIMIT {
            return Err(RuntimeError::new(
                ErrorCode::Busy,
                "active profile limit reached",
            ));
        }
        if profiles.len() >= HISTORY_LIMIT
            && let Some(oldest) = profiles
                .values()
                .filter(|entry| entry.summary.finished_at_ms.is_some())
                .min_by_key(|entry| entry.summary.started_at_ms)
                .map(|entry| entry.summary.profile_id.clone())
        {
            profiles.remove(&oldest);
        }
        let summary = Summary {
            profile_id: Uuid::new_v4().to_string(),
            runtime_id: runtime_id.to_owned(),
            connection_id: info.connection_id,
            started_at_ms: unix_ms(),
            finished_at_ms: None,
            sampling_interval_ms: interval_ms,
            batches: 0,
            missed: 0,
            metrics: BTreeMap::new(),
            error: None,
        };
        let (stop, receiver) = watch::channel(false);
        profiles.insert(
            summary.profile_id.clone(),
            Entry {
                summary: summary.clone(),
                stop,
            },
        );
        let owner = self.clone();
        let registry = registry.clone();
        let initial = summary.clone();
        tokio::spawn(async move {
            let result = sample(
                &registry,
                initial,
                Duration::from_millis(duration_ms),
                receiver,
            )
            .await;
            if let Some(entry) = owner.0.lock().unwrap().get_mut(&result.profile_id) {
                entry.summary = result;
            }
        });
        Ok(summary)
    }

    pub fn summary(&self, id: &str, stop: bool) -> Result<Summary, RuntimeError> {
        let profiles = self.0.lock().unwrap();
        let entry = profiles
            .get(id)
            .ok_or_else(|| RuntimeError::new(ErrorCode::NotFound, "unknown profile"))?;
        if stop && entry.summary.finished_at_ms.is_none() {
            entry.stop.send_replace(true);
        }
        Ok(entry.summary.clone())
    }
}

async fn sample(
    registry: &Registry,
    mut summary: Summary,
    duration: Duration,
    mut stop: watch::Receiver<bool>,
) -> Summary {
    let stop_at = Instant::now() + duration;
    let mut timer = interval(Duration::from_millis(summary.sampling_interval_ms));
    timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut samples: BTreeMap<String, Samples> = BTreeMap::new();
    loop {
        tokio::select! {
            biased;
            _ = stop.wait_for(|stop| *stop) => break,
            _ = sleep_until(stop_at) => break,
            _ = timer.tick() => {}
        }
        let lease = match registry.lease(&summary.runtime_id) {
            Ok(lease) => lease,
            Err(error) if error.code == ErrorCode::Busy => {
                summary.missed += 1;
                continue;
            }
            Err(error) => {
                summary.error = Some(error);
                break;
            }
        };
        if lease.info().connection_id != summary.connection_id {
            summary.error = Some(RuntimeError::new(
                ErrorCode::Disconnected,
                "runtime connection changed during profile",
            ));
            break;
        }
        // A metrics hook has the same deadline as any request. Do not cancel it
        // just to finish a profile: that would unnecessarily reconnect the game.
        let metrics = match lease.call(Command::Metrics).await {
            Ok(Data::Metrics(metrics)) => metrics,
            Err(error) => {
                summary.error = Some(error);
                break;
            }
            _ => {
                summary.error = Some(RuntimeError::new(
                    ErrorCode::Protocol,
                    "expected metrics result",
                ));
                break;
            }
        };
        summary.batches += 1;
        for (name, metric) in metrics.samples.into_iter().take(32) {
            if samples.len() == 32 && !samples.contains_key(&name) {
                continue;
            }
            let entry = samples.entry(name).or_insert_with(|| Samples {
                unit: metric.unit.clone(),
                source: metric.source,
                values: Vec::new(),
            });
            if metric.unit == entry.unit
                && metric.source == entry.source
                && metric.value.is_finite()
            {
                entry.values.push(metric.value);
            }
        }
    }
    for (name, mut sample) in samples {
        if let Some(distribution) = sample.distribution() {
            summary.metrics.insert(name, distribution);
        }
    }
    summary.finished_at_ms = Some(unix_ms());
    summary
}

impl Samples {
    fn distribution(&mut self) -> Option<Distribution> {
        self.values.sort_by(f64::total_cmp);
        let n = self.values.len();
        if n == 0 {
            return None;
        }
        let percentile = |p: usize| self.values[(n * p).div_ceil(100) - 1];
        Some(Distribution {
            unit: self.unit.clone(),
            source: self.source,
            samples: n,
            min: self.values[0],
            p50: percentile(50),
            p95: percentile(95),
            p99: percentile(99),
            max: self.values[n - 1],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_percentiles_keep_source_and_unit() {
        let mut sample = Samples {
            unit: "ms".into(),
            source: MetricSource::Measured,
            values: (1..=100).rev().map(f64::from).collect(),
        };
        let summary = sample.distribution().unwrap();
        assert_eq!(
            (
                summary.min,
                summary.p50,
                summary.p95,
                summary.p99,
                summary.max
            ),
            (1.0, 50.0, 95.0, 99.0, 100.0)
        );
        assert_eq!(summary.source, MetricSource::Measured);
        assert_eq!(summary.unit, "ms");
    }
}
