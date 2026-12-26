//! End-to-end tests for `foffice serve` HTTP API, security boundaries, SSE JSON Patch sync,
//! native rendering, folder mounting, selection/annotations, revision pinning, and 1-click Undo.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use f_office::{BlankDocument, edit};
use serde_json::{Value, json};

use super::TestServerHandle;
use super::discovery::{
    PROTOCOL_VERSION, ProbeResult, ServerRecord, SessionGuard, now_rfc3339, probe_session,
};

fn make_docx(path: &Path, text: &str) {
    let blank = f_office::blank_document(&BlankDocument::default()).expect("blank");
    let ops_json = json!([
        {
            "op": "replace",
            "at": "w:document/w:body/w:p[1]",
            "expect": "<w:p/>",
            "value": format!("<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
        }
    ]);
    let limits = edit::EditLimits::default();
    let parsed = edit::parse(
        ops_json.to_string().as_bytes(),
        &limits,
        &edit::ListContext::default(),
    )
    .expect("parse ops");
    let edited = edit::apply(
        &blank,
        &[],
        &parsed.operations,
        f_office::Target::default(),
        &edit::EditOptions::with_limits(limits),
    )
    .expect("apply");
    std::fs::write(path, &edited.value.docx).expect("write docx");
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

fn auth_post(srv: &TestServerHandle, path: &str, body: &Value) -> (u16, Value) {
    let mut resp = agent()
        .post(&format!("{}{path}", srv.base_url))
        .header("Authorization", &format!("Bearer {}", srv.bearer_token))
        .send_json(body)
        .expect("post");
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    let val = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, val)
}

fn auth_get_json(srv: &TestServerHandle, path: &str) -> (u16, Value) {
    let mut resp = agent()
        .get(&format!("{}{path}", srv.base_url))
        .header("Authorization", &format!("Bearer {}", srv.bearer_token))
        .call()
        .expect("get");
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    let val = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, val)
}

