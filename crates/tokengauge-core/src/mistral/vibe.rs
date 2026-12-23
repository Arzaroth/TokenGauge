//! The logins Mistral's Vibe CLI keeps: an API key in `$VIBE_HOME/.env` or the
//! OS keyring, or the browser sign-in's token bundle.
//!
//! The bundle is in the keyring, or in `oidc_tokens.json` where there is no
//! usable one. Windows seals it in `oidc_tokens.sealed.json` and keeps only the
//! key in Credential Manager. All of it is read only: Vibe rotates the refresh
//! token, so spending it here would sign Vibe out.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

pub(super) const KEY_VAR: &str = "MISTRAL_API_KEY";
const KEY_SERVICE: &str = "ai.mistral.vibe";
const LOGIN_SERVICE: &str = "ai.mistral.vibe.oidc";
const LOGIN_ENTRY: &str = "cli-oidc:v1:tokens";
const LOGIN_FILE_ENTRIES: [&str; 3] = [
    LOGIN_ENTRY,
    "cli-oidc:v1:tokens:fallback",
    "cli-oidc:v1:tokens:overflow",
];
const AUDIENCE: &str = "https://api.mistral.ai";

#[derive(Deserialize)]
pub(crate) struct Login {
    audience: String,
    /// The billing API refuses the access token.
    pub id_token: String,
    #[serde(default)]
    id_token_expires_at: Option<f64>,
    tenant: Option<Tenant>,
}

#[derive(Deserialize)]
struct Tenant {
    organization_id: String,
    #[serde(default)]
    workspace_id: String,
}

impl Login {
    pub fn live(&self, now: f64) -> bool {
        self.expiry() > now
    }

    fn expiry(&self) -> f64 {
        self.id_token_expires_at.unwrap_or(0.0)
    }

    /// The ID token names a person, and an allowance belongs to an
    /// organization: without this header the API answers 401.
    pub fn tenant_headers(&self) -> Vec<(&'static str, String)> {
        let Some(tenant) = &self.tenant else {
            return Vec::new();
        };
        [
            ("x-external-organization-id", &tenant.organization_id),
            ("x-external-workspace-id", &tenant.workspace_id),
        ]
        .into_iter()
        .filter(|(_, id)| !id.is_empty())
        .map(|(name, id)| (name, id.clone()))
        .collect()
    }
}

#[derive(Deserialize)]
struct TokenFile {
    version: u32,
    entries: HashMap<String, String>,
}

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("VIBE_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(dirs::home_dir()?.join(".vibe")))
}

pub(super) fn api_key() -> Option<String> {
    home()
        .and_then(|home| key_in(&home))
        .or_else(|| keyring_secret(KEY_SERVICE, KEY_VAR))
}

pub(super) fn login() -> Option<Login> {
    let mut stored: Vec<String> = keyring_secret(LOGIN_SERVICE, LOGIN_ENTRY)
        .into_iter()
        .collect();
    if let Some(home) = home() {
        stored.extend(logins_in(&home));
        #[cfg(windows)]
        stored.extend(sealed_login(&home));
    }
    newest(&stored)
}

fn key_in(home: &Path) -> Option<String> {
    key_in_env_file(&std::fs::read_to_string(home.join(".env")).ok()?)
}

fn key_in_env_file(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let (name, value) = line
                .strip_prefix("export ")
                .unwrap_or(line)
                .split_once('=')?;
            (name.trim() == KEY_VAR).then(|| unquoted(value.trim()).to_string())
        })
        .rfind(|key| !key.is_empty())
}

fn unquoted(value: &str) -> &str {
    ['\'', '"']
        .into_iter()
        .find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(value)
}

fn entries(path: &Path) -> HashMap<String, String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<TokenFile>(&text).ok())
        .filter(|file| file.version == 1)
        .map(|file| file.entries)
        .unwrap_or_default()
}

fn logins_in(home: &Path) -> Vec<String> {
    let mut entries = entries(&home.join("oidc_tokens.json"));
    LOGIN_FILE_ENTRIES
        .iter()
        .filter_map(|entry| entries.remove(*entry))
        .collect()
}

/// Several stores can each hold a bundle, one of them left from before Vibe
/// moved. A bundle for another Mistral deployment is not ours to send.
fn newest(stored: &[String]) -> Option<Login> {
    stored
        .iter()
        .filter_map(|text| serde_json::from_str::<Login>(text).ok())
        .filter(|login| login.audience == AUDIENCE && !login.id_token.is_empty())
        .max_by(|a, b| a.expiry().total_cmp(&b.expiry()))
}

#[cfg(windows)]
fn sealed_login(home: &Path) -> Option<String> {
    let sealed =
        entries(&home.join("oidc_tokens.sealed.json")).remove("cli-oidc:v1:sealed-tokens")?;
    unseal(&sealed, &keyring_secret(LOGIN_SERVICE, "cli-oidc:v1:key")?)
}

#[cfg(any(windows, test))]
fn unseal(sealed: &str, key: &str) -> Option<String> {
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    use aes_gcm::{Aes256Gcm, Nonce};

    use crate::provider::base64_decode;

    let blob = base64_decode(sealed)?;
    let (nonce, msg) = blob.split_at_checked(12)?;
    let opened = Aes256Gcm::new_from_slice(&base64_decode(key)?)
        .ok()?
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg,
                aad: b"cli-oidc:v1:sealed-tokens",
            },
        )
        .ok()?;
    String::from_utf8(opened).ok()
}

