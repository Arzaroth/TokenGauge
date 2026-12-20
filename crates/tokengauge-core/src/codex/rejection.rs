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
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let auth: AuthFile = read_json(file, 1024 * 1024)?;
    let token = auth.tokens?.access_token;
    (!token.trim().is_empty()).then(|| digest(token.as_bytes()))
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

fn discard_evidence(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
        && let Ok(file) = private_file(path, File::options().write(true))
        && Evidence::decode(&file).is_some()
    {
        let _ = file.set_len(0);
    }
}

fn invalidate(path: &Path, guard: &mut File, generation: u64) -> io::Result<u64> {
    discard_evidence(path);
    let next = generation.wrapping_add(1);
    guard.rewind()?;
    guard.write_all(&next.to_le_bytes())?;
    Ok(next)
}

const RESET_PENDING: &[u8] = b"tokengauge-codex-401-reset-v1:1";
const RESET_IDLE: &[u8] = b"tokengauge-codex-401-reset-v1:0";

fn reset_marker(path: &Path) -> io::Result<Option<(File, bool)>> {
    let mut file = match private_file(path, File::options().write(true)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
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
    Ok(Some((file, pending)))
}

fn request_reset(path: &Path) -> io::Result<()> {
    let reset = path.with_extension("reset");
    if fs::symlink_metadata(&reset).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        let mut temp = tempfile::NamedTempFile::new_in(reset.parent().unwrap_or(Path::new(".")))?;
        temp.write_all(RESET_PENDING)?;
        match temp.persist_noclobber(&reset) {
            Ok(_) => return Ok(()),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.error),
        }
    }
    let (mut file, _) = reset_marker(&reset)?.ok_or(io::ErrorKind::NotFound)?;
    file.write_all(b"1")
}

// A timed-out writer cannot update the locked counter. Leave a reset for
// the lock holder or its successor, even when there is no evidence yet.
fn defer_reset(path: &Path) {
    let _ = request_reset(path);
    if Evidence::read(path).is_some() {
        discard_evidence(path);
    }
}

fn consume_reset(path: &Path, guard: &mut File, generation: u64) -> io::Result<u64> {
    let Some((mut file, true)) = reset_marker(&path.with_extension("reset"))? else {
        return Ok(generation);
    };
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
                    defer_reset(path);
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
        if self
            .update(cred.is_some(), sent.as_deref(), rejected)
            .is_err()
            && (cred.is_none() || sent == current_digest(self.auth))
        {
            defer_reset(&self.path);
        }
    }

    fn update(&self, requested: bool, sent: Option<&str>, rejected: Option<i64>) -> io::Result<()> {
        let (mut guard, generation) = lock(&self.path)?;
        let current = current_digest(self.auth);
        let prior =
            Evidence::read(&self.path).filter(|e| Some(&e.access_token_sha256) == current.as_ref());
        if requested && sent != current.as_deref() {
            if prior.is_none() {
                discard_evidence(&self.path);
            }
            return Ok(());
        }
        let Some((access_token_sha256, at)) = sent.zip(rejected) else {
            invalidate(&self.path, &mut guard, generation)?;
            return Ok(());
        };
        if Some(generation) != self.generation {
            return Ok(());
        }
        if let Some(e) = &prior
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
        if current_digest(self.auth).as_ref() != Some(&evidence.access_token_sha256) {
            discard_evidence(&self.path);
            return Ok(());
        }
        temp.persist(&self.path)?;
        consume_reset(&self.path, &mut guard, generation)?;
        Ok(())
    }
}
