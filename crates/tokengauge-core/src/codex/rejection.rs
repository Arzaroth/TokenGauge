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
        read_json::<Self>(private_file(path, false).ok()?, 1024).filter(|e| e.version == 1)
    }
}

fn private_file(path: &Path, create: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(create).create(create);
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

fn read_json<T: serde::de::DeserializeOwned>(file: File, limit: u64) -> Option<T> {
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
    let mut file = private_file(&path.with_extension("lock"), true)?;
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
    Ok((file, u64::from_le_bytes(bytes)))
}

fn invalidate(path: &Path, guard: &mut File, generation: u64) -> io::Result<u64> {
    let _ = fs::remove_file(path);
    let next = generation.wrapping_add(1);
    guard.rewind()?;
    guard.write_all(&next.to_le_bytes())?;
    Ok(next)
}

pub(super) struct Observation<'a> {
    path: PathBuf,
    auth: &'a Path,
    generation: u64,
}

impl<'a> Observation<'a> {
    pub(super) fn begin(cache: &Path, auth: &'a Path) -> Option<Self> {
        let dir = cache.parent()?;
        let path = crate::statefiles::codex_rejection_path(cache);
        if cache == path || cache == path.with_extension("lock") {
            return None;
        }
        if !dir.as_os_str().is_empty() {
            fs::create_dir_all(dir).ok()?;
            if !fs::symlink_metadata(dir).ok()?.is_dir() {
                return None;
            }
        }
        let (mut guard, mut generation) = lock(&path)
            .inspect_err(|_| {
                let _ = fs::remove_file(&path);
            })
            .ok()?;
        if let Some(prior) = Evidence::read(&path)
            && current_digest(auth).as_ref() != Some(&prior.access_token_sha256)
        {
            generation = invalidate(&path, &mut guard, generation).ok()?;
        }
        Some(Self {
            path,
            auth,
            generation,
        })
    }

    pub(super) fn clear(&self) {
        self.record(None, None);
    }

    pub(super) fn finish(&self, cred: &Credential, status: Option<reqwest::StatusCode>, at: i64) {
        let sent = (cred.source == "oauth" && !cred.tokens.access_token.trim().is_empty())
            .then(|| digest(cred.tokens.access_token.as_bytes()));
        let rejected = (status == Some(reqwest::StatusCode::UNAUTHORIZED) && at > 0).then_some(at);
        self.record(sent, rejected);
    }

    fn record(&self, sent: Option<String>, rejected: Option<i64>) {
        if self.update(sent, rejected).is_err() {
            let _ = fs::remove_file(&self.path);
        }
    }

    fn update(&self, sent: Option<String>, rejected: Option<i64>) -> io::Result<()> {
        let (mut guard, generation) = lock(&self.path)?;
        let current = current_digest(self.auth);
        let prior =
            Evidence::read(&self.path).filter(|e| Some(&e.access_token_sha256) == current.as_ref());
        if sent.is_some() && sent != current {
            if prior.is_none() {
                let _ = fs::remove_file(&self.path);
            }
            return Ok(());
        }
        let Some((access_token_sha256, at)) = sent.zip(rejected) else {
            invalidate(&self.path, &mut guard, generation)?;
            return Ok(());
        };
        if generation != self.generation {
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
            access_token_sha256,
            first_rejected_at_ms: first,
            last_rejected_at_ms: at,
        };
        let mut temp =
            tempfile::NamedTempFile::new_in(self.path.parent().unwrap_or(Path::new(".")))?;
        serde_json::to_writer(&mut temp, &evidence)?;
        if current_digest(self.auth).as_ref() != Some(&evidence.access_token_sha256) {
            let _ = fs::remove_file(&self.path);
            return Ok(());
        }
        temp.persist(&self.path)?;
        Ok(())
    }
}
