use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::Value;

struct Server {
    child: Child,
    port: u16,
    otlp_port: u16,
    data: PathBuf,
    logs: Receiver<String>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("hoshizora-{name}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn serve(project: &Path) -> Server {
    let data = scratch("data");
    let port = free_port();
    let otlp_port = free_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_hoshizora"))
        .arg("serve")
        .arg("--data-dir")
        .arg(&data)
        .args(["--port", &port.to_string()])
        .args(["--otlp-port", &otlp_port.to_string()])
        .args(["--refresh-interval", "0"])
        .arg("--project")
        .arg(project)
        .env("RUST_LOG", "info")
        .env("NO_COLOR", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, logs) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    Server {
        child,
        port,
        otlp_port,
        data,
        logs,
    }
}

fn http(port: u16, method: &str, path: &str) -> Option<Value> {
    serde_json::from_str(&http_raw(port, method, path)?.1).ok()
}

fn http_raw(port: u16, method: &str, path: &str) -> Option<(u16, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    let (head, body) = response.split_once("\r\n\r\n")?;
    let status = head.split(' ').nth(1)?.parse().ok()?;
    Some((status, body.to_string()))
}

fn project(server: &Server) -> Option<Value> {
    http(server.port, "GET", "/api/projects")?
        .as_array()?
        .first()
        .cloned()
}

/// Rechecks the project each time the server logs a line: every status change is logged.
fn wait_until(server: &Server, done: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(p) = project(server).filter(|p| done(p)) {
            return p;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        match server.logs.recv_timeout(left) {
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => panic!("timed out, last: {:?}", project(server)),
            Err(RecvTimeoutError::Disconnected) => panic!("server exited"),
        }
    }
}

fn settled(p: &Value) -> bool {
    matches!(p["status"].as_str(), Some("ready" | "failed"))
}

#[test]
fn serve_indexes_and_reindexes_through_the_child_indexer() {
    let src = scratch("src");
    std::fs::create_dir_all(src.join("src")).unwrap();
    std::fs::write(src.join("src/lib.rs"), "pub fn alpha() {}\n").unwrap();
    let server = serve(&src);

    let first = wait_until(&server, settled);
    assert_eq!(first["status"], "ready", "{first}");
    let id = first["id"].as_str().unwrap().to_string();
    let nodes = first["nodes"].as_u64().unwrap();
    assert!(nodes > 0);

    let otlp = |method, path| http_raw(server.otlp_port, method, path).map(|(status, _)| status);
    assert_eq!(otlp("GET", "/api/projects"), Some(404));
    assert_eq!(otlp("POST", "/api/purge"), Some(404));
    assert_eq!(otlp("POST", "/v1/traces"), Some(200));

    std::fs::write(
        src.join("src/lib.rs"),
        "pub fn alpha() {}\npub fn beta() {}\n",
    )
    .unwrap();
    http(server.port, "POST", &format!("/api/projects/{id}/reindex")).unwrap();
    let second = wait_until(&server, |p| {
        settled(p) && p["nodes"].as_u64() != Some(nodes)
    });
    assert_eq!(second["status"], "ready", "{second}");
    assert!(second["nodes"].as_u64().unwrap() > nodes);

    let graphs: Vec<_> = std::fs::read_dir(server.data.join("graphs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(graphs, vec![format!("{id}.json")]);

    std::fs::remove_dir_all(&src).unwrap();
    http(server.port, "POST", &format!("/api/projects/{id}/reindex")).unwrap();
    let failed = wait_until(&server, |p| p["status"] == "failed");
    let error = failed["error"].as_str().unwrap();
    assert!(error.starts_with("indexer exit status"), "{error}");
    assert!(error.contains(&src.display().to_string()), "{error}");
}
