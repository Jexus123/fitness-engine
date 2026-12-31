//! Server configuration (FND-06): environment (`PORT`/`BIND` plus the
//! `FITNESS_*` names, `FITNESS_*` wins) with an optional `fitness.toml`
//! underneath. [`Config::from_env_and_file`] is pure (env map + file
//! text in, `Result<Config>` out) so every precedence rule is unit
//! tested without touching the process environment.

use fitness_core::{Argon2Params, HealthError};
use std::collections::HashMap;

/// Runtime configuration for the fitness server.
#[derive(Debug, Clone)]
pub struct Config {
    /// TCP port (`FITNESS_PORT`, else `PORT`, else 8080). 0 = ephemeral.
    pub port: u16,
    /// Bind address/host (`FITNESS_BIND`, else `BIND`, else 127.0.0.1).
    /// A `host:port` value is used verbatim.
    pub bind: String,
    /// SQLite database path (`FITNESS_DB`, default `./fitness.db`).
    pub db_path: String,
    /// Optional data directory override (`FITNESS_DATA_DIR`).
    pub data_dir: Option<String>,
    /// Log level name (`FITNESS_LOG`: error|warn|info|debug).
    pub log: String,
    /// Legacy PBKDF2 iteration count, kept for timing-parity dummy
    /// hashes of pre-v0.11 accounts (`FITNESS_PBKDF2_ITERS`).
    pub pbkdf2_iters: u32,
    /// Argon2id memory in KiB (`FITNESS_ARGON2_M_KIB`).
    pub argon2_m_kib: u32,
    /// Argon2id iterations (`FITNESS_ARGON2_T`).
    pub argon2_t: u32,
    /// Trust `X-Forwarded-For` for rate limiting (`FITNESS_TRUST_PROXY=1`).
    pub trust_proxy: bool,
    /// Mark cookies `Secure` (`FITNESS_COOKIE_SECURE=1`).
    pub cookie_secure: bool,
    /// Base URL for exercise media URLs (`FITNESS_MEDIA_BASE_URL`).
    pub media_base_url: String,
    /// WebAuthn relying-party id (`FITNESS_WEBAUTHN_RP_ID`).
    pub webauthn_rp_id: String,
    /// Configured public base URL (`FITNESS_PUBLIC_URL`); its host
    /// joins the CSRF Origin allow-list (SEC-04, item 19).
    pub public_url: String,
    /// Human-readable record of where values came from (printed on start).
    pub config_source: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            port: 8080,
            bind: "127.0.0.1".to_string(),
            db_path: "fitness.db".to_string(),
            data_dir: None,
            log: "info".to_string(),
            pbkdf2_iters: fitness_core::DEFAULT_PBKDF2_ITERATIONS,
            argon2_m_kib: Argon2Params::default().m_kib,
            argon2_t: Argon2Params::default().t,
            trust_proxy: false,
            cookie_secure: false,
            media_base_url: String::new(),
            webauthn_rp_id: String::new(),
            public_url: String::new(),
            config_source: "defaults".to_string(),
        }
    }
}

fn parse_bool(field: &'static str, v: &str) -> Result<bool, HealthError> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(HealthError::Invalid {
            field,
            reason: format!("expected 0/1 boolean, got {v:?}"),
        }),
    }
}

/// Parse `fitness.toml` with the `toml` crate (MIT/Apache): sections,
/// trailing `#` comments and quoted strings all behave as TOML says.
/// Leaf values are flattened by key name (sections do not rename keys),
/// integers/booleans stringify for the env-style getters below.
pub fn parse_config_file(text: &str) -> Result<HashMap<String, String>, HealthError> {
    fn walk(key: &str, v: &toml::Value, out: &mut HashMap<String, String>) {
        match v {
            toml::Value::Table(table) => {
                for (k, val) in table {
                    walk(k, val, out);
                }
            }
            toml::Value::Array(items) => {
                for item in items {
                    walk(key, item, out);
                }
            }
            toml::Value::String(s) => {
                out.insert(key.to_string(), s.clone());
            }
            toml::Value::Integer(n) => {
                out.insert(key.to_string(), n.to_string());
            }
            toml::Value::Float(n) => {
                out.insert(key.to_string(), n.to_string());
            }
            toml::Value::Boolean(b) => {
                out.insert(key.to_string(), b.to_string());
            }
            toml::Value::Datetime(d) => {
                out.insert(key.to_string(), d.to_string());
            }
        }
        let _ = key;
    }
    let value: toml::Value = text
        .parse::<toml::Value>()
        .map_err(|e| HealthError::Parse {
            format: "fitness.toml",
            at: 0,
            msg: e.to_string(),
        })?;
    let mut out = HashMap::new();
    walk("", &value, &mut out);
    Ok(out)
}

