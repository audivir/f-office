//! Shared cross-platform test harness for desktop updater interaction and E2E tests.
//!
//! Compiles real tiny native test executables with `rustc -C opt-level=0` (so `--self-check` and
//! `--version` execute identically on macOS, Linux, and Windows without shell-script fragility),
//! packs `.tar.gz` archives for macOS `.app` bundles and Linux standalone binaries, and runs a
//! local loopback HTTP server serving dynamically updated signed `releases.json` + `.sig` files.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use ed25519_dalek::{Signer as _, SigningKey};
use f_office_editor::channel::Channel;
use f_office_editor::host::desktop::updater::{
    MANIFEST_SCHEMA_VERSION, ReleaseArtifact, ReleaseManifest, TrustedPublicKey, UpdateConfig,
    sha256_hex,
};

static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(0);

/// Allocates a unique isolated temporary directory for one test case.
pub fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "f-office-updater-test-{label}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// Real native test executables compiled once per test binary (works on macOS, Linux, Windows).
pub struct CompiledBinaries {
    _root: PathBuf,
    pub v1: Vec<u8>,
    pub v2_good: Vec<u8>,
    pub v2_broken: Vec<u8>,
}

pub fn compiled_binaries() -> &'static CompiledBinaries {
    static BINS: OnceLock<CompiledBinaries> = OnceLock::new();
    BINS.get_or_init(|| {
        let root = temp_dir("compiled-bins");
        let v1 = compile_probe_binary(&root, "v1", "0.13.1", true);
        let v2_good = compile_probe_binary(&root, "v2_good", "99.0.0", true);
        let v2_broken = compile_probe_binary(&root, "v2_broken", "99.0.0", false);
        CompiledBinaries {
            _root: root,
            v1,
            v2_good,
            v2_broken,
        }
    })
}

fn compile_probe_binary(dir: &Path, name: &str, version: &str, healthy: bool) -> Vec<u8> {
    let src = dir.join(format!("{name}.rs"));
    let out = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let self_check_stmt = if healthy {
        format!("println!(\"ok {version}\"); return;")
    } else {
        "eprintln!(\"simulated self-check failure\"); std::process::exit(42);".to_owned()
    };
    let program = format!(
        "fn main() {{\n    let args: Vec<String> = std::env::args().skip(1).collect();\n    if args.iter().any(|a| a == \"--self-check\") {{ {self_check_stmt} }}\n    println!(\"f-office {version}\");\n}}\n"
    );
    fs::write(&src, program).expect("write probe source");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .args(["-C", "opt-level=0", "-o"])
        .arg(&out)
        .arg(&src)
        .status()
        .expect("spawn rustc");
    assert!(status.success(), "rustc failed compiling {name}");
    fs::read(&out).expect("read compiled binary")
}

/// Writes raw native executable bytes to `path` with executable permissions on Unix.
pub fn write_native_executable(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, bytes).expect("write executable");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod 755");
    }
}