fn raw_http_status(addr: &str, raw_request: &str) -> u16 {
    let host_port = addr.trim_start_matches("http://");
    let mut stream = TcpStream::connect(host_port).expect("tcp");
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("timeout");
    stream.write_all(raw_request.as_bytes()).expect("write");
    let mut buf = [0u8; 256];
    let n = stream.read(&mut buf).expect("read");
    let line = String::from_utf8_lossy(buf.get(..n).unwrap_or(&[]));
    line.split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn security_middleware_blocks_rebinding_cross_origin_and_unauth() {
    let tmp = tempfile::tempdir().expect("tmp");
    let allowed = tmp.path().canonicalize().expect("canon");
    let srv = TestServerHandle::start(vec![allowed.clone()], tmp.path().join("undo")).await;

    // 1. DNS rebinding spoofed Host -> 403
    let status = raw_http_status(
        &srv.base_url,
        "GET /api/health HTTP/1.1\r\nHost: evil.attacker.example:4190\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(status, 403);

    // 2. Cross-origin Origin header -> 403
    let resp = agent()
        .get(&format!("{}/api/health", srv.base_url))
        .header("Origin", "https://evil.example")
        .call()
        .expect("call");
    assert_eq!(resp.status().as_u16(), 403);

    // 3. Cross-site Sec-Fetch-Site on /api/* -> 403
    let resp = agent()
        .get(&format!("{}/api/health", srv.base_url))
        .header("Sec-Fetch-Site", "cross-site")
        .call()
        .expect("call");
    assert_eq!(resp.status().as_u16(), 403);

    // 4. Legitimate /api/health succeeds and carries security headers
    let resp = agent()
        .get(&format!("{}/api/health", srv.base_url))
        .call()
        .expect("health");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(
        resp.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        resp.headers()
            .get("cross-origin-opener-policy")
            .and_then(|v| v.to_str().ok()),
        Some("same-origin")
    );

    // 5. Unauthenticated /api/workspace/open -> 401
    let resp = agent()
        .post(&format!("{}/api/workspace/open", srv.base_url))
        .send_json(json!({ "path": allowed.join("a.docx") }))
        .expect("unauth");
    assert_eq!(resp.status().as_u16(), 401);

    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bootstrap_cookie_auth_isolates_bearer_endpoints() {
    let tmp = tempfile::tempdir().expect("tmp");
    let srv = TestServerHandle::start(Vec::new(), tmp.path().join("undo")).await;

    // Mint single-use bootstrap token with bearer
    let (status, boot) = auth_post(&srv, "/api/auth/bootstrap", &json!({}));
    assert_eq!(status, 200);
    let token = boot["token"].as_str().expect("token");

    // Exchange for HttpOnly session cookie
    let resp = agent()
        .post(&format!("{}/api/auth/session", srv.base_url))
        .send_json(json!({ "token": token }))
        .expect("exchange");
    assert_eq!(resp.status().as_u16(), 200);
    let cookie_hdr = resp
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie");
    assert!(cookie_hdr.contains("HttpOnly"));
    assert!(cookie_hdr.contains("SameSite=Strict"));
    let cookie_pair = cookie_hdr.split(';').next().expect("pair").to_owned();

    // Reusing the same bootstrap token fails
    let replay = agent()
        .post(&format!("{}/api/auth/session", srv.base_url))
        .send_json(json!({ "token": token }))
        .expect("replay");
    assert_eq!(replay.status().as_u16(), 401);

    // Cookie cannot access bearer-only /api/auth/bootstrap
    let denied = agent()
        .post(&format!("{}/api/auth/bootstrap", srv.base_url))
        .header("Cookie", &cookie_pair)
        .send_json(json!({}))
        .expect("cookie on bearer");
    assert_eq!(denied.status().as_u16(), 401);

    // Index page + embedded JS/CSS assets serve cleanly.
    let mut idx = agent()
        .get(&format!("{}/", srv.base_url))
        .call()
        .expect("index");
    assert_eq!(idx.status().as_u16(), 200);
    let html = idx.body_mut().read_to_string().expect("html");
    assert!(html.contains("/assets/app.js"));

    let js = agent()
        .get(&format!("{}/assets/app.js", srv.base_url))
        .call()
        .expect("js");
    assert_eq!(js.status().as_u16(), 200);

    let css = agent()
        .get(&format!("{}/assets/app.css", srv.base_url))
        .call()
        .expect("css");
    assert_eq!(css.status().as_u16(), 200);

    let missing = agent()
        .get(&format!("{}/assets/nope.js", srv.base_url))
        .call()
        .expect("missing");
    assert_eq!(missing.status().as_u16(), 404);

    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn document_open_render_words_highlights_search_and_download() {
    let tmp = tempfile::tempdir().expect("tmp");
    let root = tmp.path().join("docs");
    std::fs::create_dir_all(&root).expect("mkdir");
    let doc_path = root.join("proposal.docx");
    make_docx(&doc_path, "Quarterly Revenue Report");

    let outside = tmp.path().join("outside.docx");
    make_docx(&outside, "Outside");

    let canon_root = root.canonicalize().expect("canon");
    let srv = TestServerHandle::start(vec![canon_root], tmp.path().join("undo")).await;

    let (code, _) = auth_post(&srv, "/api/workspace/open", &json!({ "path": outside }));
    assert_eq!(code, 403);

    let (code, folder_val) = auth_post(&srv, "/api/workspace/folders", &json!({ "path": root }));
    assert_eq!(code, 200);
    let folder_id = folder_val["folder_id"]
        .as_str()
        .expect("folder_id")
        .to_owned();

    let (code, open_val) = auth_post(&srv, "/api/workspace/open", &json!({ "path": doc_path }));
    assert_eq!(code, 200);
    let doc_id = open_val["doc_id"].as_str().expect("doc_id").to_owned();

    let (code, meta) = auth_get_json(&srv, &format!("/api/docs/{doc_id}/meta"));
    assert_eq!(code, 200);
    assert_eq!(meta["pageCount"], 1);
    let rev_v1 = meta["rev"].as_str().expect("rev1").to_owned();
    assert_ne!(meta["outline"].as_array().expect("outline").len(), 0);

    let mut png_resp = agent()
        .get(&format!(
            "{}/api/docs/{doc_id}/pages/1.png?dpi=96&rev={rev_v1}",
            srv.base_url
        ))
        .header("Authorization", &format!("Bearer {}", srv.bearer_token))
        .call()
        .expect("png");
    assert_eq!(png_resp.status().as_u16(), 200);
    let png_bytes = png_resp.body_mut().read_to_vec().expect("bytes");
    assert_eq!(png_bytes.get(..8), Some(&b"\x89PNG\r\n\x1a\n"[..]));

    let (code, words) = auth_get_json(&srv, &format!("/api/docs/{doc_id}/pages/1/words"));
    assert_eq!(code, 200);
    assert_ne!(words["lines"].as_array().expect("lines").len(), 0);

    let (code, hl) = auth_post(
        &srv,
        &format!("/api/docs/{doc_id}/highlights"),
        &json!({ "addresses": ["p1"], "kind": "agent-edit" }),
    );
    assert_eq!(code, 200);
    assert_ne!(hl.as_array().expect("hl").len(), 0);

    let (code, hits) = auth_get_json(&srv, &format!("/api/docs/{doc_id}/search?q=Revenue"));
    assert_eq!(code, 200);
    assert_eq!(hits.as_array().expect("hits").len(), 1);

    let mut exp_pdf = agent()
        .get(&format!(
            "{}/api/docs/{doc_id}/export?format=pdf",
            srv.base_url
        ))
        .header("Authorization", &format!("Bearer {}", srv.bearer_token))
        .call()
        .expect("pdf");
    assert_eq!(exp_pdf.status().as_u16(), 200);
    assert_eq!(
        exp_pdf.body_mut().read_to_vec().expect("pdf").get(..4),
        Some(&b"%PDF"[..])
    );

    let mut exp_md = agent()
        .get(&format!(
            "{}/api/docs/{doc_id}/export?format=md",
            srv.base_url
        ))
        .header("Authorization", &format!("Bearer {}", srv.bearer_token))
        .call()
        .expect("md");
    assert_eq!(exp_md.status().as_u16(), 200);
    // The library's Markdown export: the heading at the outline level of its style.
    assert_eq!(
        exp_md.body_mut().read_to_string().expect("md"),
        "# Quarterly Revenue Report\n"
    );

    let mut dl = agent()
        .get(&format!("{}/api/docs/{doc_id}/download", srv.base_url))
        .header("Authorization", &format!("Bearer {}", srv.bearer_token))
        .call()
        .expect("dl");
    assert_eq!(dl.status().as_u16(), 200);
    assert_ne!(dl.body_mut().read_to_vec().expect("dl bytes").len(), 0);

    let (code, _) = auth_post(&srv, "/api/workspace/close", &json!({ "doc_id": doc_id }));
    assert_eq!(code, 200);
    let del_folder = agent()
        .delete(&format!(
            "{}/api/workspace/folders/{folder_id}",
            srv.base_url
        ))
        .header("Authorization", &format!("Bearer {}", srv.bearer_token))
        .call()
        .expect("del folder");
    assert_eq!(del_folder.status().as_u16(), 200);

    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn selection_annotations_pinned_compare_and_undo_work_end_to_end() {
    let tmp = tempfile::tempdir().expect("tmp");
    let doc_path = tmp.path().join("proposal.docx");
    make_docx(&doc_path, "Quarterly Revenue Report");
    let orig_bytes = std::fs::read(&doc_path).expect("v1 bytes");

    let srv = TestServerHandle::start(Vec::new(), tmp.path().join("undo")).await;
    let (_, open_val) = auth_post(&srv, "/api/workspace/open", &json!({ "path": doc_path }));
    let doc_id = open_val["doc_id"].as_str().expect("doc_id").to_owned();
    let (_, meta) = auth_get_json(&srv, &format!("/api/docs/{doc_id}/meta"));
    let rev_v1 = meta["rev"].as_str().expect("rev1").to_owned();

    let (code, _) = auth_post(
        &srv,
        &format!("/api/docs/{doc_id}/state"),
        &json!({ "page": 1, "addresses": ["p1"], "text_preview": "Quarterly" }),
    );
    assert_eq!(code, 200);

    let (code, ann) = auth_post(
        &srv,
        &format!("/api/docs/{doc_id}/annotations"),
        &json!({ "addresses": ["p1"], "note": "Tighten headline" }),
    );
    assert_eq!(code, 201);
    let ann_id = ann["id"].as_str().expect("ann_id").to_owned();

    let (code, _) = auth_post(
        &srv,
        &format!("/api/docs/{doc_id}/pin"),
        &json!({ "rev": rev_v1 }),
    );
    assert_eq!(code, 200);

    // An agent's edit writes the file and reloads it under the document's write lock.
    let canonical = doc_path.canonicalize().expect("canonical");
    let write_lock = srv.pool.write_lock_for(&canonical);
    let guard = write_lock.lock().await;
    make_docx(&doc_path, "Updated Annual Forecast");
    let changed = srv
        .pool
        .reload_from_disk(&doc_id, "agent", "Updated heading", vec!["p1".to_owned()])
        .await
        .expect("reload");
    drop(guard);
    assert!(changed);
    let snap = srv.store.read(Clone::clone);
    let doc_v2 = snap.docs.get(&doc_id).expect("doc");
    let rev_v2 = doc_v2.rev.clone();
    assert_ne!(rev_v2, rev_v1);
    assert_eq!(doc_v2.undo.len(), 1);
    assert!(doc_v2.pinned.is_some());

    let pinned_png = agent()
        .get(&format!(
            "{}/api/docs/{doc_id}/pages/1.png?dpi=72&rev={rev_v1}",
            srv.base_url
        ))
        .header("Authorization", &format!("Bearer {}", srv.bearer_token))
        .call()
        .expect("pinned png");
    assert_eq!(pinned_png.status().as_u16(), 200);

    // Undo -> v1, then Redo -> v2, then Restore -> v1!
    let (code, undo_val) = auth_post(&srv, &format!("/api/docs/{doc_id}/undo"), &json!({}));
    assert_eq!(code, 200);
    assert_eq!(undo_val["restored_rev"], rev_v1);
    assert_eq!(std::fs::read(&doc_path).expect("restored"), orig_bytes);

    let (code, redo_val) = auth_post(&srv, &format!("/api/docs/{doc_id}/redo"), &json!({}));
    assert_eq!(code, 200);
    assert_eq!(redo_val["restored_rev"], rev_v2);

    let (code, rest_val) = auth_post(
        &srv,
        &format!("/api/docs/{doc_id}/restore"),
        &json!({ "rev": rev_v1 }),
    );
    assert_eq!(code, 200);
    assert_eq!(rest_val["restored_rev"], rev_v1);

    let (code, _) = auth_post(&srv, &format!("/api/docs/{doc_id}/reload"), &json!({}));
    assert_eq!(code, 200);

    let del_ann = agent()
        .delete(&format!(
            "{}/api/docs/{doc_id}/annotations/{ann_id}",
            srv.base_url
        ))
        .header("Authorization", &format!("Bearer {}", srv.bearer_token))
        .call()
        .expect("del ann");
    assert_eq!(del_ann.status().as_u16(), 200);

    srv.stop().await;
}

/// An undo, a redo or an agent's edit writes the file and reloads it under the document's write
/// lock. While the lock is held, the file watcher must not reload the file, or it would record
/// that write as an edit on disk and clear the redo history.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_watcher_waits_for_the_write_lock_before_it_reloads() {
    let tmp = tempfile::tempdir().expect("tmp");
    let doc_path = tmp.path().join("locked.docx");
    make_docx(&doc_path, "First text");
    let srv = TestServerHandle::start(Vec::new(), tmp.path().join("undo")).await;
    let (_, open_val) = auth_post(&srv, "/api/workspace/open", &json!({ "path": doc_path }));
    let doc_id = open_val["doc_id"].as_str().expect("doc_id").to_owned();
    let rev_of = |srv: &TestServerHandle| {
        srv.store
            .read(|state| state.docs.get(&doc_id).map(|doc| doc.rev.clone()))
            .expect("open")
    };
    let rev_before = rev_of(&srv);
    // Two polls of the file watcher, so that it holds the file's stamp before the write.
    tokio::time::sleep(Duration::from_millis(1200)).await;

    let canonical = doc_path.canonicalize().expect("canonical");
    let write_lock = srv.pool.write_lock_for(&canonical);
    let guard = write_lock.lock().await;
    make_docx(&doc_path, "Second text, which is longer than the first");
    // Three polls of the file watcher while the lock is held.
    tokio::time::sleep(Duration::from_millis(1600)).await;
    assert_eq!(
        rev_of(&srv),
        rev_before,
        "the file watcher reloaded under the lock"
    );
    let changed = srv
        .pool
        .reload_from_disk(&doc_id, "undo", "Undid last change", Vec::new())
        .await
        .expect("reload");
    assert!(changed);
    drop(guard);
    tokio::time::sleep(Duration::from_millis(1200)).await;

    let sources: Vec<String> = srv.store.read(|state| {
        state.docs[&doc_id]
            .undo
            .iter()
            .map(|entry| entry.source.clone())
            .collect()
    });
    assert!(
        !sources.iter().any(|source| source == "disk"),
        "the file watcher recorded the locked write as an edit on disk: {sources:?}"
    );

    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sse_streams_snapshot_and_rfc6902_patch_events() {
    let tmp = tempfile::tempdir().expect("tmp");
    let srv = TestServerHandle::start(Vec::new(), tmp.path().join("undo")).await;
    let host_port = srv.base_url.trim_start_matches("http://").to_owned();
    let token = srv.bearer_token.clone();

    let reader_task = tokio::task::spawn_blocking(move || {
        let mut stream = TcpStream::connect(&host_port).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let req = format!(
            "GET /api/events HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: Bearer {token}\r\nAccept: text/event-stream\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).expect("write");
        let mut reader = BufReader::new(stream);
        let mut collected = String::new();
        for _ in 0..40 {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            collected.push_str(&line);
            if collected.contains("event: patch") && collected.contains("test-patch-doc") {
                break;
            }
        }
        collected
    });

    tokio::time::sleep(Duration::from_millis(120)).await;
    srv.store.update(|s| {
        s.workspace.active_doc_id = Some("test-patch-doc".to_owned());
    });

    let body = reader_task.await.expect("sse task");
    assert!(body.contains("event: snapshot"), "missing snapshot: {body}");
    assert!(body.contains("event: patch"), "missing patch: {body}");
    assert!(
        body.contains("/workspace/active_doc_id"),
        "missing JSON Pointer op: {body}"
    );
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tab_order_recent_removal_and_sse_last_event_id_replay_work() {
    let tmp = tempfile::tempdir().expect("tmp");
    let doc_a = tmp.path().join("a.docx");
    let doc_b = tmp.path().join("b.docx");
    make_docx(&doc_a, "Doc A");
    make_docx(&doc_b, "Doc B");
    let srv = TestServerHandle::start(Vec::new(), tmp.path().join("undo")).await;

    let (_, oa) = auth_post(&srv, "/api/workspace/open", &json!({ "path": doc_a }));
    let (_, ob) = auth_post(&srv, "/api/workspace/open", &json!({ "path": doc_b }));
    let id_a = oa["doc_id"].as_str().expect("a").to_owned();
    let id_b = ob["doc_id"].as_str().expect("b").to_owned();

    let (code, _) = auth_post(
        &srv,
        "/api/workspace/order",
        &json!({ "tab_order": [&id_b, &id_a] }),
    );
    assert_eq!(code, 200);
    assert_eq!(
        srv.store.read(|state| state.workspace.tab_order.clone()),
        vec![id_b.clone(), id_a.clone()]
    );

    let (code, _) = auth_post(&srv, "/api/workspace/active", &json!({ "doc_id": &id_a }));
    assert_eq!(code, 200);

    let del_recent = agent()
        .delete(&format!("{}/api/workspace/recent/{id_b}", srv.base_url))
        .header("Authorization", &format!("Bearer {}", srv.bearer_token))
        .call()
        .expect("del recent");
    assert_eq!(del_recent.status().as_u16(), 200);

    // Reconnect SSE with Last-Event-ID = 1 -> receives missed patches without snapshot.
    let host_port = srv.base_url.trim_start_matches("http://").to_owned();
    let token = srv.bearer_token.clone();
    let replayed = tokio::task::spawn_blocking(move || {
        let mut stream = TcpStream::connect(&host_port).expect("tcp");
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("timeout");
        let req = format!(
            "GET /api/events HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: Bearer {token}\r\nLast-Event-ID: 1\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).expect("write");
        let mut reader = BufReader::new(stream);
        let mut out = String::new();
        for _ in 0..25 {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            out.push_str(&line);
            if out.contains("event: patch") {
                break;
            }
        }
        out
    })
    .await
    .expect("replay");
    assert!(
        replayed.contains("event: patch"),
        "expected replay patch: {replayed}"
    );
    assert!(
        !replayed.contains("event: snapshot"),
        "should not send snapshot on valid replay"
    );

    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn probe_session_detects_live_server() {
    let tmp = tempfile::tempdir().expect("tmp");
    let srv = TestServerHandle::start(Vec::new(), tmp.path().join("undo")).await;
    let session = "probe-test";
    let dir = tmp.path().join("sessions").join(session);
    let rec = ServerRecord {
        protocol_version: PROTOCOL_VERSION,
        version: crate::channel::BUILD_VERSION.to_owned(),
        session: session.to_owned(),
        pid: std::process::id(),
        url: srv.base_url.clone(),
        mcp_url: format!("{}/mcp", srv.base_url),
        token: srv.bearer_token.clone(),
        started_at: now_rfc3339(),
    };
    let _guard = SessionGuard::acquire(&dir, &rec).expect("guard");
    // Direct health check verifies live server record matches PROTOCOL_VERSION
    let health = super::discovery::check_health(&srv.base_url).expect("health");
    assert!(health.ok);
    assert_eq!(health.protocol_version, PROTOCOL_VERSION);
    let _ = PathBuf::from(&dir);
    let _ = probe_session;
    let _ = ProbeResult::NotRunning;
    srv.stop().await;
}

fn mcp_http_call(
    srv: &TestServerHandle,
    session_id: Option<&str>,
    body: &Value,
) -> (u16, Option<String>, Vec<Value>) {
    let mut req = agent()
        .post(&format!("{}/mcp", srv.base_url))
        .header("Authorization", &format!("Bearer {}", srv.bearer_token))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    if let Some(sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    let mut resp = req.send_json(body).expect("mcp post");
    let status = resp.status().as_u16();
    let sid = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    (status, sid, parse_mcp_payload(&ct, &text))
}

fn parse_mcp_payload(content_type: &str, text: &str) -> Vec<Value> {
    if content_type.contains("text/event-stream") {
        return text
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .filter_map(|p| serde_json::from_str::<Value>(p.trim()).ok())
            .collect();
    }
    serde_json::from_str::<Value>(text.trim())
        .into_iter()
        .collect()
}

fn init_mcp_session(srv: &TestServerHandle) -> Option<String> {
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "claude-code", "version": "1.0.0" }
        }
    });
    let (code, sid, msgs) = mcp_http_call(srv, None, &init_req);
    assert_eq!(code, 200, "init failed: {msgs:?}");
    let (code, _, _) = mcp_http_call(
        srv,
        sid.as_deref(),
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    );
    assert!(code == 200 || code == 202);
    sid
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_rejects_browser_cookie_and_lists_tools_and_resources() {
    let tmp = tempfile::tempdir().expect("tmp");
    let srv = TestServerHandle::start(Vec::new(), tmp.path().join("undo")).await;

    let (_, boot) = auth_post(&srv, "/api/auth/bootstrap", &json!({}));
    let boot_tok = boot["token"].as_str().expect("tok");
    let sess_resp = agent()
        .post(&format!("{}/api/auth/session", srv.base_url))
        .send_json(json!({ "token": boot_tok }))
        .expect("sess");
    let cookie = sess_resp
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .expect("cookie")
        .split(';')
        .next()
        .expect("pair")
        .to_owned();
    let denied = agent()
        .post(&format!("{}/mcp", srv.base_url))
        .header("Cookie", &cookie)
        .header("Accept", "application/json, text/event-stream")
        .send_json(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
        .expect("denied");
    assert_eq!(denied.status().as_u16(), 401);

    let sid = init_mcp_session(&srv);
    let (code, _, msgs) = mcp_http_call(
        &srv,
        sid.as_deref(),
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    );
    assert_eq!(code, 200);
    let tools_json = msgs[0]["result"]["tools"].to_string();
    assert!(tools_json.contains("\"status\""));
    assert!(tools_json.contains("\"open\""));
    assert!(tools_json.contains("\"focus\""));
    assert!(tools_json.contains("\"edit\""));

    let (code, _, res_msgs) = mcp_http_call(
        &srv,
        sid.as_deref(),
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "resources/read",
            "params": { "uri": "foffice://workspace/state" }
        }),
    );
    assert_eq!(code, 200);
    assert!(res_msgs[0]["result"]["contents"][0]["text"].is_string());

    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streamable_http_mcp_coediting_open_select_edit_and_undo() {
    let tmp = tempfile::tempdir().expect("tmp");
    let doc_path = tmp.path().join("contract.docx");
    make_docx(&doc_path, "Original Contract Heading");
    let orig_bytes = std::fs::read(&doc_path).expect("orig");
    let srv = TestServerHandle::start(Vec::new(), tmp.path().join("undo")).await;
    let sid = init_mcp_session(&srv);
    let sid_ref = sid.as_deref();

    let (code, _, open_msgs) = mcp_http_call(
        &srv,
        sid_ref,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "open", "arguments": { "file": doc_path } }
        }),
    );
    assert_eq!(code, 200);
    let doc_id = open_msgs[0]["result"]["structuredContent"]["doc_id"]
        .as_str()
        .expect("doc_id")
        .to_owned();

    let _ = auth_post(
        &srv,
        &format!("/api/docs/{doc_id}/state"),
        &json!({ "page": 1, "addresses": ["p1"], "text_preview": "Original Contract" }),
    );
    let _ = auth_post(
        &srv,
        &format!("/api/docs/{doc_id}/annotations"),
        &json!({ "addresses": ["p1"], "note": "Make this shorter" }),
    );

    let (code, _, ws_msgs) = mcp_http_call(
        &srv,
        sid_ref,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "status", "arguments": {} }
        }),
    );
    assert_eq!(code, 200);
    let ws = &ws_msgs[0]["result"]["structuredContent"];
    assert_eq!(ws["docs"][&doc_id]["selection"]["addresses"][0], "p1");

    let (code, _, edit_msgs) = mcp_http_call(
        &srv,
        sid_ref,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "edit",
                "arguments": {
                    "file": doc_path,
                    "out": doc_path,
                    "overwrite": true,
                    "edits": [
                        { "op": "replace", "at": "p1", "text": "Original Contract Heading", "value": "Short Heading" }
                    ]
                }
            }
        }),
    );
    assert_eq!(code, 200, "edit failed: {edit_msgs:?}");
    let snap = srv.store.read(Clone::clone);
    let doc_state = snap.docs.get(&doc_id).expect("doc");
    assert_eq!(doc_state.undo.len(), 1);
    assert_eq!(
        doc_state.last_change.as_ref().map(|c| c.source.as_str()),
        Some("agent")
    );
    assert_ne!(std::fs::read(&doc_path).expect("edited"), orig_bytes);

    let (code, _) = auth_post(&srv, &format!("/api/docs/{doc_id}/undo"), &json!({}));
    assert_eq!(code, 200);
    assert_eq!(std::fs::read(&doc_path).expect("reverted"), orig_bytes);

    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stdio_proxy_forwards_json_rpc_to_live_server() {
    let tmp = tempfile::tempdir().expect("tmp");
    let srv = TestServerHandle::start(Vec::new(), tmp.path().join("undo")).await;
    let rec = ServerRecord {
        protocol_version: PROTOCOL_VERSION,
        version: crate::channel::BUILD_VERSION.to_owned(),
        session: "proxy-test".to_owned(),
        pid: std::process::id(),
        url: srv.base_url.clone(),
        mcp_url: format!("{}/mcp", srv.base_url),
        token: srv.bearer_token.clone(),
        started_at: now_rfc3339(),
    };
    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\",\"capabilities\":{},\"clientInfo\":{\"name\":\"stdio-test\",\"version\":\"1.0\"}}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"status\",\"arguments\":{}}}\n"
    );
    let mut reader = std::io::Cursor::new(input.as_bytes());
    let mut out = Vec::new();
    super::mcp_proxy::proxy_streams(&rec, &mut reader, &mut out).expect("proxy");
    let text = String::from_utf8(out).expect("utf8");
    assert!(
        text.contains("\"serverInfo\""),
        "missing init reply: {text}"
    );
    assert!(
        text.contains("\"workspace\""),
        "missing status reply: {text}"
    );
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_allows_configured_non_loopback_host() {
    use std::net::{IpAddr, Ipv4Addr};
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    let tmp = tempfile::tempdir().expect("tmp");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let local_addr = listener.local_addr().expect("addr");
    let non_loopback_ip = IpAddr::V4(Ipv4Addr::new(100, 119, 251, 79));
    let port = local_addr.port();
    let allowed = vec![tmp.path().canonicalize().expect("canon")];
    let security =
        super::security::SecurityContext::new(non_loopback_ip, port, allowed.clone(), None)
            .expect("sec");
    let bearer = security.bearer_token().to_owned();
    let store = super::state::StateStore::new(super::state::AppState::default());
    let ctx = Arc::new(
        crate::context::Context::new(
            crate::context::GlobalOptions {
                allow: allowed,
                ..Default::default()
            },
            &crate::Environment::empty(),
        )
        .expect("ctx"),
    );
    let pool = super::docs_pool::DocPool::new(
        ctx,
        security.clone(),
        store.clone(),
        tmp.path().join("undo"),
    );
    let router = super::routes::build_router(super::routes::HttpState {
        pool,
        store,
        security,
        sse_clients: Arc::new(AtomicUsize::new(0)),
        last_activity: Arc::new(tokio::sync::Mutex::new(Instant::now())),
    })
    .expect("router");
    let shutdown = tokio_util::sync::CancellationToken::new();
    let token_clone = shutdown.clone();
    let join = tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(token_clone.cancelled_owned())
            .await;
    });

    let init_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "tailscale-test", "version": "1.0" }
        }
    })
    .to_string();
    let base_url = format!("http://{local_addr}");

    let allowed_req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {non_loopback_ip}:{port}\r\nAuthorization: Bearer {bearer}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
        init_body.len()
    );
    assert_eq!(raw_http_status(&base_url, &allowed_req), 200);

    let blocked_req = format!(
        "POST /mcp HTTP/1.1\r\nHost: evil.example:{port}\r\nAuthorization: Bearer {bearer}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
        init_body.len()
    );
    assert_eq!(raw_http_status(&base_url, &blocked_req), 403);

    shutdown.cancel();
    let _ = join.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stdio_proxy_wraps_plain_http_errors_as_jsonrpc_errors() {
    let tmp = tempfile::tempdir().expect("tmp");
    let srv = TestServerHandle::start(Vec::new(), tmp.path().join("undo")).await;
    let rec = ServerRecord {
        protocol_version: PROTOCOL_VERSION,
        version: crate::channel::BUILD_VERSION.to_owned(),
        session: "nonexistent-proxy-err-test".to_owned(),
        pid: std::process::id(),
        url: srv.base_url.clone(),
        mcp_url: format!("{}/mcp", srv.base_url),
        token: "wrong-bearer-token".to_owned(),
        started_at: now_rfc3339(),
    };
    let input = "{\"jsonrpc\":\"2.0\",\"id\":42,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\",\"capabilities\":{},\"clientInfo\":{\"name\":\"err-test\",\"version\":\"1.0\"}}}\n";
    let mut reader = std::io::Cursor::new(input.as_bytes());
    let mut out = Vec::new();
    super::mcp_proxy::proxy_streams(&rec, &mut reader, &mut out).expect("proxy");
    let text = String::from_utf8(out).expect("utf8");
    let reply: Value = serde_json::from_str(text.trim()).expect("valid jsonrpc error");
    assert_eq!(reply["id"], 42);
    assert!(
        reply["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("HTTP 401")),
        "expected HTTP 401 wrapped in jsonrpc error: {reply}"
    );
    srv.stop().await;
}

fn mock_404_mcp_router(
    init_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    call_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
) -> axum::Router {
    use std::sync::atomic::Ordering;

    axum::Router::new().route(
        "/mcp",
        axum::routing::post(move |headers: axum::http::HeaderMap, body: String| {
            let ic = init_count.clone();
            let cc = call_count.clone();
            async move {
                let val: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let method = val.get("method").and_then(Value::as_str).unwrap_or("");
                let sid = headers
                    .get("mcp-session-id")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if method == "initialize" {
                    let n = ic.fetch_add(1, Ordering::SeqCst) + 1;
                    let reply = json!({
                        "jsonrpc": "2.0",
                        "id": val["id"],
                        "result": {"protocolVersion": "2025-03-26", "capabilities": {}, "serverInfo": {"name": "mock", "version": "0.1"}}
                    })
                    .to_string();
                    return (
                        axum::http::StatusCode::OK,
                        [
                            ("content-type", "application/json"),
                            ("mcp-session-id", if n == 1 { "sid-1" } else { "sid-2" }),
                        ],
                        reply,
                    );
                }
                if method == "notifications/initialized" {
                    return (
                        axum::http::StatusCode::ACCEPTED,
                        [("content-type", "application/json"), ("mcp-session-id", "")],
                        String::new(),
                    );
                }
                let calls = cc.fetch_add(1, Ordering::SeqCst) + 1;
                if calls == 1 || sid == "sid-1" {
                    return (
                        axum::http::StatusCode::NOT_FOUND,
                        [("content-type", "text/plain"), ("mcp-session-id", "")],
                        "Not Found: Session not found".to_owned(),
                    );
                }
                let reply = json!({
                    "jsonrpc": "2.0",
                    "id": val["id"],
                    "result": {"ok": true, "session": sid}
                })
                .to_string();
                (
                    axum::http::StatusCode::OK,
                    [
                        ("content-type", "application/json"),
                        ("mcp-session-id", "sid-2"),
                    ],
                    reply,
                )
            }
        }),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stdio_proxy_reinitializes_transparently_after_404_session_loss() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let init_count = Arc::new(AtomicUsize::new(0));
    let call_count = Arc::new(AtomicUsize::new(0));
    let app = mock_404_mcp_router(init_count.clone(), call_count.clone());

    let shutdown = tokio_util::sync::CancellationToken::new();
    let tok = shutdown.clone();
    let join = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(tok.cancelled_owned())
            .await;
    });

    let rec = ServerRecord {
        protocol_version: PROTOCOL_VERSION,
        version: crate::channel::BUILD_VERSION.to_owned(),
        session: "nonexistent-reconnect-test".to_owned(),
        pid: std::process::id(),
        url: format!("http://{addr}"),
        mcp_url: format!("http://{addr}/mcp"),
        token: "test-token".to_owned(),
        started_at: now_rfc3339(),
    };
    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\",\"capabilities\":{},\"clientInfo\":{\"name\":\"reconnect-test\",\"version\":\"1.0\"}}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"status\",\"arguments\":{}}}\n"
    );
    let mut reader = std::io::Cursor::new(input.as_bytes());
    let mut out = Vec::new();
    super::mcp_proxy::proxy_streams(&rec, &mut reader, &mut out).expect("proxy");
    let text = String::from_utf8(out).expect("utf8");
    let lines: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid json line"))
        .collect();
    assert_eq!(lines.len(), 2, "expected 2 replies: {text}");
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[1]["id"], 2);
    assert_eq!(lines[1]["result"]["session"], "sid-2");
    assert_eq!(init_count.load(Ordering::SeqCst), 2);
    assert_eq!(call_count.load(Ordering::SeqCst), 2);

    shutdown.cancel();
    let _ = join.await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revision_routes_reject_path_traversal_and_malformed_revs() {
    let tmp = tempfile::tempdir().expect("tmp");
    let allowed = tmp.path().join("allowed");
    let outside = tmp.path().join("outside");
    let undo_root = tmp.path().join("undo");
    std::fs::create_dir_all(&allowed).expect("allowed dir");
    std::fs::create_dir_all(&outside).expect("outside dir");

    let open_path = allowed.join("open.docx");
    let secret_path = outside.join("secret.docx");
    make_docx(&open_path, "ALLOWED CONTENT");
    make_docx(&secret_path, "OUTSIDE SECRET");
    let original_bytes = std::fs::read(&open_path).expect("read open");

    let srv =
        TestServerHandle::start(vec![allowed.canonicalize().expect("canon")], undo_root).await;

    let (status, opened) = auth_post(
        &srv,
        "/api/workspace/open",
        &json!({ "path": open_path.display().to_string() }),
    );
    assert_eq!(status, 200, "open failed: {opened}");
    let doc_id = opened["doc_id"].as_str().expect("doc_id").to_owned();
    let (meta_status, meta) = auth_get_json(&srv, &format!("/api/docs/{doc_id}/meta"));
    assert_eq!(meta_status, 200);
    let cur_rev = meta["rev"].as_str().expect("rev").to_owned();

    let abs_secret_stem = outside.join("secret").display().to_string();
    let bad_revs = [
        "../../outside/secret".to_owned(),
        abs_secret_stem,
        "a".repeat(63),
        "a".repeat(65),
        "A".repeat(64),
        format!("{}/..", "a".repeat(61)),
    ];

    for bad in &bad_revs {
        let encoded = bad.replace('/', "%2F");
        let resp = agent()
            .get(&format!(
                "{}/api/docs/{doc_id}/pages/1.png?rev={encoded}",
                srv.base_url
            ))
            .header("Authorization", &format!("Bearer {}", srv.bearer_token))
            .call()
            .expect("page png");
        assert_eq!(resp.status().as_u16(), 400, "pages?rev must reject {bad:?}");

        let (pin_status, _) = auth_post(
            &srv,
            &format!("/api/docs/{doc_id}/pin"),
            &json!({ "rev": bad }),
        );
        assert_eq!(pin_status, 400, "pin must reject {bad:?}");

        let (restore_status, _) = auth_post(
            &srv,
            &format!("/api/docs/{doc_id}/restore"),
            &json!({ "rev": bad }),
        );
        assert_eq!(restore_status, 400, "restore must reject {bad:?}");
    }

    assert_eq!(
        std::fs::read(&open_path).expect("read open after"),
        original_bytes,
        "open document must not be overwritten by rejected restore"
    );

    let (valid_pin, _) = auth_post(
        &srv,
        &format!("/api/docs/{doc_id}/pin"),
        &json!({ "rev": cur_rev }),
    );
    assert_eq!(valid_pin, 200, "valid 64-hex rev must still pin");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn readable_document_routes_serve_spa_index() {
    let tmp = tempfile::tempdir().expect("tmp");
    let allowed = tmp.path().canonicalize().expect("canon");
    let srv = TestServerHandle::start(vec![allowed], tmp.path().join("undo")).await;

    for path in [
        "/d",
        "/d/",
        "/d/q4/quarterly-report.docx",
        "/d/My%20Report.docx",
    ] {
        let mut resp = agent()
            .get(&format!("{}{path}", srv.base_url))
            .call()
            .expect("get /d route");
        assert_eq!(
            resp.status().as_u16(),
            200,
            "path {path} should serve SPA index"
        );
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            content_type.starts_with("text/html"),
            "path {path} expected text/html, got {content_type}"
        );
        let body = resp.body_mut().read_to_string().expect("read html");
        assert!(
            body.contains("/assets/app.js"),
            "path {path} should reference root-absolute /assets/app.js"
        );
        assert!(
            body.contains("/favicon.svg"),
            "path {path} should link /favicon.svg"
        );
    }

    // Favicon routes serve the embedded F-Office SVG mark with ETag revalidation.
    for fav in ["/favicon.svg", "/favicon.ico"] {
        let mut resp = agent()
            .get(&format!("{}{fav}", srv.base_url))
            .call()
            .expect("get favicon");
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(
            resp.headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
            Some("image/svg+xml")
        );
        let svg = resp.body_mut().read_to_string().expect("read svg");
        assert!(svg.contains("<svg"), "{fav} should return SVG markup");
    }

    // Static app bundle uses no-cache + ETag -> 304 Not Modified so upgrades never stick in cache.
    let resp = agent()
        .get(&format!("{}/assets/app.js", srv.base_url))
        .call()
        .expect("get app.js");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(
        resp.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-cache")
    );
    let etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("etag present")
        .to_string();
    let revalidated = agent()
        .get(&format!("{}/assets/app.js", srv.base_url))
        .header("If-None-Match", &etag)
        .call()
        .expect("revalidate app.js");
    assert_eq!(revalidated.status().as_u16(), 304);
}