impl Config {
    /// Build from an env map and optional config-file text. Precedence:
    /// defaults < file < env; `FITNESS_*` env names win over the bare
    /// `PORT`/`BIND` names when both are set.
    pub fn from_env_and_file(
        env: &HashMap<String, String>,
        file: Option<&str>,
    ) -> Result<Config, HealthError> {
        let file_map = file.map(parse_config_file).transpose()?.unwrap_or_default();
        let get = |key: &str| -> Option<String> {
            env.get(key).cloned().or_else(|| file_map.get(key).cloned())
        };
        // Item 5 precedence for paired names (PORT/BIND):
        // env FITNESS_* > env bare > file FITNESS_* > file bare.
        let get_pair = |fitness_key: &str, bare_key: &str| -> Option<String> {
            env.get(fitness_key)
                .cloned()
                .or_else(|| env.get(bare_key).cloned())
                .or_else(|| file_map.get(fitness_key).cloned())
                .or_else(|| file_map.get(bare_key).cloned())
        };
        let mut cfg = Config::default();
        let mut sources: Vec<String> = Vec::new();
        if file.is_some() {
            sources.push("fitness.toml".to_string());
        }
        let mut note = |key: &str, has_env: bool, has_file: bool| {
            if has_env {
                sources.push(format!("env:{key}"));
            } else if has_file {
                sources.push(format!("file:{key}"));
            }
        };
        // Port: FITNESS_PORT > PORT > 8080.
        let port_raw = get_pair("FITNESS_PORT", "PORT");
        note(
            "PORT",
            env.contains_key("FITNESS_PORT") || env.contains_key("PORT"),
            file_map.contains_key("FITNESS_PORT") || file_map.contains_key("PORT"),
        );
        if let Some(raw) = port_raw {
            cfg.port = raw
                .trim()
                .parse::<u16>()
                .map_err(|_| HealthError::Invalid {
                    field: "PORT",
                    reason: format!("invalid port {raw:?}"),
                })?;
        }
        // Bind: FITNESS_BIND > BIND > 127.0.0.1.
        if let Some(v) = get_pair("FITNESS_BIND", "BIND") {
            cfg.bind = v;
            note(
                "BIND",
                env.contains_key("FITNESS_BIND") || env.contains_key("BIND"),
                file_map.contains_key("FITNESS_BIND") || file_map.contains_key("BIND"),
            );
        }
        if let Some(v) = get("FITNESS_DB") {
            cfg.db_path = v;
            note(
                "FITNESS_DB",
                env.contains_key("FITNESS_DB"),
                file_map.contains_key("FITNESS_DB"),
            );
        }
        if let Some(v) = get("FITNESS_DATA_DIR") {
            cfg.data_dir = Some(v);
        }
        if let Some(v) = get("FITNESS_LOG") {
            cfg.log = v;
        }
        if let Some(v) = get("FITNESS_PBKDF2_ITERS") {
            cfg.pbkdf2_iters = v.trim().parse::<u32>().map_err(|_| HealthError::Invalid {
                field: "FITNESS_PBKDF2_ITERS",
                reason: format!("invalid iteration count {v:?}"),
            })?;
        }
        if let Some(v) = get("FITNESS_ARGON2_M_KIB") {
            cfg.argon2_m_kib = v.trim().parse::<u32>().map_err(|_| HealthError::Invalid {
                field: "FITNESS_ARGON2_M_KIB",
                reason: format!("invalid argon2 memory {v:?}"),
            })?;
        }
        if let Some(v) = get("FITNESS_ARGON2_T") {
            cfg.argon2_t = v.trim().parse::<u32>().map_err(|_| HealthError::Invalid {
                field: "FITNESS_ARGON2_T",
                reason: format!("invalid argon2 iterations {v:?}"),
            })?;
        }
        if let Some(v) = get("FITNESS_TRUST_PROXY") {
            cfg.trust_proxy = parse_bool("FITNESS_TRUST_PROXY", &v)?;
        }
        if let Some(v) = get("FITNESS_COOKIE_SECURE") {
            cfg.cookie_secure = parse_bool("FITNESS_COOKIE_SECURE", &v)?;
        }
        if let Some(v) = get("FITNESS_MEDIA_BASE_URL") {
            cfg.media_base_url = v;
        }
        if let Some(v) = get("FITNESS_WEBAUTHN_RP_ID") {
            cfg.webauthn_rp_id = v;
        }
        if let Some(v) = get("FITNESS_PUBLIC_URL") {
            cfg.public_url = v;
        }
        match cfg.log.trim().to_ascii_lowercase().as_str() {
            "error" | "warn" | "info" | "debug" => {}
            other => {
                return Err(HealthError::Invalid {
                    field: "FITNESS_LOG",
                    reason: format!("expected error|warn|info|debug, got {other:?}"),
                })
            }
        }
        cfg.log = cfg.log.trim().to_ascii_lowercase();
        // SEC-01 release guard (item 8): release builds never run with
        // Argon2id below the OWASP floor — clamp to the floor instead
        // of silently weakening password hashing via env.
        if cfg!(not(debug_assertions)) {
            cfg.argon2_m_kib = cfg.argon2_m_kib.max(Argon2Params::default().m_kib);
            cfg.argon2_t = cfg.argon2_t.max(Argon2Params::default().t);
        }
        cfg.config_source = if sources.is_empty() {
            "defaults".to_string()
        } else {
            sources.join(", ")
        };
        Ok(cfg)
    }

