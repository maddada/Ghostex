//! Apple's push service: the signing key, the provider token and the request.
//!
//! The provider token is a JWT signed with the `.p8` key (ES256), naming the Key ID and the Team ID. Apple
//! refuses one older than an hour and answers `TooManyProviderTokenUpdates` when it changes more often than
//! every 20 minutes, so one token is made and reused for 40 minutes, and made again sooner (once it is 20 minutes
//! old) only when Apple calls it expired or invalid (`send`).

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::pkcs8::DecodePrivateKey;
use serde_json::{json, Value};

use crate::request::Environment;
use crate::{APP_TOPIC, TOPIC, WIDGETS_TOPIC};

pub const PRODUCTION_ORIGIN: &str = "https://api.push.apple.com";
pub const SANDBOX_ORIGIN: &str = "https://api.sandbox.push.apple.com";

/// Apple's push type for each kind of push the relay sends. Each fixes Apple's `apns-push-type` header and the
/// topic it goes to; no caller names either.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushType {
    /// A Live Activity update, end or start (`/live-activity/v1/send`).
    LiveActivity,
    /// A visible notification (`/push/v1/alert`).
    Alert,
    /// A background push with no alert, for the app's opportunistic refresh (`/push/v1/alert`, kind `background`).
    Background,
    /// A WidgetKit reload (`/push/v1/widgets`).
    Widgets,
}

impl PushType {
    pub fn header(self) -> &'static str {
        match self {
            PushType::LiveActivity => "liveactivity",
            PushType::Alert => "alert",
            PushType::Background => "background",
            PushType::Widgets => "widgets",
        }
    }

    pub fn topic(self) -> &'static str {
        match self {
            PushType::LiveActivity => TOPIC,
            PushType::Alert | PushType::Background => APP_TOPIC,
            PushType::Widgets => WIDGETS_TOPIC,
        }
    }
}

/// One push as it goes to Apple.
pub struct Outgoing<'a> {
    pub token: &'a str,
    pub environment: Environment,
    pub push_type: PushType,
    pub priority: u8,
    /// When Apple may stop trying to deliver it (unix seconds).
    pub expiration: i64,
    pub payload: &'a [u8],
}

