//! Tests of `foffice report`, `foffice update`, and agent-harness `User-Agent` detection, using
//! local loopback TCP servers (zero external network traffic).

use std::io::Write as _;
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use flate2::Compression;
use flate2::write::GzEncoder;

use super::{Environment, ErrorKind, foffice, has, run_with, text, two_pages, write_docx};
use crate::args::UpdateArgs;
use crate::http;
use crate::update;

/// Records one HTTP request received by the loopback test server.
#[derive(Debug, Clone)]
struct RecordedRequest {
    head: String,
    body: Vec<u8>,
}

/// Spawns a tiny HTTP/1.1 server that serves `responses` in order and captures each request.
fn start_fake_server(
    responses: Vec<(u16, String, Vec<u8>)>,
) -> (
    String,
    Arc<Mutex<Vec<RecordedRequest>>>,
    thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_bg = Arc::clone(&captured);

    let handle = thread::spawn(move || {
        for (status, content_type, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let req = read_http_request(&mut stream);
            captured_bg.lock().unwrap().push(req);
            let reply = format!(
                "HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(reply.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
        }
    });

    (format!("http://{addr}"), captured, handle)
}

fn parse_content_length(head: &str) -> usize {
    head.lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())
                .flatten()
        })
        .unwrap_or(0)
}

fn read_http_request(stream: &mut impl std::io::Read) -> RecordedRequest {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let mut header_end = None;
    let mut content_length = 0usize;
    loop {
        let n = stream.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if header_end.is_none()
            && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
        {
            header_end = Some(pos + 4);
            content_length = parse_content_length(&String::from_utf8_lossy(&raw[..pos]));
        }
        if let Some(end) = header_end
            && raw.len() >= end + content_length
        {
            break;
        }
    }
    let end = header_end.unwrap_or(raw.len());
    RecordedRequest {
        head: String::from_utf8_lossy(&raw[..end]).into_owned(),
        body: raw[end..].to_vec(),
    }
}

fn assert_report_reply(reply: &serde_json::Value, endpoint: &str) {
    assert_eq!(
        (
            reply["id"].as_str(),
            reply["access_mode"].as_str(),
            reply["view_url"].as_str(),
            reply["manage_url"].as_str(),
            reply["page_count"].as_u64(),
            reply["status"].as_str(),
            reply["word_producer"].as_str(),
        ),
        (
            Some("0194abcd-0000"),
            Some("public_link"),
            Some(format!("{endpoint}/check/0194abcd-0000").as_str()),
            Some(format!("{endpoint}/check/0194abcd-0000#token=chk_test_token").as_str()),
            Some(2),
            Some("ready"),
            Some("16.0.20625.20174"),
        ),
    );
    assert!((reply["mean_page_similarity"].as_f64().unwrap() - 0.9925).abs() < 1e-6);
}

fn assert_report_requests(reqs: &[RecordedRequest]) {
    assert_eq!(reqs.len(), 2);
    has(&reqs[0].head, "POST /api/checks HTTP/1.1");
    has(
        &reqs[0].head.to_lowercase(),
        &format!(
            "user-agent: foffice/{}",
            crate::channel::BUILD_VERSION.to_lowercase()
        ),
    );
    has(&reqs[0].head.to_lowercase(), "agent/cursor");
    let post_body = String::from_utf8_lossy(&reqs[0].body);
    has(&post_body, "name=\"document\"; filename=\"contract.docx\"");
    has(
        &post_body,
        &format!(
            "name=\"f_office_version\"\r\n\r\n{}",
            crate::channel::BUILD_VERSION
        ),
    );
    has(&post_body, "name=\"access_mode\"\r\n\r\npublic_link");
    has(&post_body, "name=\"affected_pages\"\r\n\r\n2");
    has(&post_body, "name=\"issue_note\"\r\n\r\nTable splits early");
    has(&reqs[1].head, "GET /api/checks/0194abcd-0000 HTTP/1.1");
    has(
        &reqs[1].head.to_lowercase(),
        "x-manage-token: chk_test_token",
    );
}

