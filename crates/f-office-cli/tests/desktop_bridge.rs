//! Integration tests for `foffice mcp`, `foffice edit`, and `foffice redline` talking to the
//! user-only desktop GUI Unix socket bridge (`agent.sock`).

#![cfg(unix)]

use std::error::Error;
use std::fs;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

static SEQ: AtomicU64 = AtomicU64::new(1);

fn field_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn private_temp_dir(label: &str) -> TestResult<PathBuf> {
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "foffice-bridge-int-{label}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    Ok(dir)
}

fn read_json_line(reader: &mut BufReader<ChildStdout>) -> TestResult<Value> {
    let mut line = String::new();
    let n = reader.read_line(&mut line)?;
    assert!(n > 0, "unexpected EOF on foffice mcp stdout");
    Ok(serde_json::from_str(line.trim())?)
}

fn send_json_line(stdin: &mut ChildStdin, value: &Value) -> TestResult {
    let encoded = serde_json::to_string(value)?;
    writeln!(stdin, "{encoded}")?;
    stdin.flush()?;
    Ok(())
}

fn bind_private_socket(sock: &Path) -> TestResult<UnixListener> {
    let listener = UnixListener::bind(sock)?;
    fs::set_permissions(sock, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

fn assert_same_path(reported: Option<&str>, expected: &Path) -> TestResult {
    let reported_str = reported.ok_or_else(|| io::Error::other("missing activity path"))?;
    let reported_path = PathBuf::from(reported_str);
    assert_eq!(
        fs::canonicalize(&reported_path).unwrap_or(reported_path),
        fs::canonicalize(expected).unwrap_or_else(|_| expected.to_path_buf())
    );
    Ok(())
}

fn spawn_persistent_reader(
    listener: UnixListener,
) -> (mpsc::Receiver<Option<Value>>, std::thread::JoinHandle<()>) {
    let (ev_tx, ev_rx) = mpsc::channel::<Option<Value>>();
    let handle = std::thread::spawn(move || {
        let Ok((stream, _)) = listener.accept() else {
            return;
        };
        let mut reader = BufReader::new(stream);
        loop {
            let mut line = String::new();
            let Ok(n) = reader.read_line(&mut line) else {
                break;
            };
            if n == 0 {
                let _ = ev_tx.send(None);
                break;
            }
            if let Ok(val) = serde_json::from_str::<Value>(line.trim()) {
                let _ = ev_tx.send(Some(val));
            }
        }
    });
    (ev_rx, handle)
}

fn recv_event(rx: &mpsc::Receiver<Option<Value>>) -> TestResult<Value> {
    rx.recv_timeout(Duration::from_secs(5))?
        .ok_or_else(|| io::Error::other("unexpected EOF from desktop socket").into())
}

fn initialize_mcp_client(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    ev_rx: &mpsc::Receiver<Option<Value>>,
    child_pid: u32,
) -> TestResult<String> {
    send_json_line(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "claude-code", "version": "2.1.0" }
            }
        }),
    )?;
    let init = read_json_line(stdout)?;
    assert_eq!(
        init.pointer("/result/serverInfo/name")
            .and_then(Value::as_str),
        Some("foffice")
    );
    let hello = recv_event(ev_rx)?;
    assert_eq!(field_str(&hello, "type"), Some("hello"));
    assert_eq!(field_str(&hello, "name"), Some("claude-code"));
    assert_eq!(field_str(&hello, "version"), Some("2.1.0"));
    assert_eq!(
        hello.get("pid").and_then(Value::as_u64),
        Some(u64::from(child_pid))
    );
    let agent_id = field_str(&hello, "agent_id")
        .ok_or_else(|| io::Error::other("missing agent_id"))?
        .to_owned();
    send_json_line(
        stdin,
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )?;
    Ok(agent_id)
}

fn call_mcp_new_and_assert_activities(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    ev_rx: &mpsc::Receiver<Option<Value>>,
    agent_id: &str,
    out_docx: &Path,
) -> TestResult {
    send_json_line(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "new",
                "arguments": { "file": out_docx.to_string_lossy() }
            }
        }),
    )?;
    let call_resp = read_json_line(stdout)?;
    assert_eq!(call_resp.get("id").and_then(Value::as_u64), Some(2));
    assert_ne!(
        call_resp
            .pointer("/result/isError")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert!(out_docx.is_file());

    let running = recv_event(ev_rx)?;
    assert_eq!(
        (
            field_str(&running, "type"),
            field_str(&running, "agent_id"),
            field_str(&running, "tool"),
            field_str(&running, "state"),
        ),
        (
            Some("activity"),
            Some(agent_id),
            Some("new"),
            Some("running")
        )
    );
    let done = recv_event(ev_rx)?;
    assert_eq!(
        (
            field_str(&done, "type"),
            field_str(&done, "agent_id"),
            field_str(&done, "tool"),
            field_str(&done, "state"),
        ),
        (Some("activity"), Some(agent_id), Some("new"), Some("done"))
    );
    assert_same_path(field_str(&done, "path"), out_docx)
}