/// Runs `executable` with `args` and returns trimmed stdout.
pub fn run_probe_output(executable: &Path, args: &[&str]) -> String {
    let mut retries_left = 25_u8;
    let out = loop {
        let res = Command::new(executable).args(args).output();
        match res {
            Ok(out) => break out,
            Err(err)
                if err.kind() == std::io::ErrorKind::ExecutableFileBusy && retries_left > 0 =>
            {
                retries_left -= 1;
                thread::sleep(Duration::from_millis(15));
            }
            Err(err) => panic!("failed to run {}: {err}", executable.display()),
        }
    };
    assert!(
        out.status.success(),
        "{} {:?} failed with {:?}: {}",
        executable.display(),
        args,
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .expect("utf8 stdout")
        .trim()
        .to_owned()
}

/// Packs `entry_name` located inside `staging_root` into a `.tar.gz` archive using system `tar`.
pub fn pack_tar_gz(staging_root: &Path, entry_name: &str) -> Vec<u8> {
    let archive_path = staging_root.join(".packed-test.tar.gz");
    let output = Command::new("tar")
        .arg("-czf")
        .arg(&archive_path)
        .arg("-C")
        .arg(staging_root)
        .arg(entry_name)
        .output()
        .expect("run tar -czf");
    assert!(
        output.status.success(),
        "tar -czf failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bytes = fs::read(&archive_path).expect("read tar.gz");
    let _ = fs::remove_file(&archive_path);
    bytes
}

/// Creates a fake macOS `.app` bundle at `<parent>/F-Office.app` with `bin_bytes` at
/// `Contents/MacOS/f-office-desktop` and returns the `.app` bundle path.
pub fn write_fake_macos_bundle(parent: &Path, bundle_name: &str, bin_bytes: &[u8]) -> PathBuf {
    let bundle = parent.join(bundle_name);
    let macos_bin = bundle
        .join("Contents")
        .join("MacOS")
        .join("f-office-desktop");
    write_native_executable(&macos_bin, bin_bytes);
    fs::write(
        bundle.join("Contents").join("Info.plist"),
        "<plist><dict><key>CFBundleExecutable</key><string>f-office-desktop</string></dict></plist>",
    )
    .expect("write Info.plist");
    bundle
}

type RouteMap = BTreeMap<String, (u16, Vec<u8>)>;

/// Configurable HTTP route map served by [`LocalManifestServer`].
pub struct LocalManifestServer {
    base_url: String,
    routes: Arc<Mutex<RouteMap>>,
    stop: Arc<AtomicBool>,
    signing: SigningKey,
    trusted: TrustedPublicKey,
}

fn handle_http_connection(mut stream: TcpStream, routes: &Mutex<RouteMap>) {
    let _ = stream.set_nonblocking(false);
    let mut request_line = String::new();
    let _ = BufReader::new(&stream).read_line(&mut request_line);
    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
    let (status, body) = routes
        .lock()
        .ok()
        .and_then(|map| map.get(path).cloned())
        .unwrap_or_else(|| (404, b"not found".to_vec()));
    let reason = match status {
        200 => "OK",
        500 => "Internal Server Error",
        _ => "Not Found",
    };
    let response_head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(response_head.as_bytes());
    let _ = stream.write_all(&body);
}

impl LocalManifestServer {
    /// Starts a loopback HTTP server with a deterministic Ed25519 keypair.
    pub fn start(seed_byte: u8) -> Self {
        let signing = SigningKey::from_bytes(&[seed_byte; 32]);
        let trusted = TrustedPublicKey::from_verifying_key(signing.verifying_key());
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener.set_nonblocking(true).expect("nonblocking");
        let base_url = format!("http://{}", listener.local_addr().expect("local_addr"));
        let routes: Arc<Mutex<RouteMap>> = Arc::new(Mutex::new(BTreeMap::new()));
        let routes_bg = Arc::clone(&routes);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                if let Ok((stream, _)) = listener.accept() {
                    handle_http_connection(stream, &routes_bg);
                } else {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        });

        Self {
            base_url,
            routes,
            stop,
            signing,
            trusted,
        }
    }

    /// Returns the [`UpdateConfig`] pointing at this server's `/releases.json` and trusted key.
    pub fn update_config(&self) -> UpdateConfig {
        let manifest_url = format!("{}/releases.json", self.base_url);
        UpdateConfig {
            signature_url: format!("{manifest_url}.sig"),
            manifest_url,
            trusted_key: self.trusted.clone(),
        }
    }

    /// Publishes a validly signed `releases.json`, `releases.json.sig`, and every artifact route.
    pub fn serve_signed_release(
        &self,
        version: &str,
        notes: &str,
        artifact_entries: &[(&str, &str, &[u8])], // (platform_target, filename, bytes)
    ) {
        let mut artifacts = BTreeMap::new();
        let mut guard = self.routes.lock().expect("routes lock");
        guard.clear();
        for &(target, filename, bytes) in artifact_entries {
            let route = format!("/artifacts/{filename}");
            let url = format!("{}{route}", self.base_url);
            artifacts.insert(
                target.to_owned(),
                ReleaseArtifact {
                    url,
                    sha256: sha256_hex(bytes),
                    size: bytes.len() as u64,
                    signature: hex::encode(self.signing.sign(bytes).to_bytes()),
                },
            );
            guard.insert(route, (200, bytes.to_vec()));
        }
        let manifest = ReleaseManifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            channel: Channel::CURRENT.as_str().to_owned(),
            version: version.to_owned(),
            published_at: "2026-12-22T12:00:00Z".to_owned(),
            notes_url: format!("{}/notes/{version}", self.base_url),
            notes: notes.to_owned(),
            artifacts,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).expect("manifest json");
        let sig_hex = hex::encode(self.signing.sign(&manifest_bytes).to_bytes());
        guard.insert("/releases.json".to_owned(), (200, manifest_bytes));
        guard.insert("/releases.json.sig".to_owned(), (200, sig_hex.into_bytes()));
    }

    /// Serves a validly structured `releases.json` with a deliberately bad Ed25519 signature.
    pub fn serve_bad_signature(&self, version: &str) {
        self.serve_signed_release(version, "notes", &[]);
        let mut guard = self.routes.lock().expect("routes lock");
        guard.insert(
            "/releases.json.sig".to_owned(),
            (200, "00".repeat(64).into_bytes()),
        );
    }

    /// Serves HTTP 500 on `/releases.json` to simulate a network/server failure.
    pub fn serve_network_error(&self) {
        let mut guard = self.routes.lock().expect("routes lock");
        guard.clear();
        guard.insert(
            "/releases.json".to_owned(),
            (500, b"upstream down".to_vec()),
        );
    }
}

impl Drop for LocalManifestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