#[test]
fn report_uploads_multipart_form_with_agent_user_agent_and_polls_when_wait_is_set() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "contract.docx", &two_pages());

    let created = serde_json::json!({
        "id": "0194abcd-0000",
        "manage_token": "chk_test_token",
        "access_mode": "public_link"
    })
    .to_string();
    let polled = serde_json::json!({
        "reference": { "status": "ready", "word_producer": "16.0.20625.20174" },
        "runs": [{ "status": "ready", "mean_page_similarity_ratio": 0.9925 }]
    })
    .to_string();

    let (endpoint, captured, handle) = start_fake_server(vec![
        (201, "application/json".into(), created.into_bytes()),
        (200, "application/json".into(), polled.into_bytes()),
    ]);

    let env = Environment {
        agent: true,
        agent_name: Some(String::from("cursor")),
        ..Environment::empty()
    };
    let ran = run_with(
        &env,
        &[
            "report",
            text(&file),
            "--pages",
            "2",
            "--note",
            "Table splits early",
            "--access",
            "public-link",
            "--wait",
            "--endpoint",
            &endpoint,
            "--format",
            "json",
            "--fonts",
            super::TEST_FONTS,
            "--no-system-fonts",
        ],
    );
    handle.join().unwrap();

    assert_eq!(ran.code, 0, "stderr: {}", ran.stderr);
    let reply: serde_json::Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_report_reply(&reply, &endpoint);
    assert_report_requests(&captured.lock().unwrap());
}

#[test]
fn report_maps_http_errors_to_network_exit_code_and_enforces_allow() {
    let dir = tempfile::tempdir().unwrap();
    let allowed = tempfile::tempdir().unwrap();
    let file = write_docx(dir.path(), "contract.docx", &two_pages());

    let blocked = foffice(&["report", text(&file), "--allow", text(allowed.path())]);
    assert_eq!(blocked.code, ErrorKind::PathNotAllowed.code());

    let (endpoint, _captured, handle) = start_fake_server(vec![(
        429,
        "application/json".into(),
        br#"{"message":"Daily submission limit reached."}"#.to_vec(),
    )]);
    let failed = foffice(&["report", text(&file), "--endpoint", &endpoint]);
    handle.join().unwrap();
    assert_eq!(failed.code, ErrorKind::Network.code());
    has(&failed.stderr, "Daily submission limit reached.");
}

#[test]
fn report_refuses_an_empty_file_and_a_file_above_25_mib_before_any_request() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty.docx");
    std::fs::write(&empty, b"").unwrap();
    let large = dir.path().join("large.docx");
    std::fs::File::create(&large)
        .unwrap()
        .set_len(25 * 1024 * 1024 + 1)
        .unwrap();
    // No server answers here: a request would fail with the code of a network error.
    let endpoint = "http://127.0.0.1:9";

    let refused = foffice(&["report", text(&empty), "--endpoint", endpoint]);
    assert_eq!(refused.code, ErrorKind::LimitExceeded.code());
    has(&refused.stderr, "(got 0 bytes)");

    let refused = foffice(&["report", text(&large), "--endpoint", endpoint]);
    assert_eq!(refused.code, ErrorKind::LimitExceeded.code());
    has(&refused.stderr, "(got more than 25 MiB)");
}

/// Builds a tiny valid ustar `.tar.gz` archive containing `./foffice` with `payload`.
fn make_tar_gz(entry_name: &str, payload: &[u8]) -> Vec<u8> {
    let mut tar = Vec::new();
    let mut header = [0u8; 512];
    let name_bytes = entry_name.as_bytes();
    header[..name_bytes.len()].copy_from_slice(name_bytes);
    header[100..108].copy_from_slice(b"0000755\0");
    header[108..116].copy_from_slice(b"0000000\0");
    header[116..124].copy_from_slice(b"0000000\0");
    let size_octal = format!("{:011o}\0", payload.len());
    header[124..136].copy_from_slice(size_octal.as_bytes());
    header[136..148].copy_from_slice(b"00000000000\0");
    header[148..156].fill(b' ');
    header[156] = b'0';
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    let checksum: u32 = header.iter().map(|b| u32::from(*b)).sum();
    let chk = format!("{checksum:06o}\0 ");
    header[148..156].copy_from_slice(chk.as_bytes());
    tar.extend_from_slice(&header);
    tar.extend_from_slice(payload);
    let pad = (512 - (payload.len() % 512)) % 512;
    tar.resize(tar.len() + pad, 0);
    tar.resize(tar.len() + 1024, 0);

    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&tar).unwrap();
    gz.finish().unwrap()
}

