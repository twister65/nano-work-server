use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

struct Server(Option<Child>);

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn rpc(addr: SocketAddr, value: Value) -> Value {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
    let body = value.to_string();
    write!(
        stream,
        "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200 "), "RPC failed: {}", response);
    serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap()
}

#[test]
fn rpc_work_operations_do_not_log_roots() {
    // Use a CPU worker, a synthetic root, and a deliberately low difficulty.
    // No wallet, GPU hardware, or network connection beyond loopback is needed.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);

    let child = Command::new(env!("CARGO_BIN_EXE_nano-work-server"))
        .args(["--cpu-threads", "1", "--listen-address"])
        .arg(addr.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut server = Server(Some(child));
    let deadline = Instant::now() + Duration::from_secs(5);
    while TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err() {
        assert!(Instant::now() < deadline, "Server did not start");
        assert!(
            server.0.as_mut().unwrap().try_wait().unwrap().is_none(),
            "Server exited before startup"
        );
        thread::sleep(Duration::from_millis(50));
    }

    let root = "ab".repeat(32);
    let generated = rpc(addr, json!({
        "action": "work_generate", "hash": &root, "difficulty": "1"
    }));
    let work = generated["work"].as_str().expect("work result is missing");
    assert_eq!(work.len(), 16);
    assert!(generated["difficulty"].is_string());
    assert!(generated["multiplier"].is_string());
    let validated = rpc(addr, json!({
        "action": "work_validate", "hash": &root, "work": work, "difficulty": "1"
    }));
    assert_eq!(validated["valid"], "1");
    assert_eq!(rpc(addr, json!({"action": "work_cancel", "hash": &root})), json!({}));

    let mut child = server.0.take().unwrap();
    child.kill().unwrap();
    let output = child.wait_with_output().unwrap();
    let logs = format!(
        "{}\n{}", String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!logs.to_lowercase().contains(&root), "Root leaked into logs");
    assert!(!logs.to_lowercase().contains(&work.to_lowercase()), "Work leaked into logs");
    assert!(logs.contains("Work generated in "));
    assert!(logs.contains("ms for difficulty 1"));
    assert!(logs.contains("Work validation requested"));
    assert!(logs.contains("Work cancellation requested"));
}