/// A provider token is reused this long.
const PROVIDER_TOKEN_REUSE: Duration = Duration::from_secs(40 * 60);
/// Apple refuses a new provider token sooner than this after the last.
const PROVIDER_TOKEN_MIN_AGE: Duration = Duration::from_secs(20 * 60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// The key and its two ids. The key never leaves this struct: no `Debug`, no accessor.
pub struct Credentials {
    key: SigningKey,
    key_id: String,
    team_id: String,
}

fn valid_id(value: &str) -> bool {
    value.len() == 10
        && value
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

impl Credentials {
    /// Reads the `.p8` key at `key_path` and `KEY_ID=` and `TEAM_ID=` from `config_path`. The error names what
    /// is missing or wrong, never a value from either file.
    pub fn load(key_path: &Path, config_path: &Path) -> Result<Self, String> {
        let config = std::fs::read_to_string(config_path)
            .map_err(|error| format!("cannot read {} ({})", config_path.display(), error.kind()))?;
        let mut key_id = None;
        let mut team_id = None;
        for line in config.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().trim_matches('"').to_string();
            match name.trim() {
                "KEY_ID" => key_id = Some(value),
                "TEAM_ID" => team_id = Some(value),
                _ => {}
            }
        }
        let key_id =
            key_id.ok_or_else(|| format!("{} has no KEY_ID line", config_path.display()))?;
        let team_id =
            team_id.ok_or_else(|| format!("{} has no TEAM_ID line", config_path.display()))?;
        if !valid_id(&key_id) {
            return Err("KEY_ID is not 10 capital letters or digits".into());
        }
        if !valid_id(&team_id) {
            return Err("TEAM_ID is not 10 capital letters or digits".into());
        }
        let pem = std::fs::read_to_string(key_path)
            .map_err(|error| format!("cannot read {} ({})", key_path.display(), error.kind()))?;
        let key = SigningKey::from_pkcs8_pem(&pem).map_err(|_| {
            format!(
                "{} is not an Apple .p8 key (PKCS#8, P-256)",
                key_path.display()
            )
        })?;
        Ok(Credentials {
            key,
            key_id,
            team_id,
        })
    }

    /// A provider token issued at `issued_at` (unix seconds).
    pub fn provider_token(&self, issued_at: u64) -> String {
        let header =
            URL_SAFE_NO_PAD.encode(json!({ "alg": "ES256", "kid": self.key_id }).to_string());
        let claims =
            URL_SAFE_NO_PAD.encode(json!({ "iss": self.team_id, "iat": issued_at }).to_string());
        let signing_input = format!("{header}.{claims}");
        let signature: Signature = self.key.sign(signing_input.as_bytes());
        format!(
            "{signing_input}.{}",
            URL_SAFE_NO_PAD.encode(signature.to_bytes())
        )
    }
}

/// Where requests go: Apple, or for local tests a stand-in on loopback (never anything else).
#[derive(Clone, Debug)]
pub enum Target {
    Apple,
    /// `http://127.0.0.1:<port>` or `http://[::1]:<port>`, spoken HTTP/2 without TLS.
    Loopback(String),
}

impl Target {
    /// Accepts only a loopback origin with a port.
    pub fn loopback(origin: &str) -> Result<Self, String> {
        let rest = origin
            .strip_prefix("http://")
            .ok_or("the stand-in origin must be http://")?;
        let (host, port) = rest
            .rsplit_once(':')
            .ok_or("the stand-in origin needs a port")?;
        if host != "127.0.0.1" && host != "[::1]" {
            return Err("the stand-in origin must be 127.0.0.1 or [::1]".into());
        }
        port.parse::<u16>()
            .map_err(|_| "the stand-in origin's port is not a number")?;
        Ok(Target::Loopback(origin.to_string()))
    }

    fn origin(&self, environment: Environment) -> String {
        match (self, environment) {
            (Target::Apple, Environment::Production) => PRODUCTION_ORIGIN.into(),
            (Target::Apple, Environment::Sandbox) => SANDBOX_ORIGIN.into(),
            (Target::Loopback(origin), Environment::Production) => format!("{origin}/production"),
            (Target::Loopback(origin), Environment::Sandbox) => format!("{origin}/sandbox"),
        }
    }
}

/// What Apple answered.
#[derive(Debug, Clone)]
pub struct AppleAnswer {
    pub status: u16,
    /// Apple's `reason` on an error, e.g. `BadDeviceToken`.
    pub reason: Option<String>,
    pub apns_id: Option<String>,
}

pub struct Apple {
    client: reqwest::Client,
    target: Target,
    credentials: Credentials,
    provider: Mutex<Option<(String, Instant)>>,
}

impl Apple {
    /// CDXC:Notifications 2026-11-28 WHY:
    /// Reqwest 0.13 removed its bundled WebPKI roots feature. Supply the same roots and ring provider explicitly. A preconfigured rustls client also needs its ALPN list set for APNs HTTP/2.
    pub fn new(credentials: Credentials, target: Target) -> Result<Self, String> {
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let mut tls = rustls::ClientConfig::builder_with_provider(
            rustls::crypto::ring::default_provider().into(),
        )
        .with_safe_default_protocol_versions()
        .map_err(|error| format!("cannot configure TLS: {error}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
        tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let builder = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .timeout(REQUEST_TIMEOUT)
            .user_agent("ghostex-push-relay");
        let builder = match target {
            Target::Apple => builder.https_only(true),
            Target::Loopback(_) => builder.http2_prior_knowledge(),
        };
        let client = builder
            .build()
            .map_err(|error| format!("cannot build the HTTP client: {error}"))?;
        Ok(Apple {
            client,
            target,
            credentials,
            provider: Mutex::new(None),
        })
    }

    /// The cached provider token, or a new one when it is 40 minutes old, or when `renew` and Apple allows a
    /// new one (20 minutes).
    fn provider_token(&self, renew: bool) -> String {
        let mut cached = self.provider.lock().expect("provider token lock");
        if let Some((token, made)) = cached.as_ref() {
            let age = made.elapsed();
            if age < PROVIDER_TOKEN_REUSE && !(renew && age >= PROVIDER_TOKEN_MIN_AGE) {
                return token.clone();
            }
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|time| time.as_secs())
            .unwrap_or(0);
        let token = self.credentials.provider_token(now);
        *cached = Some((token.clone(), Instant::now()));
        token
    }

    async fn post(&self, push: &Outgoing<'_>, provider_token: &str) -> Result<AppleAnswer, String> {
        let url = format!(
            "{}/3/device/{}",
            self.target.origin(push.environment),
            push.token
        );
        let response = self
            .client
            .post(url)
            .header("authorization", format!("bearer {provider_token}"))
            .header("apns-push-type", push.push_type.header())
            .header("apns-topic", push.push_type.topic())
            .header("apns-priority", push.priority.to_string())
            .header("apns-expiration", push.expiration.to_string())
            .header("content-type", "application/json")
            .body(push.payload.to_vec())
            .send()
            .await
            // The error text can carry the URL, and so the token: only its kind goes out.
            .map_err(|error| {
                if error.is_timeout() {
                    "no answer from Apple in time".to_string()
                } else if error.is_connect() {
                    "cannot reach Apple".to_string()
                } else {
                    "the request to Apple failed".to_string()
                }
            })?;
        let status = response.status().as_u16();
        let apns_id = response
            .headers()
            .get("apns-id")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let reason = if status == 200 {
            None
        } else {
            let body = response.bytes().await.unwrap_or_default();
            serde_json::from_slice::<Value>(&body)
                .ok()
                .and_then(|value| {
                    value
                        .get("reason")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .filter(|reason| {
                    reason.len() <= 64 && reason.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
        };
        Ok(AppleAnswer {
            status,
            reason,
            apns_id,
        })
    }

    /// Sends one push. When Apple calls its provider token expired or invalid, the push is retried once with the
    /// token now cached, if it differs: renewed here when Apple allows a new one, or already by another push.
    pub async fn send(&self, push: &Outgoing<'_>) -> Result<AppleAnswer, String> {
        let used = self.provider_token(false);
        let answer = self.post(push, &used).await?;
        let stale_token = answer.status == 403
            && matches!(
                answer.reason.as_deref(),
                Some("ExpiredProviderToken" | "InvalidProviderToken")
            );
        if !stale_token {
            return Ok(answer);
        }
        // Pushes sent at once all carry the stale token, but only the first may renew it (Apple's 20 minutes):
        // the others retry with what it made. The same token would get the same answer.
        let renewed = self.provider_token(true);
        if renewed == used {
            return Ok(answer);
        }
        self.post(push, &renewed).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{signature::Verifier, VerifyingKey};
    use p256::pkcs8::DecodePublicKey;

    // The test private scalar is 1, and its public key is the P-256 generator.
    const TEST_KEY: &str = "-----BEGIN PRIVATE KEY-----
MEECAQAwEwYHKoZIzj0CAQYIKoZIzj0DAQcEJzAlAgEBBCAAAAAAAAAAAAAAAAAA
AAAAAAAAAAAAAAAAAAAAAAAAAQ==
-----END PRIVATE KEY-----";
    const TEST_PUBLIC_KEY: &str = "-----BEGIN PUBLIC KEY-----
MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEaxfR8uEsQkf4vOblY6RA8ncDfYEt
6zOg9KE5RdiYwpZP40Li/hp/m47n60p8D54WK84zV2sxXs7LtkBoN79R9Q==
-----END PUBLIC KEY-----";

    #[test]
    fn provider_token_is_a_verifiable_es256_jwt() {
        let credentials = Credentials {
            key: SigningKey::from_pkcs8_pem(TEST_KEY).unwrap(),
            key_id: "TESTKEY123".into(),
            team_id: "TESTTEAM12".into(),
        };
        let issued_at = 1_700_000_000;
        let token = credentials.provider_token(issued_at);
        let (signing_input, signature) = token.rsplit_once('.').unwrap();
        let (header, claims) = signing_input.split_once('.').unwrap();
        let decode_json = |segment| -> Value {
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(segment).unwrap()).unwrap()
        };

        assert_eq!(
            decode_json(header),
            json!({ "alg": "ES256", "kid": "TESTKEY123" })
        );
        assert_eq!(
            decode_json(claims),
            json!({ "iss": "TESTTEAM12", "iat": issued_at })
        );
        let signature = Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).unwrap()).unwrap();
        let public_key = VerifyingKey::from_public_key_pem(TEST_PUBLIC_KEY).unwrap();
        public_key
            .verify(signing_input.as_bytes(), &signature)
            .unwrap();
    }
}
