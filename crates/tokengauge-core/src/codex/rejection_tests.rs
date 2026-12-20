use std::fs;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::atomic::{AtomicI64, Ordering};
use std::thread;

use super::*;
use crate::{CredentialsConfig, TokenGaugeConfig, fetch, sync, window_history, write_cache_full};

const START: i64 = 1_700_000_000_000;
const GAP: i64 = 30 * 60 * 1000;
const TIMEOUT: Duration = Duration::from_secs(5);
const FIXTURE: &str = include_str!("../../tests/fixtures/tokengauge-codex-401.json");
const ACCESS: &str = "synthetic-access";

fn at(ms: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(ms).unwrap()
}

fn mock<T: Send>(
    status: u16,
    before_reply: impl FnOnce(&str),
    request: impl FnOnce(&str) -> T + Send,
) -> T {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/usage", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    thread::scope(|scope| {
        let task = scope.spawn(|| request(&url));
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(!task.is_finished(), "expected a request");
                    thread::sleep(Duration::from_millis(1));
                }
                Err(e) => panic!("{e}"),
            }
        };
        drop(listener);
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(TIMEOUT)).unwrap();
        let headers = BufReader::new(&socket)
            .lines()
            .map(Result::unwrap)
            .take_while(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        before_reply(&headers);
        if status != 0 {
            let body = if status == 200 {
                r#"{"plan_type":"plus","rate_limit":{"primary_window":{"used_percent":10,"reset_at":4102444800,"limit_window_seconds":18000}}}"#
            } else {
                "private upstream body says 401"
            };
            write!(
                socket,
                "HTTP/1.1 {status} mock\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        drop(socket);
        task.join().unwrap()
    })
}

struct Login {
    _dir: tempfile::TempDir,
    auth: PathBuf,
    cache: PathBuf,
    evidence: PathBuf,
}

impl Login {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let auth = dir.path().join("auth.json");
        let cache = dir.path().join("custom/nested/other-usage.json");
        let evidence = cache.with_file_name("tokengauge-codex-401.json");
        let login = Self {
            _dir: dir,
            auth,
            cache,
            evidence,
        };
        login.sign_in(ACCESS);
        login
    }

    fn sign_in(&self, access: &str) {
        fs::write(&self.auth, json!({
            "tokens": {"access_token":access,"refresh_token":"private-refresh","account_id":"private-account"},
            "last_refresh":at(START).to_rfc3339()
        }).to_string()).unwrap();
    }

    fn fetch(&self, url: &str, clock: &dyn Fn() -> DateTime<Utc>) -> Result<Vec<ProviderPayload>> {
        let endpoints = Endpoints {
            usage: url,
            refresh: "",
            whoami: "",
        };
        fetch_live(&self.auth, Some(&self.cache), TIMEOUT, &endpoints, clock)
    }

    fn reply(&self, status: u16, ms: i64) -> Result<Vec<ProviderPayload>> {
        mock(status, |_| {}, |url| self.fetch(url, &|| at(ms)))
    }

    fn reject(&self, ms: i64) {
        assert!(self.reply(401, ms).is_err());
    }

    fn evidence(&self) -> Value {
        serde_json::from_slice(&fs::read(&self.evidence).unwrap()).unwrap()
    }

    fn interval(&self, start: i64, end: i64) {
        let evidence = self.evidence();
        assert_eq!(evidence["firstRejectedAtMs"], start);
        assert_eq!(evidence["lastRejectedAtMs"], end);
    }
}

