//! Where the desktop app keeps its session token: the system's keychain (the macOS Keychain
//! through `security`, the Secret Service of Linux through `secret-tool`), and, where no keyring
//! answers, a file that only the user can read (`0600`) in the app's config folder, written
//! atomically. The token never goes into `config.json`, a URL or a log.
//!
//! The token reaches `security` and `secret-tool` on their standard input, never on their command
//! line, which other users of the machine can read.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use super::DesktopOs;
use super::atomic::{create_private_dir, write_atomic_private};
use super::auth::SessionToken;
use crate::channel::Channel;

/// The name of the fallback file of the session token in the app's config folder.
pub const SESSION_FILE_NAME: &str = "session-token";

/// The account name of the token's keychain item.
const KEYCHAIN_ACCOUNT: &str = "desktop-session";

/// The exit status of `security` for an item that does not exist.
const SECURITY_NOT_FOUND: i32 = 44;

/// The most bytes of a token file or of a keyring's answer.
const MAX_SECRET_BYTES: u64 = 4096;

/// Why a keyring did not do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyringError {
    /// No keyring answers: the tool is missing, or no keyring service runs.
    Unavailable(String),
    /// The keyring answered with an error.
    Failed(String),
}

/// A keyring that holds one secret for the app.
pub trait SecretBackend: Send + Sync {
    /// Stores `secret`, in place of any earlier one.
    ///
    /// # Errors
    ///
    /// Returns why the keyring did not store it.
    fn store(&self, secret: &str) -> Result<(), KeyringError>;

    /// The stored secret, or `None` when none is stored.
    ///
    /// # Errors
    ///
    /// Returns why the keyring did not answer.
    fn load(&self) -> Result<Option<String>, KeyringError>;

    /// Removes the stored secret; removing none is no error.
    ///
    /// # Errors
    ///
    /// Returns why the keyring did not remove it.
    fn clear(&self) -> Result<(), KeyringError>;
}

/// The output of a keyring tool that ran.
struct ToolOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Runs `program` with `args`, and `input` on its standard input.
fn run_tool(program: &str, args: &[&str], input: Option<&str>) -> Result<ToolOutput, KeyringError> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| KeyringError::Unavailable(format!("cannot run {program}: {err}")))?;
    let written = match (input, child.stdin.take()) {
        (Some(text), Some(mut stdin)) => stdin.write_all(text.as_bytes()),
        _ => Ok(()),
    };
    let output = child
        .wait_with_output()
        .map_err(|err| KeyringError::Failed(format!("{program} did not finish: {err}")))?;
    written.map_err(|err| KeyringError::Failed(format!("cannot write to {program}: {err}")))?;
    let mut stdout = String::new();
    let _ = output
        .stdout
        .as_slice()
        .take(MAX_SECRET_BYTES)
        .read_to_string(&mut stdout);
    Ok(ToolOutput {
        code: output.status.code(),
        stdout,
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    })
}

/// The keyring tool of a system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyringTool {
    /// The macOS Keychain, through `security`.
    Security,
    /// The Secret Service of a Linux desktop (GNOME Keyring, KWallet), through `secret-tool`.
    SecretTool,
}

/// The token's item in the system keyring that a [`KeyringTool`] reaches, under the app's
/// `service` (its bundle ID) and the token's account.
pub struct SystemKeyring {
    tool: KeyringTool,
    service: String,
}

impl SystemKeyring {
    /// The item of `service` in the keyring of `tool`.
    #[must_use]
    pub fn new(tool: KeyringTool, service: &str) -> Self {
        Self {
            tool,
            service: service.to_owned(),
        }
    }

    /// The attributes of the item in the Secret Service.
    fn attributes(&self) -> [&str; 4] {
        ["service", &self.service, "account", KEYCHAIN_ACCOUNT]
    }