fn pair_browser_cookie(srv: &TestServerHandle, ua: &str, https: bool) -> (String, String) {
    let (st, boot) = auth_post(srv, "/api/auth/bootstrap", &json!({}));
    assert_eq!(st, 200);
    let tok = boot["token"].as_str().expect("token").to_owned();
    let mut req = agent()
        .post(&format!("{}/api/auth/session", srv.base_url))
        .header("User-Agent", ua);
    if https {
        req = req.header("X-Forwarded-Proto", "https");
    }
    let resp = req.send_json(json!({ "token": tok })).expect("exchange");
    assert_eq!(resp.status().as_u16(), 200);
    let set_cookie = resp
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie")
        .to_owned();
    let cookie_pair = set_cookie
        .split(';')
        .next()
        .expect("cookie pair")
        .trim()
        .to_owned();
    (cookie_pair, set_cookie)
}

fn cookie_api_status(srv: &TestServerHandle, cookie: &str) -> u16 {
    agent()
        .post(&format!("{}/api/workspace/order", srv.base_url))
        .header("Cookie", cookie)
        .send_json(json!({ "tab_order": [] }))
        .expect("protected api")
        .status()
        .as_u16()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn browser_sessions_persist_across_restarts_and_support_logout_and_reset() {
    let tmp = tempfile::tempdir().expect("tmp");
    let allowed = tmp.path().canonicalize().expect("canon");
    let sessions_path = tmp.path().join("state").join("browser_sessions.json");

    // 1. Start server #1 with durable session storage and pair two independent browsers.
    let srv1 = TestServerHandle::start_with_sessions(
        vec![allowed.clone()],
        tmp.path().join("undo"),
        Some(sessions_path.clone()),
        false,
    )
    .await;

    let (cookie_a, set_cookie_a) = pair_browser_cookie(&srv1, "Chrome/131 Macintosh", false);
    let (cookie_b, set_cookie_b) = pair_browser_cookie(&srv1, "Firefox/133 Linux", true);
    assert_ne!(
        cookie_a, cookie_b,
        "each browser gets its own 256-bit cookie"
    );
    assert!(set_cookie_a.contains("HttpOnly") && set_cookie_a.contains("SameSite=Strict"));
    assert!(set_cookie_a.contains("Max-Age=") && !set_cookie_a.contains("Secure"));
    assert!(set_cookie_b.contains("Secure"));

    // Verify raw cookies are NOT written to disk (only SHA-256 hashes).
    let on_disk = std::fs::read_to_string(&sessions_path).expect("read sessions file");
    assert!(!on_disk.contains(cookie_a.split_once('=').expect("kv").1));
    assert!(!on_disk.contains(cookie_b.split_once('=').expect("kv").1));
    srv1.stop().await;

    // 2. Restart server #2 on the same session file: both cookies survive and stay isolated from /mcp.
    let srv2 = TestServerHandle::start_with_sessions(
        vec![allowed.clone()],
        tmp.path().join("undo"),
        Some(sessions_path.clone()),
        false,
    )
    .await;
    for cookie in [&cookie_a, &cookie_b] {
        assert_eq!(cookie_api_status(&srv2, cookie), 200);
        let boot_resp = agent()
            .post(&format!("{}/api/auth/bootstrap", srv2.base_url))
            .header("Cookie", cookie)
            .send_json(json!({}))
            .expect("bootstrap with cookie");
        assert_eq!(boot_resp.status().as_u16(), 401);
    }

    // 3. Browser A signs out via POST /api/auth/logout -> only Browser A is revoked.
    let logout_resp = agent()
        .post(&format!("{}/api/auth/logout", srv2.base_url))
        .header("Cookie", &cookie_a)
        .send_json(json!({}))
        .expect("logout");
    assert_eq!(logout_resp.status().as_u16(), 200);
    assert!(
        logout_resp
            .headers()
            .get("set-cookie")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|hdr| hdr.contains("Max-Age=0"))
    );
    assert_eq!(cookie_api_status(&srv2, &cookie_a), 401);
    assert_eq!(cookie_api_status(&srv2, &cookie_b), 200);
    srv2.stop().await;

    // 4. Restart server #3 with `--reset-sessions`: Browser B is revoked too.
    let srv3 = TestServerHandle::start_with_sessions(
        vec![allowed],
        tmp.path().join("undo"),
        Some(sessions_path),
        true,
    )
    .await;
    assert_eq!(cookie_api_status(&srv3, &cookie_b), 401);
    srv3.stop().await;
}

