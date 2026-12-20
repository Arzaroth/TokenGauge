use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use inferfolio::credentials::digest;
use serde::{Deserialize, Serialize};

use super::{AuthFile, Credential};

const MAX_GAP_MS: i64 = 30 * 60 * 1000;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Evidence {
    version: u8,
    access_token_sha256: String,
    first_rejected_at_ms: i64,
    last_rejected_at_ms: i64,
}

impl Evidence {
    fn read(path: &Path) -> Option<Self> {
        Self::decode(&private_file(path, &mut File::options()).ok()?)
    }

    fn decode(file: &File) -> Option<Self> {
        read_json::<Self>(file, 1024).filter(|e| e.version == 1)
    }
}

fn private_file(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x00200000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let owner = dirs::home_dir()
            .and_then(|home| fs::metadata(home).ok())
            .map(|m| m.uid());
        if owner != Some(meta.uid()) || meta.mode() & 0o077 != 0 || meta.nlink() != 1 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(file)
}

fn read_json<T: serde::de::DeserializeOwned>(file: impl Read, limit: u64) -> Option<T> {
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > limit {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn current_digest(path: &Path) -> Option<String> {
    current_login(path).map(|login| login.digest)
}

#[derive(PartialEq)]
struct LiveLogin {
    digest: String,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    file_id: (u64, u64),
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(not(unix))]
    created: Option<std::time::SystemTime>,
}

fn current_login(path: &Path) -> Option<LiveLogin> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;

    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    let auth: AuthFile = read_json(file, 1024 * 1024)?;
    let token = auth.tokens?.access_token;
    (!token.trim().is_empty()).then(|| LiveLogin {
        digest: digest(token.as_bytes()),
        modified: metadata.modified().ok(),
        #[cfg(unix)]
        file_id: (metadata.dev(), metadata.ino()),
        #[cfg(unix)]
        changed: (metadata.ctime(), metadata.ctime_nsec()),
        #[cfg(not(unix))]
        created: metadata.created().ok(),
    })
}

// A reset advances the counter even with no evidence on disk. A request
// spanning that reset cannot recreate the interval. Never lock across HTTP.
fn lock(path: &Path) -> io::Result<(File, u64)> {
    let mut file = private_file(
        &path.with_extension("lock"),
        File::options().write(true).create(true),
    )?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if start.elapsed() < Duration::from_millis(100) => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(e) => return Err(e.into()),
        }
    }
    let mut bytes = [0; 8];
    match file.metadata()?.len() {
        0 => (),
        8 => file.read_exact(&mut bytes)?,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    }
    let generation = consume_reset(path, &mut file, u64::from_le_bytes(bytes))?;
    Ok((file, generation))
}

fn evidence_for_reset(path: &Path) -> Option<(File, Evidence)> {
    let file = private_file(path, File::options().write(true))
        .or_else(|_| private_file(path, &mut File::options()))
        .ok()?;
    let evidence = Evidence::decode(&file)?;
    Some((file, evidence))
}

fn invalidate_handle(file: File) -> io::Result<()> {
    let result = file.set_len(0);
    #[cfg(unix)]
    if result.is_err() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta = file.metadata()?;
        if meta.nlink() == 1 && meta.mode() & 0o7777 == 0o400 {
            file.set_permissions(fs::Permissions::from_mode(0o000))?;
        }
    }
    result
}

fn discard_evidence(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => invalidate_handle(evidence_for_reset(path).ok_or(e)?.0),
    }
}

fn invalidate(path: &Path, guard: &mut File, generation: u64) -> io::Result<u64> {
    let next = generation.wrapping_add(1);
    guard.rewind()?;
    guard.write_all(&next.to_le_bytes())?;
    if let Err(error) = discard_evidence(path) {
        let (mut marker, _) = reset_marker(path)?;
        marker.write_all(b"1")?;
        return Err(error);
    }
    Ok(next)
}

const RESET_PENDING: &[u8] = b"tokengauge-codex-401-reset-v1:1";
const RESET_IDLE: &[u8] = b"tokengauge-codex-401-reset-v1:0";

fn reset_marker(path: &Path) -> io::Result<(File, bool)> {
    let reset = path.with_extension("reset");
    let open = || private_file(&reset, File::options().write(true));
    let mut file = match open() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut temp =
                tempfile::NamedTempFile::new_in(reset.parent().unwrap_or(Path::new(".")))?;
            temp.write_all(RESET_IDLE)?;
            match temp.persist_noclobber(&reset) {
                Ok(mut file) => {
                    file.seek_relative(-1)?;
                    return Ok((file, false));
                }
                Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => open()?,
                Err(e) => return Err(e.error),
            }
        }
        result => result?,
    };
    let mut bytes = [0; RESET_PENDING.len()];
    if file.metadata()?.len() != bytes.len() as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    file.read_exact(&mut bytes)?;
    let pending = match bytes.as_slice() {
        RESET_PENDING => true,
        RESET_IDLE => false,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    file.seek_relative(-1)?;
    Ok((file, pending))
}

// Outside the lock only the file opened before signalling belongs to this reset.
pub(super) fn signal_reset(path: &Path, preserve: Option<&str>) -> Option<File> {
    let prior = evidence_for_reset(path);
    if let Some(token) = preserve
        && prior
            .as_ref()
            .is_none_or(|(_, e)| e.access_token_sha256 == token)
    {
        return None;
    }
    if let Ok((mut marker, _)) = reset_marker(path) {
        let _ = marker.write_all(b"1");
    }
    prior.map(|(file, _)| file)
}

