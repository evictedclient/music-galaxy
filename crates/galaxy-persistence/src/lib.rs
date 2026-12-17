//! Local persistence for Music Galaxy.
//!
//! Stores non-secret settings, the cached library and an opaque OAuth session
//! payload as JSON files under one application data directory. Writes are
//! atomic (same-directory temp file, `sync_all`, then rename) and the library
//! keeps a one-generation backup so a damaged cache can be recovered.
//!
//! Session content is treated as opaque: it is never logged, parsed or included
//! in error messages here.

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use galaxy_core::{AppSettings, Library};

const SETTINGS_FILE: &str = "settings.json";
const LIBRARY_FILE: &str = "library.json";
const LIBRARY_BACKUP_FILE: &str = "library.backup.json";
const SESSION_FILE: &str = "session.json";

/// Environment override for tests, portable installs and advanced setups.
pub const DATA_DIR_ENV: &str = "MUSIC_GALAXY_DATA_DIR";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Errors returned by write operations.
///
/// Read helpers deliberately swallow missing/corrupt data and return defaults
/// or `None`; they never expose file content. Session payloads are never parsed
/// as JSON here, so their contents cannot appear in an error.
#[derive(Debug)]
pub enum StoreError {
    Io(io::Error),
    Json(serde_json::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Io(err) => write!(f, "store I/O error: {err}"),
            StoreError::Json(err) => write!(f, "store JSON error: {err}"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Io(err) => Some(err),
            StoreError::Json(err) => Some(err),
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(err: io::Error) -> Self {
        StoreError::Io(err)
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(err: serde_json::Error) -> Self {
        StoreError::Json(err)
    }
}

pub type StoreResult<T> = Result<T, StoreError>;

/// A handle to the local Music Galaxy data directory.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// Discover the platform data directory without panicking.
    ///
    /// Priority:
    /// 1. `MUSIC_GALAXY_DATA_DIR` when set and non-empty.
    /// 2. Windows: `%APPDATA%\MusicGalaxy` (or `%USERPROFILE%\AppData\Roaming\MusicGalaxy`).
    /// 3. Other platforms: `$XDG_DATA_HOME/music-galaxy` or
    ///    `$HOME/.local/share/music-galaxy`.
    /// 4. A per-user fallback under the system temp directory.
    pub fn discover() -> Self {
        let root = resolve_root(cfg!(windows), |key| std::env::var_os(key));
        Self { root }
    }

    /// Open a store rooted at an explicit directory.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn settings_path(&self) -> PathBuf {
        self.root.join(SETTINGS_FILE)
    }

    fn library_path(&self) -> PathBuf {
        self.root.join(LIBRARY_FILE)
    }

    fn library_backup_path(&self) -> PathBuf {
        self.root.join(LIBRARY_BACKUP_FILE)
    }

    fn session_path(&self) -> PathBuf {
        self.root.join(SESSION_FILE)
    }

    /// Load settings. Missing, unreadable or corrupt files return defaults.
    pub fn load_settings(&self) -> AppSettings {
        match fs::read(self.settings_path()) {
            Ok(bytes) => serde_json::from_slice::<AppSettings>(&bytes).unwrap_or_default(),
            Err(_) => AppSettings::default(),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> StoreResult<()> {
        let mut bytes = serde_json::to_vec_pretty(settings)?;
        bytes.push(b'\n');
        self.atomic_write(&self.settings_path(), &bytes)
    }

    /// Load the cached library. If `library.json` is missing or corrupt, a
    /// valid `library.backup.json` is used instead. Returns `None` when neither
    /// file holds a readable library.
    pub fn load_library(&self) -> Option<Library> {
        if let Some(lib) = read_library(&self.library_path()) {
            return Some(lib);
        }
        read_library(&self.library_backup_path())
    }

    /// Save the library atomically.
    ///
    /// Before `library.json` is replaced, its current valid contents are copied
    /// to `library.backup.json`. If the existing main file is corrupt, the last
    /// known good backup is preserved rather than overwritten with bad data.
    pub fn save_library(&self, library: &Library) -> StoreResult<()> {
        let mut bytes = serde_json::to_vec_pretty(library)?;
        bytes.push(b'\n');

        // Preserve the previous *valid* library as the backup.
        match fs::read(self.library_path()) {
            Ok(existing) => {
                if serde_json::from_slice::<Library>(&existing).is_ok() {
                    self.atomic_write(&self.library_backup_path(), &existing)?;
                }
                // Corrupt existing main file: leave the previous backup intact.
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(StoreError::Io(err)),
        }

        self.atomic_write(&self.library_path(), &bytes)
    }

    /// Read the opaque session payload (`session.json`), if present and non-empty.
    pub fn load_session_json(&self) -> Option<String> {
        fs::read_to_string(self.session_path())
            .ok()
            .filter(|text| !text.trim().is_empty())
    }

    /// Atomically write the opaque session payload. The content is never logged.
    pub fn save_session_json(&self, json: &str) -> StoreResult<()> {
        self.atomic_write(&self.session_path(), json.as_bytes())
    }

    /// Remove the stored session. Removing a missing file is not an error.
    pub fn clear_session(&self) -> StoreResult<()> {
        match fs::remove_file(self.session_path()) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(StoreError::Io(err)),
        }
    }

    /// Create the directory tree (used before first write and by the app at startup).
    pub fn ensure_root(&self) -> StoreResult<()> {
        fs::create_dir_all(&self.root)?;
        Ok(())
    }

    /// Write `bytes` to `path` via a unique temp file in the same directory:
    /// write, flush, `sync_all`, then rename over the destination. The temp
    /// file is removed if any step fails.
    fn atomic_write(&self, path: &Path, bytes: &[u8]) -> StoreResult<()> {
        fs::create_dir_all(&self.root)?;

        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("data");
        let (tmp_path, mut file) = self.create_temp_file(file_name)?;

        let result = (|| -> StoreResult<()> {
            file.write_all(bytes)?;
            file.flush()?;
            file.sync_all()?;
            drop(file);
            // `fs::rename` replaces an existing destination file on Windows
            // (MoveFileEx with MOVEFILE_REPLACE_EXISTING) and on Unix.
            fs::rename(&tmp_path, path)?;
            Ok(())
        })();

        if result.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        result
    }

    fn create_temp_file(&self, file_name: &str) -> StoreResult<(PathBuf, File)> {
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for _ in 0..32 {
            let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate = self
                .root
                .join(format!(".{file_name}.tmp-{pid}-{nanos}-{n}"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(file) => return Ok((candidate, file)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(StoreError::Io(err)),
            }
        }
        Err(StoreError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate a unique temporary file",
        )))
    }
}

fn read_library(path: &Path) -> Option<Library> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice::<Library>(&bytes).ok()
}

/// Resolve the data directory from an injected environment lookup. Split out
/// from [`Store::discover`] so platform rules are testable without mutating
/// process environment variables.
fn resolve_root(is_windows: bool, get: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    let non_empty = |key: &str| get(key).filter(|value| !value.is_empty());

    if let Some(override_dir) = non_empty(DATA_DIR_ENV) {
        return PathBuf::from(override_dir);
    }

    if is_windows {
        if let Some(appdata) = non_empty("APPDATA") {
            let mut path = PathBuf::from(appdata);
            path.push("MusicGalaxy");
            return path;
        }
        if let Some(profile) = non_empty("USERPROFILE") {
            let mut path = PathBuf::from(profile);
            path.push("AppData");
            path.push("Roaming");
            path.push("MusicGalaxy");
            return path;
        }
    } else {
        if let Some(xdg) = non_empty("XDG_DATA_HOME") {
            let mut path = PathBuf::from(xdg);
            path.push("music-galaxy");
            return path;
        }
        if let Some(home) = non_empty("HOME") {
            let mut path = PathBuf::from(home);
            path.push(".local");
            path.push("share");
            path.push("music-galaxy");
            return path;
        }
    }

    // Last resort: still deterministic and per-user, and never panics.
    let mut fallback = std::env::temp_dir();
    fallback.push(format!("MusicGalaxy-{}-data", std::process::id()));
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;
    use galaxy_core::demo::demo_library;
    use std::ffi::OsString;
    use std::sync::Mutex;

    static ENV_MUTEX: Mutex<()> = Mutex::new(());

    struct TempRoot {
        path: PathBuf,
    }

    impl TempRoot {
        fn new(label: &str) -> Self {
            let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "music-galaxy-persist-{label}-{}-{nanos}-{n}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp test root");
            Self { path }
        }

        fn store(&self) -> Store {
            Store::at(&self.path)
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn temp_entries(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(root)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    fn assert_no_temp_files(root: &Path) {
        for name in temp_entries(root) {
            assert!(
                !name.contains(".tmp-"),
                "temporary file left behind: {name}"
            );
        }
    }

    fn sample_library(owner: &str) -> Library {
        let mut lib = demo_library(1_797_000_000);
        lib.owner_name = owner.to_string();
        lib
    }

    #[test]
    fn settings_round_trip_and_defaults_on_missing_root() {
        let tmp = TempRoot::new("settings");
        let store = tmp.store();
        // Root does not exist yet? It does, but files are absent.
        assert_eq!(store.load_settings(), AppSettings::default());

        let settings = AppSettings {
            spotify_client_id: "client-id-example".into(),
            spotify_redirect_port: 9123,
            soloist_device_name: "Study Speaker".into(),
            ambient_audio: false,
            visual: galaxy_core::settings::VisualSettings {
                spacing: 1.17,
                orbits: false,
                ..Default::default()
            },
            ..AppSettings::default()
        };

        store.save_settings(&settings).expect("save settings");
        assert!(store.root().join(SETTINGS_FILE).is_file());
        assert_eq!(store.load_settings(), settings);
        assert_no_temp_files(store.root());
    }

    #[test]
    fn library_round_trip_rotates_backup_and_leaves_no_temp_files() {
        let tmp = TempRoot::new("library-roundtrip");
        let store = tmp.store();
        assert!(store.load_library().is_none());

        let first = sample_library("First Observatory");
        let mut second = first.clone();
        second.owner_name = "Second Observatory".into();
        second.tracks[0].favourite = !second.tracks[0].favourite;

        store.save_library(&first).expect("save first");
        assert!(store.load_library().unwrap() == first);
        assert!(!store.library_backup_path().exists());

        store.save_library(&second).expect("save second");
        assert!(store.load_library().unwrap() == second);
        let backup = read_library(&store.library_backup_path()).expect("backup exists and parses");
        assert_eq!(backup, first);
        assert_no_temp_files(store.root());
    }

    #[test]
    fn corrupt_settings_fall_back_to_default() {
        let tmp = TempRoot::new("bad-settings");
        let store = tmp.store();
        fs::write(store.settings_path(), b"{ not valid json !!").unwrap();
        assert_eq!(store.load_settings(), AppSettings::default());

        // Also handles a file with valid JSON but the wrong shape.
        fs::write(store.settings_path(), b"[1, 2, 3]").unwrap();
        assert_eq!(store.load_settings(), AppSettings::default());
    }

    #[test]
    fn corrupt_library_recovers_from_backup() {
        let tmp = TempRoot::new("recover");
        let store = tmp.store();
        let good_old = sample_library("Good Old");
        let good_new = sample_library("Good New");
        store.save_library(&good_old).unwrap();
        store.save_library(&good_new).unwrap();
        // backup now holds good_old; damage the main file.
        fs::write(store.library_path(), b"{\"source\": broken").unwrap();
        let recovered = store.load_library().expect("recover from backup");
        assert_eq!(recovered, good_old);
    }

    #[test]
    fn corrupt_library_without_backup_returns_none() {
        let tmp = TempRoot::new("no-backup");
        let store = tmp.store();
        fs::write(store.library_path(), b"totally not JSON").unwrap();
        assert!(store.load_library().is_none());

        let tmp2 = TempRoot::new("bad-backup");
        let store2 = tmp2.store();
        fs::write(store2.library_path(), b"corrupt main").unwrap();
        fs::write(store2.library_backup_path(), b"corrupt backup").unwrap();
        assert!(store2.load_library().is_none());
    }

    #[test]
    fn saving_over_corrupt_library_preserves_previous_backup() {
        let tmp = TempRoot::new("preserve-backup");
        let store = tmp.store();
        let first = sample_library("Backup Generation");
        let mut second = first.clone();
        second.owner_name = "Second".into();
        let third = sample_library("Third");
        store.save_library(&first).unwrap();
        store.save_library(&second).unwrap();
        // Main is now damaged; backup still holds `first`.
        fs::write(store.library_path(), b"garbage main").unwrap();

        store.save_library(&third).expect("save over corrupt main");
        // The corrupt main must not have overwritten the good backup.
        let backup = read_library(&store.library_backup_path()).expect("backup intact");
        assert_eq!(backup, first);
        assert_eq!(store.load_library().unwrap(), third);
        assert_no_temp_files(store.root());
    }

    #[test]
    fn session_round_trip_and_clear() {
        let tmp = TempRoot::new("session");
        let store = tmp.store();
        assert_eq!(store.load_session_json(), None);
        // Clearing missing state is fine.
        store.clear_session().expect("clear missing session is ok");

        let payload = r#"{"access_token":"opaque-value","refresh_token":"opaque-refresh"}"#;
        store.save_session_json(payload).expect("save session");
        assert!(store.root().join(SESSION_FILE).is_file());
        assert_eq!(store.load_session_json().as_deref(), Some(payload));

        store.save_session_json("{\"rotated\":true}").unwrap();
        assert_eq!(
            store.load_session_json().as_deref(),
            Some("{\"rotated\":true}")
        );
        assert_no_temp_files(store.root());

        store.clear_session().expect("clear session");
        assert_eq!(store.load_session_json(), None);
        assert!(!store.root().join(SESSION_FILE).exists());
        // Idempotent second clear.
        store.clear_session().expect("clear missing again");
    }

    #[test]
    fn empty_session_file_reads_as_missing() {
        let tmp = TempRoot::new("empty-session");
        let store = tmp.store();
        fs::write(store.session_path(), b"   \n").unwrap();
        assert_eq!(store.load_session_json(), None);
    }

    #[test]
    fn platform_root_resolution_rules() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| -> Option<OsString> {
                pairs
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| OsString::from(v))
            }
        };

        // Override wins on every platform, even when platform vars are present.
        let override_cases = env(&[
            ("MUSIC_GALAXY_DATA_DIR", "/custom/mg"),
            ("APPDATA", "/win/appdata"),
            ("XDG_DATA_HOME", "/xdg"),
        ]);
        assert_eq!(
            resolve_root(true, override_cases),
            PathBuf::from("/custom/mg")
        );
        let override_cases = env(&[
            ("MUSIC_GALAXY_DATA_DIR", "/custom/mg"),
            ("APPDATA", "/win/appdata"),
            ("XDG_DATA_HOME", "/xdg"),
        ]);
        assert_eq!(
            resolve_root(false, override_cases),
            PathBuf::from("/custom/mg")
        );

        // Empty override is ignored.
        let empty_override = env(&[("MUSIC_GALAXY_DATA_DIR", ""), ("APPDATA", "/win/appdata")]);
        assert_eq!(
            resolve_root(true, empty_override),
            PathBuf::from("/win/appdata").join("MusicGalaxy")
        );

        let win = env(&[("APPDATA", "C:/Users/me/AppData/Roaming")]);
        assert_eq!(
            resolve_root(true, win),
            PathBuf::from("C:/Users/me/AppData/Roaming").join("MusicGalaxy")
        );
        let win_fallback = env(&[("USERPROFILE", "C:/Users/me")]);
        assert_eq!(
            resolve_root(true, win_fallback),
            PathBuf::from("C:/Users/me")
                .join("AppData")
                .join("Roaming")
                .join("MusicGalaxy")
        );

        let xdg = env(&[("XDG_DATA_HOME", "/home/me/.data")]);
        assert_eq!(
            resolve_root(false, xdg),
            PathBuf::from("/home/me/.data").join("music-galaxy")
        );
        let home = env(&[("HOME", "/home/me")]);
        assert_eq!(
            resolve_root(false, home),
            PathBuf::from("/home/me")
                .join(".local")
                .join("share")
                .join("music-galaxy")
        );

        // No environment at all still returns a usable absolute-ish fallback.
        let none = env(&[]);
        let fallback = resolve_root(false, none);
        assert!(fallback.starts_with(std::env::temp_dir()));
    }

    #[test]
    fn discover_honours_data_dir_environment_override() {
        struct EnvGuard {
            previous: Option<OsString>,
        }
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                match &self.previous {
                    Some(value) => std::env::set_var(DATA_DIR_ENV, value),
                    None => std::env::remove_var(DATA_DIR_ENV),
                }
            }
        }