#[cfg(unix)]
#[test]
fn update_verifies_sha256_unpacks_tar_gz_and_replaces_binary() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("foffice");
    std::fs::write(&dest, b"old-binary").unwrap();

    let new_bin = b"#!/bin/sh\necho foffice 0.9.0\n";
    let archive = make_tar_gz("./foffice", new_bin);
    let sha = http::sha256_hex(&archive);
    let sums = format!(
        "{sha}  foffice-v0.9.0-aarch64-unknown-linux-gnu.tar.gz\n\
         0000000000000000000000000000000000000000000000000000000000000000  foffice-v0.9.0-x86_64-pc-windows-msvc.zip\n"
    );

    let (base_url, _captured, handle) = start_fake_server(vec![
        (200, "text/plain".into(), sums.into_bytes()),
        (200, "application/gzip".into(), archive),
    ]);

    let sources = update::ReleaseSources {
        manifest_url: None,
        checksums_base_url: base_url,
    };
    let args = UpdateArgs {
        check: false,
        tag: None,
        refresh_skill: false,
        force: false,
        hidden: crate::args::UpdateHiddenArgs::default(),
    };
    let result = update::execute_update(
        &sources,
        "aarch64-unknown-linux-gnu",
        "0.4.0",
        &args,
        &dest,
        "foffice/0.4.0",
    )
    .unwrap();
    handle.join().unwrap();

    assert!(result.updated);
    assert_eq!(result.target_version, "0.9.0");
    assert_eq!(std::fs::read(&dest).unwrap(), new_bin);
}

#[test]
fn update_rejects_sha256_mismatch_without_modifying_binary() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("foffice");
    std::fs::write(&dest, b"original-binary").unwrap();

    let archive = make_tar_gz("./foffice", b"tampered");
    let sums = "deadbeef00000000000000000000000000000000000000000000000000000000  foffice-v0.9.0-aarch64-unknown-linux-gnu.tar.gz\n";

    let (base_url, _captured, handle) = start_fake_server(vec![
        (200, "text/plain".into(), sums.as_bytes().to_vec()),
        (200, "application/gzip".into(), archive),
    ]);

    let sources = update::ReleaseSources {
        manifest_url: None,
        checksums_base_url: base_url,
    };
    let args = UpdateArgs {
        check: false,
        tag: None,
        refresh_skill: false,
        force: false,
        hidden: crate::args::UpdateHiddenArgs::default(),
    };
    let err = update::execute_update(
        &sources,
        "aarch64-unknown-linux-gnu",
        "0.4.0",
        &args,
        &dest,
        "foffice/0.4.0",
    )
    .unwrap_err();
    handle.join().unwrap();

    assert_eq!(err.kind, ErrorKind::Network);
    assert_eq!(std::fs::read(&dest).unwrap(), b"original-binary");
}

#[test]
fn update_origin_detects_package_managers_and_standalone_paths() {
    use std::path::Path;
    use update::origin::{InstallOrigin, classify_path};

    let cases = [
        (
            "/nix/store/abc-foffice/bin/foffice",
            Some(InstallOrigin::Nix),
        ),
        (
            "/opt/homebrew/Cellar/foffice/0.4.1/bin/foffice",
            Some(InstallOrigin::Homebrew),
        ),
        (
            "/home/u/.local/share/mise/installs/foffice/0.4.1/bin/foffice",
            Some(InstallOrigin::Mise),
        ),
        ("/home/u/.cargo/bin/foffice", Some(InstallOrigin::Cargo)),
        (
            "/Users/u/scoop/apps/foffice/current/foffice.exe",
            Some(InstallOrigin::Scoop),
        ),
        (
            "/Users/u/AppData/Local/Microsoft/WinGet/Packages/foffice/foffice.exe",
            Some(InstallOrigin::Winget),
        ),
        ("/home/u/.local/bin/foffice", None),
    ];
    for (raw, expected) in cases {
        assert_eq!(classify_path(Path::new(raw), None, None), expected, "{raw}");
    }
}

#[test]
fn update_origin_hints_cover_all_non_standalone_origins() {
    use update::origin::InstallOrigin;

    assert!(InstallOrigin::Standalone.upgrade_hint().is_none());
    for origin in [
        InstallOrigin::Homebrew,
        InstallOrigin::Cargo,
        InstallOrigin::Mise,
        InstallOrigin::Nix,
        InstallOrigin::Scoop,
        InstallOrigin::Winget,
        InstallOrigin::ReadOnly,
    ] {
        assert!(!origin.is_standalone());
        assert!(origin.upgrade_hint().is_some());
        assert_ne!(origin.label(), "");
    }
}