#[test]
fn foffice_mcp_streams_hello_activity_and_disconnect_eof_to_desktop_socket() -> TestResult {
    let dir = private_temp_dir("mcp")?;
    let sock = dir.join("agent.sock");
    let out_docx = dir.join("created.docx");
    let (ev_rx, server) = spawn_persistent_reader(bind_private_socket(&sock)?);

    let mut child = Command::new(env!("CARGO_BIN_EXE_foffice"))
        .args(["mcp", "--standalone"])
        .env("F_OFFICE_AGENT_SOCKET", &sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("stdin"))?;
    let mut stdout = BufReader::new(
        child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("stdout"))?,
    );

    let agent_id = initialize_mcp_client(&mut stdin, &mut stdout, &ev_rx, child.id())?;
    call_mcp_new_and_assert_activities(&mut stdin, &mut stdout, &ev_rx, &agent_id, &out_docx)?;

    drop(stdin);
    assert!(child.wait()?.success());
    assert!(ev_rx.recv_timeout(Duration::from_secs(5))?.is_none());
    let _ = server.join();
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

fn spawn_ping_collector(
    listener: UnixListener,
    count: usize,
) -> (mpsc::Receiver<Value>, std::thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel::<Value>();
    let handle = std::thread::spawn(move || {
        for _ in 0..count {
            let Ok((stream, _)) = listener.accept() else {
                break;
            };
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_ok_and(|n| n > 0)
                && let Ok(val) = serde_json::from_str::<Value>(line.trim())
            {
                let _ = tx.send(val);
            }
        }
    });
    (rx, handle)
}

fn run_edit_and_assert_ping(
    bin: &str,
    sock: &Path,
    doc_a: &Path,
    doc_b: &Path,
    rx: &mpsc::Receiver<Value>,
) -> TestResult {
    let mut edit_child = Command::new(bin)
        .args([
            "edit",
            &doc_a.to_string_lossy(),
            "-",
            "--out",
            &doc_b.to_string_lossy(),
        ])
        .env("F_OFFICE_AGENT_SOCKET", sock)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = edit_child.stdin.take() {
        write!(
            stdin,
            r#"[{{"op":"add","at":"p1","pos":"after","value":"<w:p><w:r><w:t>Edited by CLI</w:t></w:r></w:p>"}}]"#
        )?;
    }
    let output = edit_child.wait_with_output()?;
    assert!(
        output.status.success(),
        "foffice edit failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ping = rx.recv_timeout(Duration::from_secs(5))?;
    assert_eq!(
        (
            field_str(&ping, "type"),
            field_str(&ping, "tool"),
            field_str(&ping, "state"),
        ),
        (Some("activity"), Some("edit"), Some("done"))
    );
    assert_same_path(field_str(&ping, "path"), doc_b)
}

fn run_redline_and_assert_ping(
    bin: &str,
    sock: &Path,
    doc_a: &Path,
    doc_b: &Path,
    redline_out: &Path,
    rx: &mpsc::Receiver<Value>,
) -> TestResult {
    let status = Command::new(bin)
        .args([
            "redline",
            &doc_a.to_string_lossy(),
            &doc_b.to_string_lossy(),
            "--out",
            &redline_out.to_string_lossy(),
            "--author",
            "Agent",
        ])
        .env("F_OFFICE_AGENT_SOCKET", sock)
        .stdout(Stdio::null())
        .status()?;
    assert!(status.success());
    let ping = rx.recv_timeout(Duration::from_secs(5))?;
    assert_eq!(
        (
            field_str(&ping, "type"),
            field_str(&ping, "tool"),
            field_str(&ping, "state"),
        ),
        (Some("activity"), Some("redline"), Some("done"))
    );
    assert_same_path(field_str(&ping, "path"), redline_out)
}

#[test]
fn foffice_edit_and_redline_send_oneshot_done_reload_ping() -> TestResult {
    let dir = private_temp_dir("oneshot-cli")?;
    let sock = dir.join("agent.sock");
    let doc_a = dir.join("a.docx");
    let doc_b = dir.join("b.docx");
    let redline_out = dir.join("diff.docx");
    let bin = env!("CARGO_BIN_EXE_foffice");

    assert!(
        Command::new(bin)
            .args(["new", &doc_a.to_string_lossy()])
            .env("F_OFFICE_AGENT_SOCKET", &sock)
            .status()?
            .success()
    );

    let (rx, server) = spawn_ping_collector(bind_private_socket(&sock)?, 2);
    run_edit_and_assert_ping(bin, &sock, &doc_a, &doc_b, &rx)?;
    run_redline_and_assert_ping(bin, &sock, &doc_a, &doc_b, &redline_out, &rx)?;

    let _ = server.join();
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}