#[test]
fn live_responses_match_the_shared_fixture_even_through_stale_fallback() {
    let login = Login::new();
    let auth = fs::read(&login.auth).unwrap();
    let previous = login.reply(200, START - 10).unwrap();
    let time = AtomicI64::new(START - 5);
    let response = mock(
        401,
        |headers| {
            assert!(headers.contains("authorization: Bearer synthetic-access"));
            time.store(START, Ordering::SeqCst);
        },
        |url| login.fetch(url, &|| at(time.load(Ordering::SeqCst))),
    );
    let (mut payloads, mut errors) = fetch::settle("codex", response);
    fetch::apply_stale_fallback(&mut payloads, &mut errors, &[]);
    assert_eq!(errors.len(), 1);
    login.interval(START, START);
    fetch::apply_stale_fallback(&mut payloads, &mut errors, &previous);
    assert!(errors.is_empty());
    assert!(payloads[0].stale);
    assert!(
        payloads[0]
            .stale_reason
            .as_ref()
            .unwrap()
            .contains("unauthorized")
    );
    login.reject(START + 1_200_000);
    assert_eq!(fs::read_to_string(&login.evidence).unwrap(), FIXTURE.trim());
    assert_eq!(fs::read(&login.auth).unwrap(), auth);
    let config = TokenGaugeConfig {
        credentials: CredentialsConfig::off(),
        cache_file: login.cache.clone(),
        ..Default::default()
    };
    let costs = Default::default();
    let save = |payloads: &mut [ProviderPayload]| {
        write_cache_full(&login.cache, payloads, &errors, &costs, &config, None, None).unwrap();
    };
    save(&mut payloads);
    let rows = crate::payload_to_rows_with_costs(payloads.clone(), &costs);
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    for output in [
        fs::read_to_string(&login.cache).unwrap(),
        serde_json::to_string(&rows).unwrap(),
    ] {
        for secret in [
            ACCESS,
            "private-refresh",
            "private-account",
            "private upstream",
            "RejectedAtMs",
            fixture["accessTokenSha256"].as_str().unwrap(),
        ] {
            assert!(!output.contains(secret));
        }
    }
    assert_eq!(fs::read_to_string(&login.evidence).unwrap(), FIXTURE.trim());
    fs::remove_file(&login.evidence).unwrap();
    save(&mut payloads);
    sync::store::save(&login.cache, &sync::FleetStore::new()).unwrap();
    window_history::refresh_fleet_view(&login.cache, &[], at(START));
    assert!(!login.evidence.exists());
}

#[test]
fn only_consecutive_rejections_within_thirty_minutes_extend_the_interval() {
    let login = Login::new();
    login.reject(START);
    login.reject(START);
    login.interval(START, START);
    login.reject(START + GAP);
    login.interval(START, START + GAP);
    login.reject(START + 2 * GAP);
    login.interval(START, START + 2 * GAP);
    let late = START + 3 * GAP + 1;
    login.reject(late);
    login.interval(late, late);
    login.reject(late - 1);
    login.interval(late - 1, late - 1);
    for status in [403, 429, 500, 0, 200] {
        assert_eq!(login.reply(status, late).is_ok(), status == 200);
        assert!(!login.evidence.exists());
        login.reject(late + 1);
        login.interval(late + 1, late + 1);
    }
    fs::remove_file(&login.auth).unwrap();
    assert!(login.fetch("", &|| at(late)).is_err());
    assert!(!login.evidence.exists());
}