    fn security_store(&self, secret: &str) -> Result<(), KeyringError> {
        // `security -i` reads the command from its standard input, so the secret is on no
        // command line. The secret and the names hold no spaces or quotes.
        let command = format!(
            "add-generic-password -U -s {} -a {KEYCHAIN_ACCOUNT} -w {secret}\n",
            self.service
        );
        let output = run_tool("security", &["-i"], Some(&command))?;
        // Its interactive mode can end with status 0 after a command failed, so the item is read
        // back to know that it holds the secret.
        if output.code == Some(0) && self.security_load()?.as_deref() == Some(secret) {
            Ok(())
        } else {
            Err(KeyringError::Failed(output.stderr))
        }
    }

    fn secret_tool_store(&self, secret: &str) -> Result<(), KeyringError> {
        let [a, b, c, d] = self.attributes();
        let output = run_tool(
            "secret-tool",
            &["store", "--label=F-Office sign-in", a, b, c, d],
            Some(secret),
        )?;
        if output.code == Some(0) {
            Ok(())
        } else {
            Err(KeyringError::Unavailable(output.stderr))
        }
    }

    fn security_load(&self) -> Result<Option<String>, KeyringError> {
        let output = run_tool(
            "security",
            &[
                "find-generic-password",
                "-s",
                &self.service,
                "-a",
                KEYCHAIN_ACCOUNT,
                "-w",
            ],
            None,
        )?;
        match output.code {
            Some(0) => Ok(Some(output.stdout.trim().to_owned())),
            Some(SECURITY_NOT_FOUND) => Ok(None),
            _ => Err(KeyringError::Failed(output.stderr)),
        }
    }

    fn secret_tool_load(&self) -> Result<Option<String>, KeyringError> {
        let [a, b, c, d] = self.attributes();
        let output = run_tool("secret-tool", &["lookup", a, b, c, d], None)?;
        match output.code {
            Some(0) => Ok(Some(output.stdout.trim().to_owned())),
            // `secret-tool` says nothing when it finds no item, and why when no keyring answers.
            Some(1) if output.stderr.is_empty() => Ok(None),
            _ => Err(KeyringError::Unavailable(output.stderr)),
        }
    }

    fn security_clear(&self) -> Result<(), KeyringError> {
        let output = run_tool(
            "security",
            &[
                "delete-generic-password",
                "-s",
                &self.service,
                "-a",
                KEYCHAIN_ACCOUNT,
            ],
            None,
        )?;
        match output.code {
            Some(0 | SECURITY_NOT_FOUND) => Ok(()),
            _ => Err(KeyringError::Failed(output.stderr)),
        }
    }

    fn secret_tool_clear(&self) -> Result<(), KeyringError> {
        let [a, b, c, d] = self.attributes();
        let output = run_tool("secret-tool", &["clear", a, b, c, d], None)?;
        match output.code {
            Some(0) => Ok(()),
            Some(1) if output.stderr.is_empty() => Ok(()),
            _ => Err(KeyringError::Unavailable(output.stderr)),
        }
    }
}

impl SecretBackend for SystemKeyring {
    fn store(&self, secret: &str) -> Result<(), KeyringError> {
        match self.tool {
            KeyringTool::Security => self.security_store(secret),
            KeyringTool::SecretTool => self.secret_tool_store(secret),
        }
    }

    fn load(&self) -> Result<Option<String>, KeyringError> {
        match self.tool {
            KeyringTool::Security => self.security_load(),
            KeyringTool::SecretTool => self.secret_tool_load(),
        }
    }

    fn clear(&self) -> Result<(), KeyringError> {
        match self.tool {
            KeyringTool::Security => self.security_clear(),
            KeyringTool::SecretTool => self.secret_tool_clear(),
        }
    }
}

/// Where [`SessionStore::save`] put the token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredIn {
    /// The system's keychain.
    Keyring,
    /// The fallback file, which only the user can read.
    File,
}

/// The store of the app's session token: the keychain first, the fallback file where no keyring
/// answers.
pub struct SessionStore {
    backend: Option<Box<dyn SecretBackend>>,
    fallback: Option<PathBuf>,
}

