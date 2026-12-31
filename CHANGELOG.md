# Changelog

## v0.11.0 — foundations, security hardening, server tests

Base: v0.10.0 (`11399fcf`). This release is the v0.11 slice of the
XEN Health builder brief (v1.0, 31 Dec 2026): foundations first, so
later brief versions (v0.12–v1.0) build on a split, tested, hardened
base. SEC-05 (passkeys) is brief-targeted at v0.13/v0.22 and is not
in this release; the credential store from v0.10 remains as-is.

### Foundations (FND)

- **FND-01** — `health.rs` and `insights.rs` split into submodules;
  no file over 800 lines; public API unchanged.
- **FND-02** — workspace crate split (`xh-model`, `xh-strength`,
  `xh-health`, `xh-insights`, `xh-cardio`, `xh-files`, `xh-gps`,
  `xh-hrv`, `xh-sleep`, `xh-nutrition`, `xh-fhir`, `xh-sync`,
  `xh-store`, `xh-coach`, `xh-mcp`); `fitness-core` is now a facade
  re-exporting them. Engine crates carry no IO dependencies (G-08).
- **FND-03** — typed SI units and `Timestamp`/`Date` in `xh-model`;
  conversions exactly as briefed (lb, mi, mg/dL glucose, degF).
- **FND-04** — typed `HealthError` enum in core (server maps
  Invalid/OutOfRange→422, NotFound→404, Conflict→409,
  Unsupported→501, Parse→400). No-panic gating for v0.11 (CI-02):
  `clippy::unwrap_used`/`expect_used` are **denied in every engine
  crate** (`#![deny(...)]` at each crate root, tests exempt via
  `allow-unwrap-in-tests`/`allow-expect-in-tests` in `clippy.toml`);
  the 17 guarded non-test sites in `xh-strength`/`xh-health`/
  `xh-insights` were rewritten without `unwrap`/`expect`.
  `fitness-server`'s library is **explicitly allow-listed for v0.11**
  (`#![allow(...)]` with an explanatory comment in `lib.rs`): the
  FND-07 split carried ~39 legacy `unwrap`/`expect` sites in
  DB/session plumbing, to be removed as tracked follow-up.
- **FND-05** — `proptest` properties for merge commutativity/
  idempotence, 1RM monotonicity, HR zones, `daily_series` sums and
  the plate calculator.
- **FND-06** — server `Config` from env + optional `fitness.toml`
  (pure, unit-tested `from_env_and_file`): `PORT`/`BIND` now honoured
  with `FITNESS_PORT`/`FITNESS_BIND` winning, `PORT=0` binds an
  ephemeral port, and startup prints the actual bound address and
  config source. Fixes the v0.10 hard-coded-8080 behaviour.
- **FND-07** — `main.rs` (4,115 lines) split into `lib.rs`, `app.rs`
  (`pub fn build_app(state) -> Router`), `config`, `common`, `db/`,
  `middleware/` and `routes/` modules; every file under 800 lines.
- **FND-09** — caller-supplied-entropy ULIDs for new records.
- **FND-10** — versioned SQLite migrations (`schema_migrations`
  v1 baseline = exact v0.10 shape, v2 legacy columns, v3 v0.11
  security) run transactionally at startup; a genuine v0.10 database
  fixture (`crates/fitness-server/tests/fixtures/v010.db`) opens on
  v0.11 with all rows intact.

### Security (SEC)

- **SEC-01** — Argon2id password hashing replaces PBKDF2-SHA256 for
  new credentials (m=19,456 KiB, t=2, p=1); legacy PBKDF2 hashes
  still verify and are transparently rehashed to Argon2id on login.
  Hashing runs in `spawn_blocking` behind a CPU-sized semaphore;
  debug/test builds use fast test parameters (m=256 KiB, t=1), so
  registration no longer times out in debug builds.
- **SEC-02** — rate limiting done right: per-IP 5 auth attempts per
  15 min from the socket peer (`ConnectInfo`), `X-Forwarded-For`
  honoured only with `FITNESS_TRUST_PROXY=1` (right-most hop),
  per-email 10/hour persisted in SQLite (`auth_lockouts`), global
  50 auth/s, general `/api` limit 120/min per session (30/min on
  import routes), bounded maps (100k keys) with periodic pruning,
  429 + `Retry-After` on denial.
- **SEC-03** — session hardening: 30-day idle / 90-day absolute
  lifetimes, token rotation on login, `POST /api/auth/logout-all`,
  `GET /api/auth/sessions`, `SameSite=Strict` cookies.
- **SEC-04** — CSRF protection for cookie-authenticated unsafe
  requests (`X-Requested-With: fitness` + matching Origin/Host);
  Bearer-token requests exempt.
- **SEC-06** — complete security-header set on every response
  (nosniff, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`,
  strict CSP with `frame-ancestors 'none'`, Permissions-Policy,
  COOP/CORP same-origin, HSTS only when serving secure).
- **SEC-07** — input limits everywhere: 1 MiB default body limit
  (import routes keep their larger limits), JSON depth/string/
  finite-number validation → 422, 50,000-item batch cap, auth
  payload guards.

### Tests & CI (TST-01, CI-02, G-02, G-03)

- **TST-01** — first server test suite
  (`crates/fitness-server/tests/api.rs`, 8 oneshot tests via
  `build_app`): fast Argon2id register + cookie flags, 6th bad login
  → 429 with `Retry-After` and XFF-not-resetting, idle-expiry +
  logout-all + session listing, CSRF 403 vs Bearer exemption,
  SEC-06 headers on `/` and `/api/health`, 413/422 input limits,
  FND-10 fixture migration (versions 1–3, 24 exercises intact,
  legacy login rehashes to Argon2id), and the G-07 PHQ-9 item-9
  `safety_flag` + crisis-block guard end to end through the API.
- **CI-02** — `cargo clippy --fix` pass plus manual cleanup: the
  workspace now runs `cargo clippy --workspace --all-targets` with
  zero warnings (remaining style/complexity lints carry targeted,
  commented `#[allow]`s on individual items).
- **G-02** — `#![forbid(unsafe_code)]` at every crate root.
- **G-03** — `deny.toml` (permissive licence allow-list; GPL/AGPL/
  LGPL/SSPL/BUSL denied; advisories, bans, crates.io-only sources)
  with a dedicated `cargo-deny` CI job. `rusqlite` was bumped
  0.32 → 0.44 so its bundled SQLite clears RUSTSEC-2026-0459
  found by the new advisory check.

Every crate is now version 0.11.0; server version strings come from
`env!("CARGO_PKG_VERSION")` instead of hard-coded literals.