#[test]
fn stored_pat_key_and_refresh_rejections_are_never_live_usage_evidence() {
    let login = Login::new();
    login.reject(START);
    let stored = fs::read_to_string(&login.auth).unwrap();
    assert!(
        mock(
            401,
            |_| {},
            |url| fetch_stored_at(&stored, TIMEOUT, at(START + GAP), url)
        )
        .is_err()
    );
    login.interval(START, START);
    for key in ["personalAccessToken", "OPENAI_API_KEY"] {
        fs::write(&login.auth, json!({key: ACCESS}).to_string()).unwrap();
        login.reject(START + GAP);
        assert!(!login.evidence.exists());
    }
    let expired = crate::provider::fake_jwt(r#"{"exp":1699999999}"#);
    login.sign_in(&expired);
    let auth = fs::read(&login.auth).unwrap();
    let result = mock(
        401,
        |headers| assert!(headers.starts_with("POST ")),
        |url| {
            let endpoints = Endpoints {
                usage: "",
                refresh: url,
                whoami: "",
            };
            fetch_live(
                &login.auth,
                Some(&login.cache),
                TIMEOUT,
                &endpoints,
                &|| at(START),
            )
        },
    );
    assert!(result.unwrap_err().to_string().contains("refresh failed"));
    assert_eq!(fs::read(&login.auth).unwrap(), auth);
    assert!(!login.evidence.exists());
}

#[test]
fn a_delayed_response_cannot_restore_a_reset_or_replace_a_new_login() {
    let login = Login::new();
    login.reject(START);
    let delayed = |before: &dyn Fn()| {
        assert!(
            mock(
                401,
                |_| before(),
                |url| login.fetch(url, &|| at(START + GAP))
            )
            .is_err()
        );
    };
    delayed(&|| {
        login.reply(200, START + 1).unwrap();
    });
    assert!(!login.evidence.exists());
    login.reject(START);
    delayed(&|| login.sign_in("replacement"));
    assert!(!login.evidence.exists());
    login.sign_in(ACCESS);
    login.reject(START);
    delayed(&|| {
        login.sign_in("replacement");
        login.reject(START + 10);
    });
    login.interval(START + 10, START + 10);
    assert_eq!(
        login.evidence()["accessTokenSha256"],
        inferfolio::credentials::digest(b"replacement")
    );
}

#[test]
fn invalid_or_oversized_evidence_cannot_backdate_a_rejection() {
    let login = Login::new();
    login.reject(START);
    for input in [
        FIXTURE.replace("\"version\":1", "\"version\":2"),
        FIXTURE.replace("1700000000000", "1700001200001"),
        FIXTURE.replace("1700000000000", "-1"),
        format!("{}{}", FIXTURE, " ".repeat(1024)),
        "invalid".to_owned(),
    ] {
        fs::write(&login.evidence, input).unwrap();
        login.reject(START + GAP);
        login.interval(START + GAP, START + GAP);
    }
    fs::write(&login.auth, r#""private-refresh""#).unwrap();
    let err = login.fetch("", &|| at(START)).unwrap_err();
    assert!(!format!("{err:#}").contains("private-refresh"));
    assert!(!login.evidence.exists());
}

#[test]
fn concurrent_writers_and_unavailable_state_do_not_break_usage() {
    let login = Login::new();
    login.reject(START);
    let lock = File::options()
        .read(true)
        .write(true)
        .open(login.evidence.with_extension("lock"))
        .unwrap();
    lock.lock().unwrap();
    assert!(login.reply(200, START + 1).is_ok());
    assert_eq!(fs::metadata(&login.evidence).unwrap().len(), 0);
    drop(lock);
    login.reject(START + 2);
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| login.reject(START + GAP));
        }
    });
    login.interval(START + 2, START + GAP);
    fs::remove_file(&login.evidence).unwrap();
    fs::create_dir(&login.evidence).unwrap();
    login.reject(START);
    assert!(login.evidence.is_dir());
    assert!(login.reply(200, START).is_ok());
}

#[cfg(unix)]
#[test]
fn private_atomic_replacement_never_writes_through_links() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let login = Login::new();
    let target = login.auth.with_file_name("untouched");
    fs::write(&target, FIXTURE).unwrap();
    fs::create_dir_all(login.cache.parent().unwrap()).unwrap();
    symlink(&target, &login.evidence).unwrap();
    login.reject(START + GAP);
    login.interval(START + GAP, START + GAP);
    let before = File::open(&login.evidence).unwrap();
    let meta = before.metadata().unwrap();
    assert_eq!(meta.mode() & 0o777, 0o600);
    assert!(!login.evidence.is_symlink());
    login.reject(START + GAP + 1);
    let after = fs::metadata(&login.evidence).unwrap();
    assert_ne!(meta.ino(), after.ino());
    assert_eq!(after.mode() & 0o777, 0o600);
    let lock = login.evidence.with_extension("lock");
    assert_eq!(fs::metadata(&lock).unwrap().mode() & 0o777, 0o600);
    fs::remove_file(&lock).unwrap();
    symlink(&target, lock).unwrap();
    assert!(login.reply(200, START).is_ok());
    assert_eq!(fs::metadata(&login.evidence).unwrap().len(), 0);
    assert_eq!(fs::read_to_string(target).unwrap(), FIXTURE);
}