impl SessionStore {
    /// A store of the keyring `backend` (none on a system without one) with the fallback file
    /// `fallback` (none keeps the token in the keyring alone).
    #[must_use]
    pub fn new(backend: Option<Box<dyn SecretBackend>>, fallback: Option<PathBuf>) -> Self {
        Self { backend, fallback }
    }

    /// The store of this system: the macOS Keychain, the Secret Service elsewhere on Unix, no
    /// keyring on Windows, and the fallback file in the config folder of `channel`.
    #[must_use]
    pub fn system(channel: Channel) -> Self {
        let service = channel.meta().bundle_id;
        let tool = match DesktopOs::current() {
            DesktopOs::MacOs => Some(KeyringTool::Security),
            DesktopOs::Unix => Some(KeyringTool::SecretTool),
            DesktopOs::Windows => None,
        };
        let backend = tool
            .map(|tool| -> Box<dyn SecretBackend> { Box::new(SystemKeyring::new(tool, service)) });
        let fallback =
            super::config::config_dir_for_channel(channel, std::env::consts::OS, |key| {
                std::env::var(key).ok()
            })
            .map(|dir| dir.join(SESSION_FILE_NAME));
        Self::new(backend, fallback)
    }

    /// Stores `token`: in the keyring, and else in the fallback file. A token in the keyring
    /// removes any fallback file, so that no copy stays on disk.
    ///
    /// # Errors
    ///
    /// Returns the error of writing the fallback file when no keyring took the token.
    pub fn save(&self, token: &SessionToken) -> io::Result<StoredIn> {
        if let Some(backend) = &self.backend
            && backend.store(token.expose()).is_ok()
        {
            self.remove_fallback()?;
            return Ok(StoredIn::Keyring);
        }
        let Some(path) = self.fallback.as_deref() else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no keyring answers and the app has no config folder",
            ));
        };
        if let Some(dir) = path.parent() {
            create_private_dir(dir)?;
        }
        write_atomic_private(path, token.expose().as_bytes())?;
        Ok(StoredIn::File)
    }

    /// The stored token: the keyring's, else the fallback file's. A stored value that is no
    /// token counts as none.
    #[must_use]
    pub fn load(&self) -> Option<SessionToken> {
        if let Some(backend) = &self.backend
            && let Ok(Some(secret)) = backend.load()
            && let Some(token) = SessionToken::parse(&secret)
        {
            return Some(token);
        }
        let path = self.fallback.as_deref()?;
        let meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let mut text = String::new();
        fs::File::open(path)
            .ok()?
            .take(MAX_SECRET_BYTES)
            .read_to_string(&mut text)
            .ok()?;
        SessionToken::parse(&text)
    }

    /// Removes the token from the keyring and the fallback file.
    ///
    /// # Errors
    ///
    /// Returns the error of removing the fallback file, or the keyring's error of a keyring that
    /// answered.
    pub fn clear(&self) -> io::Result<()> {
        let keyring = self
            .backend
            .as_ref()
            .map_or(Ok(()), |backend| backend.clear());
        self.remove_fallback()?;
        match keyring {
            Ok(()) | Err(KeyringError::Unavailable(_)) => Ok(()),
            Err(KeyringError::Failed(detail)) => Err(io::Error::other(detail)),
        }
    }

    fn remove_fallback(&self) -> io::Result<()> {
        let Some(path) = self.fallback.as_deref() else {
            return Ok(());
        };
        match fs::remove_file(path) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        }
    }
}

/// A keyring in memory for the tests, which can say that no keyring answers.
#[cfg(test)]
pub(crate) struct MemoryKeyring {
    secret: std::sync::Mutex<Option<String>>,
    available: bool,
}

#[cfg(test)]
impl MemoryKeyring {
    /// An empty keyring that answers when `available`.
    pub(crate) fn new(available: bool) -> Self {
        Self {
            secret: std::sync::Mutex::new(None),
            available,
        }
    }
}