#[cfg(not(windows))]
fn keyring_secret(service: &str, account: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    // Vibe writes through this tool, so reading through it raises no prompt.
    let lookup = {
        let mut lookup = std::process::Command::new("/usr/bin/security");
        lookup.args(["find-generic-password", "-s", service, "-a", account, "-w"]);
        lookup
    };
    #[cfg(not(target_os = "macos"))]
    let lookup = {
        let mut lookup = std::process::Command::new("secret-tool");
        lookup.args(["lookup", "service", service, "username", account]);
        lookup
    };
    let output = crate::fetch::run_with_timeout(lookup, std::time::Duration::from_secs(3)).ok()?;
    let secret = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (output.status.success() && !secret.is_empty()).then_some(secret)
}

/// Python's `keyring` names the target after the service alone, and moves an
/// entry to `account@service` once a second account needs that name.
#[cfg(windows)]
fn keyring_secret(service: &str, account: &str) -> Option<String> {
    [format!("{account}@{service}"), service.to_string()]
        .iter()
        .filter_map(|target| keyring::Entry::new_with_target(target, service, account).ok())
        .filter(|entry| {
            entry
                .get_attributes()
                .is_ok_and(|found| found.get("username").is_some_and(|name| name == account))
        })
        .find_map(|entry| entry.get_password().ok())
        .map(|secret| secret.trim().to_string())
        .filter(|secret| !secret.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(token: &str, audience: &str, expires_at: f64) -> String {
        serde_json::json!({
            "version": 1, "issuer": "https://auth.mistral.ai", "client_id": "c",
            "audience": audience, "subject": "s", "access_token": "a",
            "refresh_token": "r", "id_token": token, "expires_at": 9999.0,
            "id_token_expires_at": expires_at,
            "tenant": {"selection": "", "organization_id": "org", "workspace_id": "ws"},
        })
        .to_string()
    }

    #[test]
    fn vibes_env_file_gives_up_its_key() {
        for (text, key) in [
            ("MISTRAL_API_KEY=abc\n", Some("abc")),
            ("# c\nOTHER=1\nexport MISTRAL_API_KEY='a b'\n", Some("a b")),
            ("MISTRAL_API_KEY=old\nMISTRAL_API_KEY=\"new\"", Some("new")),
            ("MISTRAL_API_KEY=\nMISTRAL_API_KEY_2=x", None),
        ] {
            assert_eq!(key_in_env_file(text).as_deref(), key, "{text}");
        }
        assert_eq!(key_in(Path::new("/nonexistent")), None);
    }

    #[test]
    fn the_newest_browser_sign_in_for_mistral_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("oidc_tokens.json");
        let write = |version: u32| {
            let body = serde_json::json!({"version": version, "entries": {
                "cli-oidc:v1:tokens": bundle("old", AUDIENCE, 100.0),
                "cli-oidc:v1:tokens:fallback": bundle("new", AUDIENCE, 200.0),
                "cli-oidc:v1:tokens:overflow": bundle("other", "https://api.example.com", 900.0),
                "unrelated": "x",
            }});
            std::fs::write(&file, body.to_string()).unwrap();
        };
        write(1);
        let login = newest(&logins_in(dir.path())).unwrap();
        assert_eq!(login.id_token, "new");
        assert!(login.live(199.0));
        assert!(!login.live(200.0));
        write(2);
        assert!(logins_in(dir.path()).is_empty());
        assert!(newest(&["not json".to_string()]).is_none());
    }

    #[test]
    fn a_sign_in_names_its_organization() {
        let headers = |tenant: serde_json::Value| {
            let mut stored: serde_json::Value =
                serde_json::from_str(&bundle("t", AUDIENCE, 100.0)).unwrap();
            stored["tenant"] = tenant;
            newest(&[stored.to_string()]).unwrap().tenant_headers()
        };
        let org = ("x-external-organization-id", "org".to_string());
        let ws = ("x-external-workspace-id", "ws".to_string());
        assert_eq!(
            headers(serde_json::json!({"organization_id": "org", "workspace_id": "ws"})),
            [org.clone(), ws]
        );
        assert_eq!(
            headers(serde_json::json!({"organization_id": "org", "workspace_id": ""})),
            [org]
        );
        assert!(headers(serde_json::Value::Null).is_empty());
    }

    #[test]
    fn a_sealed_bundle_opens_with_its_own_key_only() {
        use aes_gcm::aead::{Aead, KeyInit, Payload};
        use aes_gcm::{Aes256Gcm, Nonce};

        use crate::provider::base64_encode;

        let nonce = [7u8; 12];
        let mut blob = nonce.to_vec();
        blob.extend(
            Aes256Gcm::new_from_slice(&[1u8; 32])
                .unwrap()
                .encrypt(
                    Nonce::from_slice(&nonce),
                    Payload {
                        msg: b"{\"a\":1}",
                        aad: b"cli-oidc:v1:sealed-tokens",
                    },
                )
                .unwrap(),
        );
        let sealed = base64_encode(&blob);
        assert_eq!(
            unseal(&sealed, &base64_encode(&[1u8; 32])).as_deref(),
            Some("{\"a\":1}")
        );
        assert_eq!(unseal(&sealed, &base64_encode(&[2u8; 32])), None);
        assert_eq!(unseal("AAAA", &base64_encode(&[1u8; 32])), None);
    }
}