#[test]
fn update_swap_with_backup_rolls_back_on_second_rename_failure() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("foffice.exe");
    let staged = dir.path().join(".foffice-new-1-0000000000000001.exe");
    std::fs::write(&dest, b"original-exe").unwrap();
    std::fs::write(&staged, b"new-exe").unwrap();

    let mut step = 0usize;
    let err = update::swap::swap_with_backup(&staged, &dest, "1-0000000000000001", |from, to| {
        step += 1;
        if step == 2 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "injected mid-swap failure",
            ));
        }
        update::swap::retry_rename(from, to)
    })
    .unwrap_err();

    assert_eq!(err.kind, ErrorKind::OutputUnwritable);
    has(
        &err.message(crate::failure::Front::CommandLine),
        "previous installation restored",
    );
    assert_eq!(std::fs::read(&dest).unwrap(), b"original-exe");
    assert!(!staged.exists());
}

#[test]
fn update_swap_lock_and_leftover_sweep_are_strict() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("foffice.exe");
    std::fs::write(&dest, b"live").unwrap();

    let lock = update::swap::acquire_lock(dir.path(), false)
        .unwrap()
        .unwrap();
    assert!(
        update::swap::acquire_lock(dir.path(), false)
            .unwrap()
            .is_none()
    );
    drop(lock);
    assert!(
        update::swap::acquire_lock(dir.path(), false)
            .unwrap()
            .is_some()
    );

    let tagged_old = dir.path().join("foffice.exe.old-1234-0123456789abcdef");
    let tagged_new = dir.path().join(".foffice-new-1234-0123456789abcdef.exe");
    let user_file = dir.path().join("foffice.exe.my-backup");
    std::fs::write(&tagged_old, b"old").unwrap();
    std::fs::write(&tagged_new, b"new").unwrap();
    std::fs::write(&user_file, b"keep").unwrap();

    update::swap::sweep_leftovers(&dest);
    assert!(!tagged_old.exists());
    assert!(!tagged_new.exists());
    assert!(user_file.exists());
}

#[test]
fn update_background_state_roundtrip_and_ttl() {
    use update::background::{UpdateState, is_check_due, load_state, save_state};

    let dir = tempfile::tempdir().unwrap();
    assert!(is_check_due(&load_state(dir.path()), 1_000_000));

    let fresh = UpdateState {
        last_checked_unix: Some(1_000_000),
        last_error_unix: None,
        last_seen_version: Some(String::from("0.4.1")),
        needs_cleanup: true,
    };
    save_state(dir.path(), &fresh).unwrap();
    assert_eq!(load_state(dir.path()), fresh);
    assert!(!is_check_due(&fresh, 1_000_000 + 3600));
    assert!(is_check_due(&fresh, 1_000_000 + 12 * 3600));

    let failed = UpdateState {
        last_checked_unix: Some(1_000_000),
        last_error_unix: Some(1_000_000),
        last_seen_version: None,
        needs_cleanup: false,
    };
    assert!(!is_check_due(&failed, 1_000_000 + 1800));
    assert!(is_check_due(&failed, 1_000_000 + 3600));
}

#[test]
fn update_extract_binary_handles_zip_and_corrupt_archives() {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("foffice.exe", opts).unwrap();
        writer.write_all(b"MZ-fake-pe").unwrap();
        writer.finish().unwrap();
    }
    let extracted = update::extract_binary("foffice-v0.4.1-win.zip", &cursor.into_inner()).unwrap();
    assert_eq!(extracted, b"MZ-fake-pe");

    let mut empty_zip = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut empty_zip);
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("notes.txt", opts).unwrap();
        writer.write_all(b"hi").unwrap();
        writer.finish().unwrap();
    }
    assert!(update::extract_binary("a.zip", &empty_zip.into_inner()).is_err());
    assert!(update::extract_binary("a.zip", b"not-a-zip").is_err());
    assert!(update::extract_binary("a.tar.gz", b"not-a-gzip").is_err());
    assert!(update::extract_binary("a.tar.gz", &make_tar_gz("notes.txt", b"hi")).is_err());
    assert!(update::extract_binary("a.rar", b"nope").is_err());
    assert!(update::find_asset("deadbeef  other.tar.gz\n", "x86_64-unknown-linux-gnu").is_err());
}