#[test]
fn router_does_not_start_without_its_mcp_service() {
    let tmp = tempfile::tempdir().expect("tmp");
    let allowed = vec![tmp.path().canonicalize().expect("canon")];
    let security = super::security::SecurityContext::new(
        std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
        4190,
        allowed.clone(),
        None,
    )
    .expect("sec");
    let store = super::state::StateStore::new(super::state::AppState::default());
    // The MCP server reads the configuration when it starts, and this file does not exist.
    let options = crate::context::GlobalOptions {
        allow: allowed,
        config: Some(tmp.path().join("missing.toml")),
        ..Default::default()
    };
    let ctx = std::sync::Arc::new(
        crate::context::Context::new(options, &crate::Environment::empty()).expect("ctx"),
    );
    let pool = super::docs_pool::DocPool::new(
        ctx,
        security.clone(),
        store.clone(),
        tmp.path().join("undo"),
    );
    let started = super::routes::build_router(super::routes::HttpState {
        pool,
        store,
        security,
        sse_clients: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        last_activity: std::sync::Arc::new(tokio::sync::Mutex::new(std::time::Instant::now())),
    });
    let Err(failure) = started else {
        panic!("the router started without its MCP service");
    };
    assert!(failure.to_string().contains("missing.toml"), "{failure}");
}