    /// Production construction: process env plus `./fitness.toml` when present.
    pub fn from_env() -> Config {
        match Config::from_env_result() {
            Ok(cfg) => cfg,
            Err(e) => {
                eprintln!("invalid server configuration: {e}; using defaults");
                Config::default()
            }
        }
    }

    /// Fallible production construction; `main.rs` is the one place
    /// allowed to expect on it (item 3).
    pub fn from_env_result() -> Result<Config, HealthError> {
        let env: HashMap<String, String> = std::env::vars().collect();
        let file = std::fs::read_to_string("fitness.toml").ok();
        Config::from_env_and_file(&env, file.as_deref())
    }

    /// Test configuration on a specific db path, with fast Argon2id test
    /// parameters (m=256 KiB, t=1) so debug-mode server tests register
    /// in well under a second (SEC-01 acceptance).
    pub fn test_for(db_path: String) -> Config {
        Config {
            db_path,
            argon2_m_kib: fitness_core::ARGON2_TEST_PARAMS.m_kib,
            argon2_t: fitness_core::ARGON2_TEST_PARAMS.t,
            config_source: "test".to_string(),
            ..Config::default()
        }
    }

    /// Argon2id parameters for password hashing from this config.
    pub fn argon2_params(&self) -> Argon2Params {
        Argon2Params {
            m_kib: self.argon2_m_kib,
            t: self.argon2_t,
            p: 1,
        }
    }