        let _lock = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = TempRoot::new("discover-env");
        let custom = tmp.path.join("nested").join("data");
        let previous = std::env::var_os(DATA_DIR_ENV);
        let _guard = EnvGuard { previous };
        std::env::set_var(DATA_DIR_ENV, &custom);

        let store = Store::discover();
        assert_eq!(store.root(), custom.as_path());

        // A store discovered from env works end-to-end even before the root exists.
        assert!(store.load_settings() == AppSettings::default());
        store
            .save_settings(&AppSettings::default())
            .expect("save via discovered store");
        assert!(custom.join(SETTINGS_FILE).is_file());
        assert_no_temp_files(&custom);
    }

    #[test]
    fn errors_display_without_session_content() {
        let tmp = TempRoot::new("errors");
        let store = tmp.store();
        // Make the destination a directory so the rename over it fails.
        fs::create_dir_all(store.session_path()).unwrap();
        let secret = "SUPER-SECRET-SESSION-PAYLOAD";
        let err = store
            .save_session_json(secret)
            .expect_err("rename over directory fails");
        let message = format!("{err} {err:?}");
        assert!(
            !message.contains(secret),
            "error leaked session content: {message}"
        );
        // Failure path cleans up its temp file.
        assert_no_temp_files(store.root());
    }
}
