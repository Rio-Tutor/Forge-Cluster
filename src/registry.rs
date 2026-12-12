use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use crate::protocol::WorkerRegistration;

struct RegisteredWorker {
    registration: WorkerRegistration,
    last_seen: Instant,
}

/// Point-in-time view of a worker with its liveness age, for diagnostics
/// such as the master console's `list` command.
#[derive(Debug, Clone)]
pub struct WorkerSnapshot {
    pub registration: WorkerRegistration,
    pub last_seen_age: Duration,
}

/// In-memory worker registry, keyed by worker ID and iterated in
/// worker-ID order so scheduling input is deterministic between runs.
#[derive(Default)]
pub struct DeviceRegistry {
    workers: BTreeMap<String, RegisteredWorker>,
}

impl DeviceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or replace a worker. A registration whose task address is
    /// already held under a different ID replaces that entry: the same
    /// device restarting with a new ID must not be scheduled twice.
    pub fn register_or_update(&mut self, worker: WorkerRegistration) {
        let id = worker.worker_id.clone();
        let task_address = worker.task_address.clone();
        let duplicates: Vec<String> = self
            .workers
            .iter()
            .filter(|(other_id, other)| {
                **other_id != id && other.registration.task_address == task_address
            })
            .map(|(other_id, _)| other_id.clone())
            .collect();
        for duplicate in duplicates {
            self.workers.remove(&duplicate);
        }
        self.workers.insert(
            id,
            RegisteredWorker {
                registration: worker,
                last_seen: Instant::now(),
            },
        );
    }

    /// Record a heartbeat. Returns `false` when the ID is unknown, in
    /// which case the worker must re-register.
    pub fn heartbeat(&mut self, worker_id: &str) -> bool {
        self.heartbeat_with_hardware(worker_id, None)
    }

    pub fn heartbeat_with_hardware(
        &mut self,
        worker_id: &str,
        hardware: Option<crate::hardware::HardwareInfo>,
    ) -> bool {
        if let Some(worker) = self.workers.get_mut(worker_id) {
            worker.last_seen = Instant::now();
            if let Some(hardware) = hardware {
                worker.registration.hardware = hardware;
            }
            true
        } else {
            false
        }
    }

    pub fn unregister(&mut self, worker_id: &str) -> bool {
        self.workers.remove(worker_id).is_some()
    }

    pub fn contains(&self, worker_id: &str) -> bool {
        self.workers.contains_key(worker_id)
    }

    /// Remove workers not seen within `timeout`; returns their IDs.
    pub fn remove_stale(&mut self, timeout: Duration) -> Vec<String> {
        let now = Instant::now();
        let stale: Vec<String> = self
            .workers
            .iter()
            .filter(|(_, worker)| now.duration_since(worker.last_seen) > timeout)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &stale {
            self.workers.remove(id);
        }
        stale
    }

    pub fn count(&self) -> usize {
        self.workers.len()
    }

    /// All registrations, sorted by worker ID.
    pub fn get_all(&self) -> Vec<WorkerRegistration> {
        self.workers
            .values()
            .map(|w| w.registration.clone())
            .collect()
    }

    pub fn get_worker_addresses(&self) -> Vec<String> {
        self.workers
            .values()
            .map(|w| w.registration.task_address.clone())
            .collect()
    }

    /// Registrations with liveness ages, sorted by worker ID.
    pub fn snapshot(&self) -> Vec<WorkerSnapshot> {
        let now = Instant::now();
        self.workers
            .values()
            .map(|w| WorkerSnapshot {
                registration: w.registration.clone(),
                last_seen_age: now.duration_since(w.last_seen),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::HardwareInfo;

    fn worker(id: &str, address: &str) -> WorkerRegistration {
        WorkerRegistration {
            worker_id: id.into(),
            worker_name: format!("Worker {id}"),
            task_address: address.into(),
            benchmark_score: 100,
            hardware: HardwareInfo {
                operating_system: "Linux".into(),
                device_model: None,
                cpu_model: Some("Test CPU".into()),
                soc_model: None,
                android_version: None,
                architecture: "x86_64".into(),
                logical_cores: 4,
                cpu_usage_percent: None,
                cpu_clusters: Vec::new(),
                total_ram_mb: None,
                available_ram_mb: None,
                gpu_model: None,
                gpu_egl: None,
                gpu_vulkan: None,
            },
        }
    }

    #[test]
    fn registers_and_reports_count() {
        let mut registry = DeviceRegistry::new();
        registry.register_or_update(worker("b", "192.0.2.2:7878"));
        registry.register_or_update(worker("a", "192.0.2.1:7878"));
        assert_eq!(registry.count(), 2);
        assert!(registry.contains("a"));
        // Deterministic (sorted) order regardless of insertion order.
        let ids: Vec<String> = registry.get_all().iter().map(|w| w.worker_id.clone()).collect();
        assert_eq!(ids, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn reregistering_same_id_updates_in_place() {
        let mut registry = DeviceRegistry::new();
        registry.register_or_update(worker("w1", "192.0.2.1:7878"));
        let mut updated = worker("w1", "192.0.2.9:7878");
        updated.worker_name = "Renamed".into();
        registry.register_or_update(updated);
        assert_eq!(registry.count(), 1);
        assert_eq!(registry.get_all()[0].task_address, "192.0.2.9:7878");
    }

    #[test]
    fn same_address_under_new_id_replaces_old_entry() {
        let mut registry = DeviceRegistry::new();
        registry.register_or_update(worker("old-id", "192.0.2.1:7878"));
        registry.register_or_update(worker("new-id", "192.0.2.1:7878"));
        assert_eq!(registry.count(), 1);
        assert!(!registry.contains("old-id"));
        assert!(!registry.heartbeat("old-id"));
        assert!(registry.contains("new-id"));
    }

    #[test]
    fn heartbeat_only_succeeds_for_known_workers() {
        let mut registry = DeviceRegistry::new();
        assert!(!registry.heartbeat("ghost"));
        registry.register_or_update(worker("w1", "192.0.2.1:7878"));
        assert!(registry.heartbeat("w1"));
    }

    #[test]
    fn stale_workers_are_expired_and_reported() {
        let mut registry = DeviceRegistry::new();
        registry.register_or_update(worker("w1", "192.0.2.1:7878"));
        assert!(registry.remove_stale(Duration::from_secs(60)).is_empty());
        std::thread::sleep(Duration::from_millis(15));
        assert!(registry.remove_stale(Duration::from_secs(60)).is_empty());
        let removed = registry.remove_stale(Duration::from_millis(5));
        assert_eq!(removed, vec!["w1".to_string()]);
        assert_eq!(registry.count(), 0);
    }

    #[test]
    fn unregister_removes_worker_once() {
        let mut registry = DeviceRegistry::new();
        registry.register_or_update(worker("w1", "192.0.2.1:7878"));
        assert!(registry.unregister("w1"));
        assert!(!registry.unregister("w1"));
        assert_eq!(registry.count(), 0);
    }

    #[test]
    fn snapshot_carries_age_and_registration() {
        let mut registry = DeviceRegistry::new();
        registry.register_or_update(worker("w1", "192.0.2.1:7878"));
        let snapshot = registry.snapshot();
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot[0].registration.worker_id, "w1");
        assert!(snapshot[0].last_seen_age < Duration::from_secs(5));
    }
}