    /// `host:port` listen address. A bind value already carrying a
    /// port (`127.0.0.1:0`, `[::1]:0`) is used verbatim; a bare IP gets
    /// the configured port appended (IPv6 wrapped in `[]`); anything
    /// else (a hostname) gets `:{port}` appended. Port 0 = ephemeral.
    pub fn listen_addr(&self) -> String {
        let bind = self.bind.trim();
        if bind.parse::<std::net::SocketAddr>().is_ok() {
            return bind.to_string();
        }
        if let Ok(ip) = bind.parse::<std::net::IpAddr>() {
            return match ip {
                std::net::IpAddr::V6(v6) => format!("[{}]:{}", v6, self.port),
                std::net::IpAddr::V4(v4) => format!("{}:{}", v4, self.port),
            };
        }
        if bind.contains(':') {
            // host:port with a non-IP host, used verbatim.
            return bind.to_string();
        }
        format!("{}:{}", bind, self.port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn port_and_bind_precedence() {
        // Bare PORT/BIND work on their own.
        let cfg = Config::from_env_and_file(&env(&[("PORT", "9090"), ("BIND", "0.0.0.0")]), None)
            .unwrap();
        assert_eq!(cfg.port, 9090);
        assert_eq!(cfg.bind, "0.0.0.0");
        assert_eq!(cfg.listen_addr(), "0.0.0.0:9090");

        // FITNESS_* wins over bare names when both are set.
        let cfg = Config::from_env_and_file(
            &env(&[
                ("PORT", "9090"),
                ("FITNESS_PORT", "7000"),
                ("BIND", "0.0.0.0"),
                ("FITNESS_BIND", "127.0.0.1"),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(cfg.port, 7000);
        assert_eq!(cfg.bind, "127.0.0.1");

        // Port 0 (ephemeral) round-trips.
        let cfg = Config::from_env_and_file(&env(&[("PORT", "0")]), None).unwrap();
        assert_eq!(cfg.port, 0);
        assert_eq!(cfg.listen_addr(), "127.0.0.1:0");

        // host:port bind used verbatim.
        let cfg = Config::from_env_and_file(&env(&[("BIND", "127.0.0.1:0")]), None).unwrap();
        assert_eq!(cfg.listen_addr(), "127.0.0.1:0");
    }

    #[test]
    fn file_values_and_env_override() {
        let file = "PORT = 6060\nFITNESS_DB = \"custom.db\"\nFITNESS_TRUST_PROXY = 1\n";
        let cfg = Config::from_env_and_file(&env(&[]), Some(file)).unwrap();
        assert_eq!(cfg.port, 6060);
        assert_eq!(cfg.db_path, "custom.db");
        assert!(cfg.trust_proxy);
        // Env beats file.
        let cfg = Config::from_env_and_file(&env(&[("PORT", "7070")]), Some(file)).unwrap();
        assert_eq!(cfg.port, 7070);
        assert!(cfg.config_source.contains("env:PORT"));
    }

    #[test]
    fn env_bare_beats_file_fitness_and_toml_comments_sections() {
        // Item 5: file FITNESS_PORT=6060 + env PORT=9090 -> 9090.
        let file = "FITNESS_PORT = 6060\nFITNESS_BIND = \"10.0.0.1\"\n";
        let cfg =
            Config::from_env_and_file(&env(&[("PORT", "9090"), ("BIND", "0.0.0.0")]), Some(file))
                .unwrap();
        assert_eq!(cfg.port, 9090);
        assert_eq!(cfg.bind, "0.0.0.0");
        // toml crate: trailing comment + section header parse correctly.
        let file2 = "[server]\nPORT = 8080 # a comment\n";
        let cfg2 = Config::from_env_and_file(&env(&[]), Some(file2)).unwrap();
        assert_eq!(cfg2.port, 8080);
        // IPv6 bare bind wraps in brackets with the port.
        let cfg3 =
            Config::from_env_and_file(&env(&[("BIND", "::1"), ("PORT", "0")]), None).unwrap();
        assert_eq!(cfg3.listen_addr(), "[::1]:0");
        let cfg4 = Config::from_env_and_file(&env(&[("BIND", "[::1]:0")]), None).unwrap();
        assert_eq!(cfg4.listen_addr(), "[::1]:0");
    }

    #[test]
    fn invalid_values_are_errors() {
        assert!(Config::from_env_and_file(&env(&[("PORT", "nope")]), None).is_err());
        assert!(
            Config::from_env_and_file(&env(&[("FITNESS_TRUST_PROXY", "maybe")]), None).is_err()
        );
    }
}