#[test]
fn an_unexpired_access_token_is_reported_without_using_the_id_token_or_refreshing() {
    let login = Login::new();
    let access = crate::provider::fake_jwt(r#"{"exp":1700518400}"#);
    let auth = json!({"tokens":{
        "accessToken":access, "refreshToken":"private-refresh",
        "id_token":crate::provider::fake_jwt(r#"{"exp":1699999999}"#)
    }})
    .to_string();
    fs::write(&login.auth, &auth).unwrap();
    login.reject(START);
    assert_eq!(
        login.evidence()["accessTokenSha256"],
        inferfolio::credentials::digest(access.as_bytes())
    );
    assert_eq!(fs::read_to_string(&login.auth).unwrap(), auth);
    assert!(!login.auth.with_extension("json.lock").exists());
}

#[test]
fn returning_to_a_previous_token_does_not_resume_its_old_interval() {
    let login = Login::new();
    login.reject(START);
    login.sign_in("replacement");
    assert!(
        mock(
            401,
            |_| login.sign_in(ACCESS),
            |url| login.fetch(url, &|| at(START + 1))
        )
        .is_err()
    );
    login.reject(START + GAP);
    login.interval(START + GAP, START + GAP);
}

#[test]
fn a_lock_timeout_cancels_pending_rejections() {
    for timeout_at_start in [false, true] {
        let login = Login::new();
        login.reject(START);
        let delayed = rejection::Observation::begin(&login.cache, &login.auth).unwrap();
        let lock = File::options()
            .read(true)
            .write(true)
            .open(login.evidence.with_extension("lock"))
            .unwrap();
        if timeout_at_start {
            lock.lock().unwrap();
            assert!(login.reply(200, START + 1).is_ok());
        } else {
            assert!(
                mock(
                    200,
                    |_| lock.lock().unwrap(),
                    |url| login.fetch(url, &|| at(START + 1))
                )
                .is_ok()
            );
        }
        assert_eq!(fs::metadata(&login.evidence).unwrap().len(), 0);
        let marker = login.evidence.with_extension("reset");
        assert_eq!(
            fs::read(&marker).unwrap(),
            b"tokengauge-codex-401-reset-v1:1"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&marker).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        drop(lock);
        let cred = oauth(read_auth(&login.auth).unwrap().tokens.unwrap());
        delayed.finish(&cred, Some(reqwest::StatusCode::UNAUTHORIZED), START + 2);
        assert!(!login.evidence.exists());
        assert_eq!(
            fs::read(&marker).unwrap(),
            b"tokengauge-codex-401-reset-v1:0"
        );
        login.reject(START + 3);
        login.interval(START + 3, START + 3);

        let lock = File::options()
            .read(true)
            .write(true)
            .open(login.evidence.with_extension("lock"))
            .unwrap();
        lock.lock().unwrap();
        assert!(login.reply(200, START + 4).is_ok());
        assert_eq!(
            fs::read(&marker).unwrap(),
            b"tokengauge-codex-401-reset-v1:1"
        );
        drop(lock);
        login.reject(START + 5);
        login.interval(START + 5, START + 5);
        assert_eq!(
            fs::read(&marker).unwrap(),
            b"tokengauge-codex-401-reset-v1:0"
        );
    }
}

#[test]
fn an_old_non_oauth_result_preserves_new_oauth_evidence() {
    for key in ["personalAccessToken", "OPENAI_API_KEY"] {
        let login = Login::new();
        fs::write(&login.auth, json!({key: "synthetic-other"}).to_string()).unwrap();
        assert!(
            mock(
                401,
                |_| {
                    login.sign_in(ACCESS);
                    login.reject(START + 1);
                },
                |url| login.fetch(url, &|| at(START + 2))
            )
            .is_err()
        );
        login.interval(START + 1, START + 1);
    }
}

#[test]
fn overlapping_rejections_keep_the_latest_response_time() {
    let login = Login::new();
    login.reject(START);
    let earlier = rejection::Observation::begin(&login.cache, &login.auth).unwrap();
    let cred = oauth(read_auth(&login.auth).unwrap().tokens.unwrap());
    login.reject(START + 600_002);
    earlier.finish(
        &cred,
        Some(reqwest::StatusCode::UNAUTHORIZED),
        START + 600_001,
    );
    login.interval(START, START + 600_002);
    login.reject(START + 600_000);
    login.interval(START + 600_000, START + 600_000);
}

#[test]
fn reserved_snapshot_names_are_checked_before_touching_state() {
    let login = Login::new();
    for suffix in ["JSON", "Lock", "reset"] {
        let cache = login
            .cache
            .with_file_name(format!("TokenGauge-Codex-401.{suffix}"));
        assert!(rejection::Observation::begin(&cache, &login.auth).is_none());
        assert!(!cache.parent().unwrap().exists());
    }
}

#[cfg(unix)]
#[test]
fn a_read_only_directory_cannot_keep_a_rejection_interval_through_success() {
    use std::os::unix::fs::PermissionsExt;
    let login = Login::new();
    login.reject(START);
    login.reject(START + 900_000);
    let dir = login.cache.parent().unwrap();
    let permissions = fs::metadata(dir).unwrap().permissions();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o500)).unwrap();
    let result = login.reply(200, START + 900_001);
    fs::set_permissions(dir, permissions).unwrap();
    assert!(result.is_ok());
    if let Ok(bytes) = fs::read(&login.evidence) {
        assert!(bytes.is_empty());
    }
    login.reject(START + 900_002);
    login.interval(START + 900_002, START + 900_002);
}

