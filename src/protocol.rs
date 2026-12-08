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
