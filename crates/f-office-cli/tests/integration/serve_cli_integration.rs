//! End-to-end subprocess tests for `foffice serve` and `foffice open`: auto-spawn, session reuse,
//! `0600` `server.json`, watcher live reload on disk change, and graceful `SIGTERM` cleanup.

#![cfg(feature = "serve")]

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use f_office::{BlankDocument, edit};
use serde_json::{Value, json};

fn foffice_bin() -> &'static str {
    env!("CARGO_BIN_EXE_foffice")
}

fn make_docx(path: &Path, heading: &str) -> Result<(), Box<dyn std::error::Error>> {
    let blank = f_office::blank_document(&BlankDocument::default())?;
    let ops_json = json!([
        {
            "op": "replace",
            "at": "w:document/w:body/w:p[1]",
            "expect": "<w:p/>",
            "value": format!("<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>{heading}</w:t></w:r></w:p>")
        }
    ]);
    let limits = edit::EditLimits::default();
    let parsed = edit::parse(
        ops_json.to_string().as_bytes(),
        &limits,
        &edit::ListContext::default(),
    )?;
    let edited = edit::apply(
        &blank,
        &[],
        &parsed.operations,
        f_office::Target::default(),
        &edit::EditOptions::with_limits(limits),
    )?;
    std::fs::write(path, &edited.value.docx)?;
    Ok(())
}

fn kill_pid(pid: u32) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status();
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .status();
    }
}

struct ServerReaper(Option<u32>);
impl Drop for ServerReaper {
    fn drop(&mut self) {
        if let Some(pid) = self.0.take() {
            kill_pid(pid);
        }
    }
}

fn run_open_cmd(
    runtime_dir: &Path,
    cache_dir: &Path,
    args: &[&str],
) -> Result<Value, Box<dyn std::error::Error>> {
    let out = Command::new(foffice_bin())
        .args(args)
        .env("FOFFICE_RUNTIME_DIR", runtime_dir)
        .env("FOFFICE_CACHE_DIR", cache_dir)
        .env("FOFFICE_NO_AUTO_UPDATE", "1")
        .output()?;
    if !out.status.success() {
        return Err(format!(
            "foffice open failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}

fn fetch_rev(url: &str, doc_id: &str, token: &str) -> Result<String, Box<dyn std::error::Error>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    let mut resp = agent
        .get(&format!("{url}/api/docs/{doc_id}/meta"))
        .header("Authorization", &format!("Bearer {token}"))
        .call()?;
    let val: Value = resp.body_mut().read_json()?;
    Ok(val
        .get("rev")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned())
}

fn wait_for_rev_change(url: &str, doc_id: &str, token: &str, before: &str) -> bool {
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(200));
        if fetch_rev(url, doc_id, token).is_ok_and(|rev| rev != before) {
            return true;
        }
    }
    false
}

fn wait_for_file_removed(path: &Path) -> bool {
    for _ in 0..25 {
        if !path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    !path.exists()
}

#[cfg(unix)]
fn assert_mode_0600(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = std::fs::metadata(path).map_or(0, |m| m.permissions().mode() & 0o777);
    assert_eq!(mode, 0o600, "server.json must have 0600 permissions");
}

#[cfg(not(unix))]
fn assert_mode_0600(_path: &Path) {}

#[test]
fn open_auto_spawns_reuses_session_watches_disk_and_shuts_down_cleanly() {
    let tmp = tempfile::tempdir().expect("tmp");
    let runtime_dir = tmp.path().join("runtime");
    let cache_dir = tmp.path().join("cache");
    let docs_dir = tmp.path().join("docs");
    std::fs::create_dir_all(&docs_dir).expect("mkdir");
    let doc1 = docs_dir.join("one.docx");
    let doc2 = docs_dir.join("two.docx");
    make_docx(&doc1, "Alpha One").expect("doc1");
    make_docx(&doc2, "Beta Two").expect("doc2");

    let session = format!("it-{}", std::process::id());
    let first = run_open_cmd(
        &runtime_dir,
        &cache_dir,
        &[
            "open",
            doc1.to_str().expect("p"),
            "--session",
            &session,
            "--port",
            "0",
            "--no-browser",
            "--format",
            "json",
        ],
    )
    .expect("first open");
    assert_eq!(first["reused_server"], false);
    let url = first["url"].as_str().expect("url").to_owned();
    let doc1_id = first["opened"][0].as_str().expect("id").to_owned();

    let server_json_path = runtime_dir
        .join("sessions")
        .join(&session)
        .join("server.json");
    assert!(server_json_path.exists());
    assert_mode_0600(&server_json_path);
    let rec: Value =
        serde_json::from_slice(&std::fs::read(&server_json_path).expect("read")).expect("json");
    let pid = u32::try_from(rec["pid"].as_u64().expect("pid")).expect("u32");
    let token = rec["token"].as_str().expect("token").to_owned();
    let _reaper = ServerReaper(Some(pid));

    let second = run_open_cmd(
        &runtime_dir,
        &cache_dir,
        &[
            "open",
            doc2.to_str().expect("p"),
            docs_dir.to_str().expect("d"),
            "--session",
            &session,
            "--no-browser",
            "--format",
            "json",
        ],
    )
    .expect("second open");
    assert_eq!(second["reused_server"], true);
    assert_eq!(second["url"], url);
    assert_eq!(second["folders"].as_array().expect("f").len(), 1);

    let rev_before = fetch_rev(&url, &doc1_id, &token).expect("rev_before");
    std::thread::sleep(Duration::from_millis(600));
    make_docx(&doc1, "Alpha One Revised On Disk").expect("doc1 v2");
    assert!(
        wait_for_rev_change(&url, &doc1_id, &token, &rev_before),
        "watcher did not reload updated .docx"
    );

    kill_pid(pid);
    assert!(
        wait_for_file_removed(&server_json_path),
        "server.json should be cleaned up on graceful shutdown"
    );
}