#[cfg(unix)]
#[test]
fn failed_unlink_does_not_truncate_other_files() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    for kind in ["symlink", "hardlink", "unknown"] {
        let login = Login::new();
        login.reject(START);
        let target = login.auth.with_file_name("other");
        fs::rename(&login.evidence, &target).unwrap();
        let original = fs::read(&target).unwrap();
        match kind {
            "symlink" => symlink(&target, &login.evidence).unwrap(),
            "hardlink" => fs::hard_link(&target, &login.evidence).unwrap(),
            _ => {
                fs::write(&login.evidence, b"unrelated").unwrap();
                fs::set_permissions(&login.evidence, fs::Permissions::from_mode(0o600)).unwrap();
            }
        }
        let dir = login.cache.parent().unwrap();
        let permissions = fs::metadata(dir).unwrap().permissions();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o500)).unwrap();
        let result = login.reply(200, START + 1);
        fs::set_permissions(dir, permissions).unwrap();
        assert!(result.is_ok());
        assert_eq!(fs::read(&target).unwrap(), original);
        if kind == "unknown" && login.evidence.exists() {
            assert_eq!(fs::read(&login.evidence).unwrap(), b"unrelated");
        }
    }
}

#[test]
fn a_foreign_reset_file_survives_first_fetch_and_lock_timeout() {
    for contents in [
        b"unrelated data".as_slice(),
        b"",
        b"tokengauge-codex-401-reset-v1:2",
        b"tokengauge-codex-401-reset-v1:1extra",
    ] {
        let login = Login::new();
        let marker = login.evidence.with_extension("reset");
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&marker, contents).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&marker, fs::Permissions::from_mode(0o600)).unwrap();
        }
        fs::remove_file(&login.auth).unwrap();
        assert!(login.fetch("", &|| at(START)).is_err());
        assert_eq!(fs::read(&marker).unwrap(), contents);
        login.sign_in(ACCESS);
        login.reject(START + 1);
        assert!(!login.evidence.exists());
        let lock = File::options()
            .read(true)
            .write(true)
            .open(login.evidence.with_extension("lock"))
            .unwrap();
        lock.lock().unwrap();
        assert!(login.reply(200, START + 2).is_ok());
        assert_eq!(fs::read(&marker).unwrap(), contents);
    }
}

