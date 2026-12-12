//! End-to-end cluster test: spawns the real `forge master` and
//! `forge worker` binaries on loopback with ephemeral ports, waits for
//! registration, runs a distributed sum-of-squares, and checks the
//! aggregated result and worker listing.

use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, channel},
    thread,
    time::{Duration, Instant},
};

struct Output {
    seen: Vec<String>,
    rx: Receiver<String>,
}

impl Output {
    fn wait_for(&mut self, needle: &str, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.seen.iter().any(|line| line.contains(needle)) {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            match self.rx.recv_timeout(remaining.min(Duration::from_millis(250))) {
                Ok(line) => self.seen.push(line),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return self.seen.iter().any(|line| line.contains(needle));
                }
            }
        }
    }

    fn dump(&self) -> String {
        self.seen.join("\n")
    }
}

struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn three_distinct_ports() -> (u16, u16, u16) {
    loop {
        let (a, b, c) = (free_port(), free_port(), free_port());
        if a != b && b != c && a != c {
            return (a, b, c);
        }
    }
}

fn spawn_output(child: &mut Child) -> Output {
    let (tx, rx) = channel::<String>();
    let stdout = child.stdout.take().expect("stdout piped");
    let stdout_tx = tx.clone();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let _ = stdout_tx.send(line.unwrap_or_default());
        }
    });
    let stderr = child.stderr.take().expect("stderr piped");
    thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let _ = tx.send(format!("[stderr] {}", line.unwrap_or_default()));
        }
    });
    Output {
        seen: Vec::new(),
        rx,
    }
}

fn write_line(stdin: &mut ChildStdin, line: &str) {
    writeln!(stdin, "{line}").unwrap();
    stdin.flush().unwrap();
}

#[test]
fn master_and_worker_complete_sum_squares_end_to_end() {
    let binary = env!("CARGO_BIN_EXE_forge");
    let (registration_port, master_task_port, worker_task_port) = three_distinct_ports();
    let registration = format!("127.0.0.1:{registration_port}");
    let master_task = format!("127.0.0.1:{master_task_port}");
    let worker_task = format!("127.0.0.1:{worker_task_port}");

    let mut master = Command::new(binary)
        .args(["master", &registration, &master_task])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn master");
    let mut master_stdin = master.stdin.take().unwrap();
    let mut master_output = spawn_output(&mut master);
    let mut master = KillOnDrop(master);

    assert!(
        master_output.wait_for("Worker registration listening at:", Duration::from_secs(30)),
        "master did not start listening; saw:\n{}",
        master_output.dump()
    );

    let mut worker = Command::new(binary)
        .args(["worker", &worker_task, &registration, &worker_task])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn worker");
    let worker_output = spawn_output(&mut worker);
    let _worker = KillOnDrop(worker);

    assert!(
        master_output.wait_for("WORKER REGISTRATION", Duration::from_secs(30)),
        "worker never registered with master; master saw:\n{}\nworker saw:\n{}",
        master_output.dump(),
        worker_output.dump()
    );

    write_line(&mut master_stdin, "sum-squares 1000 100");
    assert!(
        master_output.wait_for(
            "Sum of squares from 1 to 1000: 333833500",
            Duration::from_secs(60)
        ),
        "sum-squares did not produce the expected total; saw:\n{}",
        master_output.dump()
    );

    write_line(&mut master_stdin, "list");
    assert!(
        master_output.wait_for("REGISTERED WORKERS: 2", Duration::from_secs(15)),
        "expected master + worker in registry; saw:\n{}",
        master_output.dump()
    );

    write_line(&mut master_stdin, "quit");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match master.0.try_wait().unwrap() {
            Some(_) => break,
            None if Instant::now() < deadline => thread::sleep(Duration::from_millis(100)),
            None => panic!("master did not exit after quit; saw:\n{}", master_output.dump()),
        }
    }
}
