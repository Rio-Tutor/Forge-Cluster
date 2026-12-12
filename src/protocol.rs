use serde::{Deserialize, Serialize};

use crate::hardware::HardwareInfo;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum Message {
    RunTask(TaskRequest),
    TaskResult(TaskResponse),
    TaskError(TaskError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerRegistration {
    pub worker_id: String,
    pub worker_name: String,
    pub task_address: String,
    #[serde(default)]
    pub benchmark_score: u64,
    pub hardware: HardwareInfo,
}

impl WorkerRegistration {
    /// Validate a registration received from the network.
    ///
    /// `task_address` is checked leniently as `host:port` (host may be an
    /// IP or a hostname, matching what `TcpStream::connect` accepts) with
    /// a non-zero port. Identity fields must be non-empty after trimming.
    pub fn validate(&self) -> Result<(), String> {
        if self.worker_id.trim().is_empty() {
            return Err("worker_id must not be empty".into());
        }
        if self.worker_name.trim().is_empty() {
            return Err("worker_name must not be empty".into());
        }
        let task_address = self.task_address.trim();
        let Some((host, port)) = task_address.rsplit_once(':') else {
            return Err(format!(
                "task_address must be in host:port form, got {task_address:?}"
            ));
        };
        if host.trim().is_empty() {
            return Err("task_address host must not be empty".into());
        }
        match port.parse::<u16>() {
            Ok(0) => return Err("task_address port must not be 0".into()),
            Ok(_) => {}
            Err(_) => {
                return Err(format!(
                    "task_address port must be a valid u16, got {port:?}"
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerHeartbeat {
    pub kind: String,
    pub worker_id: String,
    #[serde(default)]
    pub hardware: Option<HardwareInfo>,
}

impl WorkerHeartbeat {
    pub fn new(worker_id: impl Into<String>, hardware: HardwareInfo) -> Self {
        Self { kind: "heartbeat".into(), worker_id: worker_id.into(), hardware: Some(hardware) }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RegistrationResponse {
    pub accepted: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRequest {
    pub task_id: u64,
    pub operation: Operation,
}

impl TaskRequest {
    pub fn validate(&self) -> Result<(), String> {
        self.operation.validate()
    }
}

impl Operation {
    /// Reject operations that can never succeed, before dispatch.
    /// This mirrors (but does not replace) the compute backend's own
    /// range/overflow checks.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Operation::Add { .. } | Operation::Multiply { .. } => Ok(()),
            Operation::SumSquares { start, end } => {
                if *start < 0 {
                    return Err("SumSquares start must not be negative".into());
                }
                if end < start {
                    return Err("SumSquares end must be >= start".into());
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Operation {
    Add { a: i64, b: i64 },
    Multiply { a: i64, b: i64 },
    SumSquares { start: i64, end: i64 },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TaskError {
    pub task_id: u64,
    pub worker: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskResponse {
    pub task_id: u64,
    pub result: i64,
    pub worker: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::HardwareInfo;

    fn hardware() -> HardwareInfo {
        HardwareInfo {
            operating_system: "Linux".into(),
            device_model: None,
            cpu_model: Some("Test CPU".into()),
            soc_model: None,
            android_version: None,
            architecture: "x86_64".into(),
            logical_cores: 4,
            cpu_usage_percent: None,
            cpu_clusters: Vec::new(),
            total_ram_mb: Some(16384),
            available_ram_mb: None,
            gpu_model: None,
            gpu_egl: None,
            gpu_vulkan: None,
        }
    }

    fn registration() -> WorkerRegistration {
        WorkerRegistration {
            worker_id: "w1".into(),
            worker_name: "Worker One".into(),
            task_address: "192.0.2.10:7878".into(),
            benchmark_score: 1000,
            hardware: hardware(),
        }
    }

    #[test]
    fn valid_registration_passes() {
        assert!(registration().validate().is_ok());
    }

    #[test]
    fn registration_rejects_empty_identity_fields() {
        for mutate in [
            (|r: &mut WorkerRegistration| r.worker_id = "  ".into())
                as fn(&mut WorkerRegistration),
            (|r| r.worker_name = String::new()),
        ] {
            let mut reg = registration();
            mutate(&mut reg);
            assert!(reg.validate().is_err());
        }
    }

    #[test]
    fn registration_rejects_malformed_task_addresses() {
        for address in ["", "no-port", ":7878", "host:0", "host:notaport", "host:"] {
            let mut reg = registration();
            reg.task_address = address.into();
            assert!(reg.validate().is_err(), "address {address:?} must fail");
        }
        // Hostnames remain acceptable, matching TcpStream::connect.
        let mut reg = registration();
        reg.task_address = "my-pc.lan:7878".into();
        assert!(reg.validate().is_ok());
    }

    #[test]
    fn operation_validation_rejects_bad_sum_squares_range() {
        assert!(Operation::SumSquares { start: -1, end: 3 }.validate().is_err());
        assert!(Operation::SumSquares { start: 4, end: 3 }.validate().is_err());
        assert!(Operation::SumSquares { start: 0, end: 0 }.validate().is_ok());
        assert!(Operation::Add { a: i64::MAX, b: 1 }.validate().is_ok());
    }

    #[test]
    fn old_registration_json_without_newer_fields_still_decodes() {
        // benchmark_score and most hardware fields absent (older worker).
        let json = r#"{
            "worker_id": "old-1",
            "worker_name": "Old Worker",
            "task_address": "192.0.2.20:7878",
            "hardware": { "cpu_model": "Old CPU" }
        }"#;
        let reg: WorkerRegistration = serde_json::from_str(json).unwrap();
        assert_eq!(reg.benchmark_score, 0);
        assert_eq!(reg.hardware.logical_cores, 0);
        assert!(reg.hardware.cpu_clusters.is_empty());
        assert!(reg.validate().is_ok());
    }

    #[test]
    fn task_message_round_trips() {
        let message = Message::RunTask(TaskRequest {
            task_id: 7,
            operation: Operation::SumSquares { start: 1, end: 10 },
        });
        let encoded = serde_json::to_string(&message).unwrap();
        match serde_json::from_str::<Message>(&encoded).unwrap() {
            Message::RunTask(task) => assert_eq!(task.task_id, 7),
            other => panic!("unexpected message: {other:?}"),
        }
    }
}