#[cfg(unix)]
#[test]
fn a_link_to_a_recognizable_reset_marker_is_never_consumed() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    for hard_link in [false, true] {
        let login = Login::new();
        let marker = login.evidence.with_extension("reset");
        let target = login.auth.with_file_name("other-reset");
        let contents = b"tokengauge-codex-401-reset-v1:1";
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&target, contents).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        if hard_link {
            fs::hard_link(&target, &marker).unwrap();
        } else {
            symlink(&target, &marker).unwrap();
        }
        login.reject(START);
        assert_eq!(marker.is_symlink(), !hard_link);
        assert_eq!(fs::read(&marker).unwrap(), contents);
        assert_eq!(fs::read(&target).unwrap(), contents);
        assert!(!login.evidence.exists());
    }
}

#[cfg(unix)]
#[test]
fn restored_permissions_do_not_revive_a_reset_interval() {
    use std::os::unix::fs::PermissionsExt;
    for (contended, read_only) in [(false, true), (true, false), (true, true)] {
        let login = Login::new();
        login.reject(START);
        login.reject(START + 900_000);
        let delayed = rejection::Observation::begin(&login.cache, &login.auth).unwrap();
        let lock = File::options()
            .read(true)
            .write(true)
            .open(login.evidence.with_extension("lock"))
            .unwrap();
        if contended {
            lock.lock().unwrap();
        }
        if read_only {
            fs::set_permissions(&login.evidence, fs::Permissions::from_mode(0o400)).unwrap();
        }
        let dir = login.cache.parent().unwrap();
        let original = fs::metadata(dir).unwrap().permissions();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o500)).unwrap();
        let result = login.reply(200, START + 900_001);
        let visible = fs::read(&login.evidence).is_ok_and(|bytes| !bytes.is_empty());
        fs::set_permissions(dir, original).unwrap();
        drop(lock);
        assert!(result.is_ok());
        assert!(!visible);
        let cred = oauth(read_auth(&login.auth).unwrap().tokens.unwrap());
        delayed.finish(
            &cred,
            Some(reqwest::StatusCode::UNAUTHORIZED),
            START + 900_002,
        );
        login.reject(START + 900_003);
        login.interval(START + 900_003, START + 900_003);
        assert_eq!(
            fs::metadata(&login.evidence).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn delayed_cleanup_can_only_empty_the_pre_reset_file() {
    let login = Login::new();
    login.reject(START);
    let stale = rejection::signal_reset(&login.evidence, None).unwrap();
    login.reject(START + 1);
    login.interval(START + 1, START + 1);
    stale.set_len(0).unwrap();
    login.interval(START + 1, START + 1);
}

#[test]
fn a_contended_401_does_not_cancel_another_writers_rejection() {
    for timeout_at_start in [true, false] {
        let login = Login::new();
        login.reject(START);
        let lock = File::options()
            .read(true)
            .write(true)
            .open(login.evidence.with_extension("lock"))
            .unwrap();
        if timeout_at_start {
            lock.lock().unwrap();
        }
        assert!(
            mock(
                401,
                |_| {
                    if !timeout_at_start {
                        lock.lock().unwrap();
                    }
                },
                |url| login.fetch(url, &|| at(START + 1)),
            )
            .is_err()
        );
        drop(lock);
        login.interval(START, START);
        login.reject(START + 2);
        login.interval(START, START + 2);
    }
}

#[test]
fn a_contended_token_switch_ends_the_previous_interval() {
    for unlock_before_response in [false, true] {
        let login = Login::new();
        login.reject(START);
        let lock = File::options()
            .read(true)
            .write(true)
            .open(login.evidence.with_extension("lock"))
            .unwrap();
        lock.lock().unwrap();
        let pending = rejection::Observation::begin(&login.cache, &login.auth).unwrap();
        login.sign_in("synthetic-second");
        if unlock_before_response {
            lock.unlock().unwrap();
        }
        let cred = oauth(read_auth(&login.auth).unwrap().tokens.unwrap());
        pending.finish(&cred, Some(reqwest::StatusCode::UNAUTHORIZED), START + 1);
        drop(lock);
        login.sign_in(ACCESS);
        login.reject(START + 900_000);
        login.interval(START + 900_000, START + 900_000);
    }
}

#[test]
fn returning_before_a_contended_reply_cannot_revive_old_evidence() {
    let login = Login::new();
    login.reject(START);
    login.sign_in("synthetic-second");
    let lock = File::options()
        .read(true)
        .write(true)
        .open(login.evidence.with_extension("lock"))
        .unwrap();
    lock.lock().unwrap();
    assert!(
        mock(
            401,
            |_| {
                lock.unlock().unwrap();
                login.sign_in(ACCESS);
            },
            |url| login.fetch(url, &|| at(START + 1)),
        )
        .is_err()
    );
    login.reject(START + 900_000);
    login.interval(START + 900_000, START + 900_000);
}

#[test]
fn first_publication_rechecks_the_login_across_the_atomic_replace() {
    for (second, return_early) in [(ACCESS, false), ("temporary", false), ("temporary", true)] {
        let login = Login::new();
        let initial_time = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let set_time = |time| {
            File::options()
                .write(true)
                .open(&login.auth)
                .unwrap()
                .set_modified(time)
                .unwrap()
        };
        set_time(initial_time);
        let pending = rejection::Observation::begin(&login.cache, &login.auth).unwrap();
        let digest = inferfolio::credentials::digest(ACCESS.as_bytes());
        pending
            .update(true, Some(&digest), Some(START), |temp| {
                assert!(!login.evidence.exists());
                if second != ACCESS {
                    login.sign_in(second);
                    set_time(initial_time);
                }
                login.reject(START + 1);
                if return_early {
                    login.sign_in(ACCESS);
                    set_time(initial_time + Duration::from_secs(2));
                }
                temp.persist(&login.evidence)?;
                Ok(())
            })
            .unwrap();
        if second == ACCESS {
            login.interval(START, START);
        } else {
            assert!(!login.evidence.exists());
            login.sign_in(ACCESS);
        }
        let next = START + 900_000;
        login.reject(next);
        login.interval(if second == ACCESS { START } else { next }, next);
    }
}

#[cfg(unix)]
#[test]
fn replacing_a_login_with_its_original_timestamp_ends_the_interval() {
    let login = Login::new();
    let original = File::open(&login.auth).unwrap();
    let modified = original.metadata().unwrap().modified().unwrap();
    let restored = tempfile::NamedTempFile::new_in(login.auth.parent().unwrap()).unwrap();
    fs::copy(&login.auth, restored.path()).unwrap();
    restored.as_file().set_modified(modified).unwrap();
    let pending = rejection::Observation::begin(&login.cache, &login.auth).unwrap();
    let digest = inferfolio::credentials::digest(ACCESS.as_bytes());
    pending
        .update(true, Some(&digest), Some(START), |temp| {
            login.sign_in("temporary");
            login.reject(START + 1);
            restored.persist(&login.auth)?;
            assert_eq!(fs::metadata(&login.auth)?.modified()?, modified);
            temp.persist(&login.evidence)?;
            Ok(())
        })
        .unwrap();
    assert!(!login.evidence.exists());
    let next = START + 900_000;
    login.reject(next);
    login.interval(next, next);
}
