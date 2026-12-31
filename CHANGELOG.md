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
  The `fitness-server` library now carries the same
  `#![deny(clippy::unwrap_used, clippy::expect_used)]` (fix item 3):
  the ~39 legacy sites in DB/session plumbing were rewritten to
  return typed errors, and only `main.rs` may `expect()`. The
  server maps `HealthError` to HTTP via `From<HealthError> for
  ApiError` (Invalid/OutOfRange→422, NotFound→404, Conflict→409,
  Unsupported→501, Parse→400, Io→500), unit-tested per variant.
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
  security, v4 per-(email, IP-prefix) lockouts) run transactionally
  at startup — migration SQL and its `schema_migrations` insert in
  one transaction (fix item 6); a genuine v0.10 database fixture
  (`crates/fitness-server/tests/fixtures/v010.db`, rebuilt with the
  v0.10 binary with a real row in every table) opens on v0.11 with
  every table's row count preserved.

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
  (import routes keep their larger 16 MiB limits; Apple XML imports
  stream to a spool file instead of holding 64 MiB in memory),
  JSON depth/string/finite-number validation → 422 on every
  JSON-body route (fix item 23), string caps byte-counted at
  4,096 bytes (16,384 for `note`/`notes`), 50,000-item batch cap
  counting nested arrays, auth payload guards.
- **MHL-01 (fix item 33)** — PHQ-9 crisis block wording verified
  against the operating organisation's own site: the NG line is
  She Writes Woman (Safe Place Nigeria) 0800 800 2000 (the code
  previously said SURPIN, the brief said MANI; the number is
  unchanged). One wording everywhere (core, server, MCP) plus a
  `CRISIS_LINES` locale table (NG/GH/KE/ZA/UK/US 988) with guard
  tests in core, server and MCP.

### Tests & CI (TST-01, CI-02, G-02, G-03)

- **TST-01** — first server test suite
  (`crates/fitness-server/tests/api.rs` + `api2.rs`, 21 oneshot
  tests via `build_app`, shared helpers in `tests/common/`): fast Argon2id register + cookie flags, 6th bad login
  → 429 with `Retry-After` and XFF-not-resetting, idle-expiry +
  logout-all + session listing, CSRF 403 vs Bearer exemption,
  SEC-06 headers on `/` and `/api/health`, 413/422 input limits,
  FND-10 fixture migration (versions 1–4, every v0.10 table's row
  count preserved, legacy login rehashes to Argon2id), and the G-07 PHQ-9 item-9
  `safety_flag` + crisis-block guard end to end through the API.
- **CI-02** — `cargo clippy --fix` pass plus manual cleanup: the
  workspace now runs `cargo clippy --workspace --all-targets` with
  zero warnings (remaining style/complexity lints carry targeted,
  commented `#[allow]`s on individual items). The fix-list commit
  additionally gates CI on `-D warnings -W clippy::pedantic` with a
  `clippy.toml` pedantic allow-list (item 27); the real pedantic
  warning count at introduction is recorded in that commit.
- **G-02** — `#![forbid(unsafe_code)]` at every crate root.
- **G-03** — `deny.toml` (permissive licence allow-list; GPL/AGPL/
  LGPL/SSPL/BUSL denied; advisories, bans, crates.io-only sources)
  with a dedicated `cargo-deny` CI job. `rusqlite` was bumped
  0.32 → 0.44 so its bundled SQLite clears RUSTSEC-2026-0459
  found by the new advisory check.

### v0.11 fix list (items 1–35, on top of `af6e2c6`)

Review fixes to the v0.11 slice, each with its acceptance test:

- **FND-01 (1)** — `xh-health` auth split into
  `auth/{pbkdf2,argon2,session,account,credential}.rs`; CI fails if
  any `.rs` under `crates/` exceeds 800 lines; public-API diff vs
  v0.10 committed at `docs/public-api-v010-to-v011.txt`.