#[cfg(test)]
impl SecretBackend for MemoryKeyring {
    fn store(&self, secret: &str) -> Result<(), KeyringError> {
        if !self.available {
            return Err(KeyringError::Unavailable("no daemon".to_owned()));
        }
        *self.secret.lock().expect("lock") = Some(secret.to_owned());
        Ok(())
    }

    fn load(&self) -> Result<Option<String>, KeyringError> {
        if !self.available {
            return Err(KeyringError::Unavailable("no daemon".to_owned()));
        }
        Ok(self.secret.lock().expect("lock").clone())
    }

    fn clear(&self) -> Result<(), KeyringError> {
        *self.secret.lock().expect("lock") = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{MemoryKeyring, SessionStore, StoredIn};
    use crate::host::desktop::auth::SessionToken;

    fn temp_dir(label: &str) -> PathBuf {
        static IDS: AtomicU64 = AtomicU64::new(0);
        let id = IDS.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "f-office-keychain-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn token(fill: char) -> SessionToken {
        SessionToken::parse(&format!("fo_sess_{}", fill.to_string().repeat(43))).expect("token")
    }

    #[test]
    fn a_keyring_keeps_the_token_and_no_file_stays_on_disk() {
        let dir = temp_dir("keyring");
        let file = dir.join("config").join("session-token");
        let keyring = MemoryKeyring::new(true);
        // A file left from a time without a keyring goes away once the keyring has the token.
        fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
        fs::write(&file, token('o').expose()).expect("old file");
        let store = SessionStore::new(Some(Box::new(keyring)), Some(file.clone()));
        assert_eq!(store.save(&token('a')).expect("save"), StoredIn::Keyring);
        assert!(!file.exists());
        assert_eq!(store.load(), Some(token('a')));
        store.clear().expect("clear");
        assert_eq!(store.load(), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn without_a_keyring_the_token_goes_to_an_owner_only_file_that_sign_out_wipes() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = temp_dir("file");
        let config = dir.join("f-office");
        let file = config.join("session-token");
        let store = SessionStore::new(None, Some(file.clone()));
        assert_eq!(store.load(), None);
        assert_eq!(store.save(&token('b')).expect("save"), StoredIn::File);
        let mode =
            |path: &std::path::Path| fs::metadata(path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600, "the token file is the user's alone");
        assert_eq!(
            mode(&config),
            0o700,
            "a new config folder is the user's alone"
        );
        assert_eq!(
            fs::read_to_string(&file).expect("read"),
            token('b').expose()
        );
        assert_eq!(store.load(), Some(token('b')));

        // A second sign-in replaces the token in place.
        assert_eq!(store.save(&token('c')).expect("save"), StoredIn::File);
        assert_eq!(store.load(), Some(token('c')));

        // A file that holds no token is no session.
        fs::write(&file, "not a token").expect("write");
        assert_eq!(store.load(), None);

        store.save(&token('d')).expect("save");
        store.clear().expect("sign out");
        assert!(!file.exists(), "sign-out removes the file");
        assert_eq!(store.load(), None);
        store.clear().expect("signing out twice is no error");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_in_place_of_the_token_file_is_neither_read_nor_written() {
        use std::os::unix::fs::symlink;

        let dir = temp_dir("symlink");
        fs::create_dir_all(&dir).expect("mkdir");
        let target = dir.join("elsewhere");
        fs::write(&target, token('e').expose()).expect("write target");
        let file = dir.join("session-token");
        symlink(&target, &file).expect("symlink");
        let store = SessionStore::new(None, Some(file.clone()));
        assert_eq!(store.load(), None, "a symlink is not read");
        assert!(
            store.save(&token('f')).is_err(),
            "a symlink is not written through"
        );
        assert_eq!(
            fs::read_to_string(&target).expect("read target"),
            token('e').expose()
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