#[test]
fn update_extract_binary_refuses_an_archive_above_its_unpack_limit() {
    let mut big_zip = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut big_zip);
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("foffice.exe", opts).unwrap();
        writer.write_all(&[0; 2048]).unwrap();
        writer.finish().unwrap();
    }
    let big_zip = big_zip.into_inner();
    let big_tar_gz = make_tar_gz("./foffice", &[0; 2048]);
    for (name, archive) in [("a.zip", &big_zip), ("a.tar.gz", &big_tar_gz)] {
        assert_eq!(
            update::extract_binary_with_limit(name, archive, 8192).unwrap(),
            [0; 2048]
        );
        let refused = update::extract_binary_with_limit(name, archive, 1024).unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("unpacks to more than 1024 bytes"),
            "{refused}"
        );
    }
}

#[test]
fn update_write_reply_formats_human_agent_quiet_and_json() {
    use crate::output::{Format, Out};

    let replies = [
        update::UpdateReply {
            current_version: String::from("0.4.1"),
            target_version: String::from("0.4.2"),
            target_triple: String::from("x86_64-unknown-linux-gnu"),
            updated: true,
            path: Some(std::path::PathBuf::from("/usr/local/bin/foffice")),
            refreshed_skills: Vec::new(),
            update_available: true,
        },
        update::UpdateReply {
            current_version: String::from("0.4.1"),
            target_version: String::from("0.4.2"),
            target_triple: String::from("x86_64-unknown-linux-gnu"),
            updated: false,
            path: None,
            refreshed_skills: Vec::new(),
            update_available: true,
        },
        update::UpdateReply {
            current_version: String::from("0.4.1"),
            target_version: String::from("0.4.1"),
            target_triple: String::from("x86_64-unknown-linux-gnu"),
            updated: false,
            path: None,
            refreshed_skills: Vec::new(),
            update_available: false,
        },
    ];
    for reply in &replies {
        for format in [Format::Human, Format::Agent, Format::Quiet, Format::Json] {
            let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
            let mut out = Out::new(format, &mut stdout, &mut stderr);
            update::write_reply(reply, &mut out);
            assert_ne!(String::from_utf8_lossy(&stdout), "");
        }
    }
}

#[test]
fn update_swap_backup_success_first_failure_and_double_failure() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("foffice.exe");
    let staged = dir.path().join(".foffice-new-1-0000000000000002.exe");
    std::fs::write(&dest, b"v1").unwrap();
    std::fs::write(&staged, b"v2").unwrap();

    update::swap::swap_with_backup(&staged, &dest, "1-0000000000000002", |a, b| {
        std::fs::rename(a, b)
    })
    .unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"v2");

    std::fs::write(&staged, b"v3").unwrap();
    let first_err = update::swap::swap_with_backup(&staged, &dest, "1-0000000000000003", |_, _| {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "first rename failed",
        ))
    })
    .unwrap_err();
    has(
        &first_err.message(crate::failure::Front::CommandLine),
        "cannot move",
    );
    assert_eq!(std::fs::read(&dest).unwrap(), b"v2");

    std::fs::write(&staged, b"v4").unwrap();
    let mut calls = 0usize;
    let double_err =
        update::swap::swap_with_backup(&staged, &dest, "1-0000000000000004", |from, to| {
            calls += 1;
            if calls == 1 {
                std::fs::rename(from, to)
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "blocked",
                ))
            }
        })
        .unwrap_err();
    has(
        &double_err.message(crate::failure::Front::CommandLine),
        "rollback from",
    );
}

#[test]
fn update_swap_helpers_cover_leftovers_staged_path_and_non_transient_rename() {
    use std::path::Path;

    assert!(update::swap::is_our_leftover("foffice.old", "foffice"));
    assert!(update::swap::is_our_leftover(
        "foffice.failed-99-0123456789abcdef",
        "foffice"
    ));
    assert!(!update::swap::is_our_leftover("foffice.old-bad", "foffice"));
    assert!(
        update::swap::staged_path(Path::new("/tmp"), Path::new("/tmp/foffice.exe"), "1-abc")
            .to_string_lossy()
            .ends_with(".exe")
    );
    assert!(
        !update::swap::staged_path(Path::new("/tmp"), Path::new("/tmp/foffice"), "1-abc")
            .to_string_lossy()
            .ends_with(".exe")
    );
    let dir = tempfile::tempdir().unwrap();
    assert!(
        update::swap::retry_rename(&dir.path().join("missing"), &dir.path().join("dst")).is_err()
    );
}