- **FND-03/05 (2, 4)** — 10,000-case unit round-trip properties and
  the DST offset test; merge commutativity over random disjoint
  nested objects/arrays; plate property over ANY target in
  [bar, bar+400] kg in 0.25 kg steps.
- **FND-04 (3)** — `From<HealthError> for ApiError`; import parsers
  and `validate_sample` return `HealthError`; server lib denies
  `unwrap_used`/`expect_used` (only `main.rs` may `expect()`).
- **FND-06 (5)** — precedence env `FITNESS_*` > env bare > file
  `FITNESS_*` > file bare; IPv6 `listen_addr`; real `toml` parser;
  `data_dir`/`log`/`media_base_url`/`webauthn_rp_id` read from
  config, not the process env; real-binary `PORT=0` test.
- **FND-10 (6)** — each migration + `schema_migrations` insert in
  one transaction; every-table fixture counts before/after.
- **SEC-01 (7–12)** — dummy Argon2 hash computed once at open
  (timing-oracle test: unknown vs known-wrong medians within 25%);
  release builds clamp Argon2 to the OWASP floor and env reading
  moved out of `xh-health`; upgrade check compares m AND t against
  the configured params; `#[ignore]`d
  `perf_argon2_release_hash_30_to_120ms`; debug register < 1 s;
  no DB connection held across awaits; register race maps to 409
  and users are selected by email, never loaded wholesale.
- **SEC-02 (13–16)** — session rate key only for verified tokens
  (else peer IP, IPv6 /64); oldest-first eviction; per-(email,
  IP-prefix) lockout with 50/h global ceiling, cleared on success,
  pruned minutely; limiter covers `/mcp`; ConnectInfo peer and
  restart-persistence tests.
- **SEC-03/04 (17–19)** — cookie `Max-Age` follows the 90-day
  absolute session; token no longer returned in JSON bodies (the
  PWA is cookie-only and sends `X-Requested-With`); IPv6 `/64`
  prefixes; `x-forwarded-proto` trusted only with
  `FITNESS_TRUST_PROXY=1`; CSRF Origin allow-list from config.
- **SEC-06 (20)** — no inline `style=` in the PWA (CI grep gate);
  exact-CSP and HSTS-under-secure header tests.
- **SEC-07 (21–23)** — 16 MiB on the three import routes; Apple XML
  spooled to disk; byte-counted string limits; JSON-limit
  validation on every JSON-body route with a table test.
- **claim-legacy (24)** — first registered account only (403 else).
- **DbPool (25)** — total-open cap (16) with a condvar wait; WAL +
  `busy_timeout` set before migrations.
- **TST-01 (26)** — `get_json`/`post_json` helpers; temp DB files
  deleted on drop.
- **CI-02/G-03 (27, 28)** — CI runs clippy `-D warnings -W
  clippy::pedantic` (real warning count at introduction: recorded
  in the commit message); `deny.toml` denies duplicate major
  versions of the crypto crates, flags MPL-2.0 file-level.
- **Misc (29–31)** — `rust-version = "1.87"` pinned; CHANGELOG
  claims corrected to match shipped behaviour; `xh-health` no
  longer depends on `xh-strength` (shared types live in
  `xh-model`); the server's `rand` dependency was replaced with
  `/dev/urandom` reads.
- **Core maths (34)** — untouched: all v0.10 maths tests and the
  PHQ-9 safety guard intact.

Still open after this fix list (tracked, not claimed): the rest of
the v0.11 brief scope (item 32: SEC-10/11, TST-02–06, LIB-01–04/07/08,
SRC-01–03, VIT-01, SYN-08, MCP-01, UI-21, ACC-01–04, DOC-01/03/04,
CI-01/03/04/05/06) and the Kaggle live results (item 35).

Every crate is now version 0.11.0; server version strings come from
`env!("CARGO_PKG_VERSION")` instead of hard-coded literals.