fn defer_reset(path: &Path, preserve: Option<&str>) {
    if let Some(file) = signal_reset(path, preserve) {
        let _ = invalidate_handle(file);
    }
}

fn consume_reset(path: &Path, guard: &mut File, generation: u64) -> io::Result<u64> {
    let (mut file, pending) = reset_marker(path)?;
    if !pending {
        return Ok(generation);
    }
    let next = invalidate(path, guard, generation)?;
    file.write_all(b"0")?;
    Ok(next)
}

pub(super) struct Observation<'a> {
    path: PathBuf,
    auth: &'a Path,
    generation: Option<u64>,
    last_at_start: Option<i64>,
}

impl<'a> Observation<'a> {
    pub(super) fn begin(cache: &Path, auth: &'a Path) -> Option<Self> {
        let dir = cache.parent()?;
        let path = crate::statefiles::codex_rejection_path(cache);
        let name = cache.file_name()?;
        if [
            &path,
            &path.with_extension("lock"),
            &path.with_extension("reset"),
        ]
        .iter()
        .any(|reserved| {
            reserved
                .file_name()
                .is_some_and(|file| file.eq_ignore_ascii_case(name))
        }) {
            return None;
        }
        if !dir.as_os_str().is_empty() {
            fs::create_dir_all(dir).ok()?;
            if !fs::symlink_metadata(dir).ok()?.is_dir() {
                return None;
            }
        }
        let mut observation = Self {
            path,
            auth,
            generation: None,
            last_at_start: None,
        };
        let path = &observation.path;
        let (mut guard, mut generation) = match lock(path) {
            Ok(locked) => locked,
            Err(error) => {
                if error.kind() == io::ErrorKind::WouldBlock {
                    defer_reset(path, current_digest(auth).as_deref());
                }
                return Some(observation);
            }
        };
        if let Some(prior) = Evidence::read(path) {
            if current_digest(auth).as_ref() == Some(&prior.access_token_sha256) {
                observation.last_at_start = Some(prior.last_rejected_at_ms);
            } else {
                generation = invalidate(path, &mut guard, generation).ok()?;
            }
        }
        observation.generation = Some(generation);
        Some(observation)
    }

    pub(super) fn clear(&self) {
        self.record(None, None);
    }

    pub(super) fn finish(&self, cred: &Credential, status: Option<reqwest::StatusCode>, at: i64) {
        let rejected = (status == Some(reqwest::StatusCode::UNAUTHORIZED) && at > 0).then_some(at);
        self.record(Some(cred), rejected);
    }

    fn record(&self, cred: Option<&Credential>, rejected: Option<i64>) {
        let sent = cred
            .filter(|c| c.source == "oauth" && !c.tokens.access_token.trim().is_empty())
            .map(|c| digest(c.tokens.access_token.as_bytes()));
        if let Err(error) = self.update(cred.is_some(), sent.as_deref(), rejected, |temp| {
            temp.persist(&self.path)?;
            Ok(())
        }) && (cred.is_none() || sent == current_digest(self.auth))
        {
            let preserve = sent
                .as_deref()
                .filter(|_| error.kind() == io::ErrorKind::WouldBlock && rejected.is_some());
            defer_reset(&self.path, preserve);
        }
    }

    pub(super) fn update(
        &self,
        requested: bool,
        sent: Option<&str>,
        rejected: Option<i64>,
        persist: impl FnOnce(tempfile::NamedTempFile) -> io::Result<()>,
    ) -> io::Result<()> {
        let (mut guard, generation) = lock(&self.path)?;
        let current = current_digest(self.auth);
        let stored = Evidence::read(&self.path);
        let prior = stored
            .as_ref()
            .filter(|e| Some(&e.access_token_sha256) == current.as_ref());
        if requested && sent != current.as_deref() {
            if prior.is_none() {
                discard_evidence(&self.path)?;
            }
            return Ok(());
        }
        let Some((access_token_sha256, at)) = sent.zip(rejected) else {
            invalidate(&self.path, &mut guard, generation)?;
            return Ok(());
        };
        if Some(generation) != self.generation {
            if stored.is_some() && prior.is_none() {
                invalidate(&self.path, &mut guard, generation)?;
            }
            return Ok(());
        }
        if let Some(e) = prior
            && at < e.last_rejected_at_ms
            && Some(e.last_rejected_at_ms) != self.last_at_start
        {
            return Ok(());
        }
        let first = prior
            .filter(|e| {
                0 < e.first_rejected_at_ms
                    && e.first_rejected_at_ms <= e.last_rejected_at_ms
                    && e.last_rejected_at_ms <= at
                    && at - e.last_rejected_at_ms <= MAX_GAP_MS
            })
            .map_or(at, |e| e.first_rejected_at_ms);
        let evidence = Evidence {
            version: 1,
            access_token_sha256: access_token_sha256.to_owned(),
            first_rejected_at_ms: first,
            last_rejected_at_ms: at,
        };
        let mut temp =
            tempfile::NamedTempFile::new_in(self.path.parent().unwrap_or(Path::new(".")))?;
        serde_json::to_writer(&mut temp, &evidence)?;
        if consume_reset(&self.path, &mut guard, generation)? != generation {
            return Ok(());
        }
        let before = current_login(self.auth);
        if before.as_ref().map(|login| &login.digest) != Some(&evidence.access_token_sha256) {
            invalidate(&self.path, &mut guard, generation)?;
            return Ok(());
        }
        persist(temp)?;
        if current_login(self.auth) != before {
            invalidate(&self.path, &mut guard, generation)?;
            return Ok(());
        }
        consume_reset(&self.path, &mut guard, generation)?;
        Ok(())
    }
}
