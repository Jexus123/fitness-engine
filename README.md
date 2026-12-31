# Fitness — a Rust fitness engine that beats openGym's engine, dressed like Apple Fitness

A pure-Rust core engine (`fitness-core`) plus a single-binary self-hosted server
(`fitness-server`, Axum + SQLite) with an embedded premium dark PWA. Built by
spreading the best ideas from the existing Rust fitness projects found in research
(Syntax's workout-tree engine and UniFFI contract shape, LiftFG's Axum single-binary
+ offline-first server, Next Set's pure tested plan-generator engine, Treening's
logging tools — rest timers, plate calculator, warm-up generator, 1RM charts) and
combining them with the feature set that makes openGym strong and the experience
that makes Apple Fitness feel premium.

This repository is original code written for this project. It does not copy code
from those projects; it reuses only their public architectural ideas and the
openGym catalogue *format* (importer included), so you can import your existing
openGym clone's exercise catalogue into it locally.

## How it beats / matches the field

| Capability | openGym (React/TS) | Syntax (Rust) | LiftFG (Rust) | Next Set (Rust) | **This engine** |
|---|---|---|---|---|---|
| Engine language | TypeScript | Rust core | Rust core | Rust engine | **Rust core, every feature unit-tested with `cargo test`** |
| Workout model | Routines + sessions | Tree: blocks, supersets, circuits | Muscle-target prompts | Generated plans | **Tree model (Program→Session→Block→Exercise→Set) with Sequential / Parallel superset / Circuit / AMRAP / EMOM blocks, warm-up, drop, rest-pause, timed and cardio sets** |
| Plan generation | Static starter routines | Markdown programs | Muscle targets | Evidence-based generator | **Generator from goal/days/minutes/equipment/experience with volume landmarks (MEV/MAV/MRV), deloads every 4–6 weeks and a progression rule** |
| Scheduling | Weekday routines + rotation | schedule.md | — | Weekly plan | **Weekday routines *and* rotations, resolved from a date in core** |
| Guided sessions | Yes, autofill | Log-focused | Prompt-based | One-handed logging | **GuidedSession API + PWA guided mode: ordered sets (supersets alternate), auto-fill from last performance, per-exercise rest, RIR, skip/complete, rest timer** |
| Performance tools | PR detection | PRs | — | Estimated maxes, trends | **PR detection (weight / est. 1RM / set volume), Epley + Brzycki 1RM, plate calculator, warm-up generator (40/60/75/90%)** |
| Apple-Fitness layer | None | HealthKit writes | Health-style tracking | Streaks | **Activity rings (Move/Exercise/Stand), 12-week trends, streaks, awards — the premium retention loop openGym lacks** |
| Exercise library | 5,600+ animated | Catalog JSON | Server catalog | Catalogue + video | **Seed catalogue ships in the binary; full openGym catalogue (6,554 catalogue files; 922 are female/variant stubs the importer skips cleanly, leaving ~5,632 base exercises) imports in one API call — media by reference** (openGym `catalogue/media/still|clip/<id>` layout, served via `FITNESS_MEDIA_BASE_URL`; media itself not bundled) |
| Self-hosting | Docker (Node) | Files + sync tools | Single binary | Browser only | **Single static binary + SQLite, one `docker run`** |
| Imports | — | Strong/Hevy | — | Backup export | **Strong + Hevy CSV import into the session tree** |
| Platforms | iOS/Android/watch/web | Native iOS/watch/Android | iOS + PWA | PWA only | **XEN OS only (Rust-native): single-binary server + embedded PWA today; v0.9 adds the XEN sensor/HAL adapter layer and a full agent MCP surface so the on-device XEN agent drives everything. No iOS/Android shells by design** |
| Accounts / sync | Passkeys + field-merge sync | — | — | — | **Password accounts + hashed session tokens, per-profile isolation, stored sync docs with merge/conflict handling; passkey-ready credential store (platform assertion verification pending the XEN system credential service)** |
| Health data | HealthKit/Health Connect both ways (native apps) | HealthKit writes | Apple Health import | — | **Unified per-profile health engine in the server + PWA Health tab: activity intervals, vitals, sleep stages, workouts, characteristics, Apple export.xml import with idempotent dedup (live capture feeds the same contracts through the v0.9 XEN HAL adapter — HAL collection is refused until the matching capability probes present, and synthetic/test data stays labelled, so nothing here fakes measured readings)** |

## Architecture

```
crates/fitness-core      pure Rust, no I/O — the engine
  model.rs               Muscle, Equipment, Exercise, workout tree, Schedule
  catalog.rs             seed catalogue, search/filter, openGym JSON importer
  engine.rs              plan generator, volume landmarks, guided sessions
  performance.rs         1RM, PRs, plates, warm-ups, rest timer, progression
  rings.rs               Apple-style rings, trends, streaks, awards
  progress.rs            year heatmap, 3-mode muscle map, 1RM curves, structural balance, body-weight stats/goal chart
  routines.rs            starter routines (PPL, Upper/Lower, Full Body, 5x5) loadable as sessions
  sync.rs                per-profile SyncDoc, revision + field-level merge, pairing codes
  auth.rs                PBKDF2-HMAC-SHA256 password credentials, hashed session tokens, per-profile guard, passkey-ready credential store
  health.rs              unified health domain: 83 canonical kinds (Apple HealthKit / Health Connect / Huawei identifiers), unit conversion + ranges, sleep/workouts/characteristics, summaries, daily series, 90-vs-365d trends, reference-range flags, Apple Health export.xml parser
  insights.rs            v0.8 derived health: own transparent sleep score/consistency/debt, personal baselines, readiness, training load, BP 7-day protocol, glucose time-in-range, mobility trends, sleep vitals, coverage, correlations, longevity categories (+ labelled unvalidated age-gap experiment), race predictor, hearing dose, body-composition/cycle analysis, rule insights, per-kind goals; logged domains (GAD-7/PHQ-9, medications/adherence, manual labs) and sensor-ready record contracts (ECG/audiogram/clinical/continuous SpO2+respiratory/PPG/camera tests/live-HR) with required provenance — synthetic payloads stay labelled, nothing claims live capture
  import.rs              Strong/Hevy CSV → session tree
  xen_sensor.rs          v0.9 XEN sensor/HAL adapter: capability probe/report, hal|synthetic_test|imported providers feeding SensorRecord + HealthSample with provenance enforced in code (HAL refused when the capability is absent)
crates/fitness-server    Axum + SQLite single binary
  xen_mcp.rs             v0.9 XEN adapter REST endpoints (/api/xen/*) + agent MCP server (POST /mcp, JSON-RPC tools/list + tools/call, session-auth, profile-scoped read/write tools)
  API + embedded PWA (account gate, Summary rings, Workout builder + rest timer,
  Plan generator, Progress trends/awards). Data APIs are per-profile behind
  session-token auth; catalogue reads and stateless tools stay public.
```

## Run it

```bash
cargo run --release -p fitness-server
# open http://127.0.0.1:8080 and create an account in the PWA
# (data APIs then need Authorization: Bearer <token> or the fitness_session cookie)
```

Or with Docker:

```bash
docker build -t fitness .
docker run -p 8080:8080 -v fitness-data:/data fitness
```

Environment: `FITNESS_PORT` (default `8080`), `FITNESS_DB` (default `fitness.db`), `FITNESS_MEDIA_BASE_URL` (optional base URL serving an openGym checkout's `catalogue/media/` tree, so imported exercises animate by reference), `FITNESS_COOKIE_SECURE=1` (mark the session cookie `Secure` behind TLS), `FITNESS_WEBAUTHN_RP_ID` (reported by `/api/auth/passkey/status` once platform passkey verification is wired), and the XEN HAL probe flags `FITNESS_XEN=1`, `FITNESS_XEN_PLATFORM`, `FITNESS_XEN_DEVICE_MODEL`, `FITNESS_XEN_PPG|ECG|SPO2|RESPIRATORY|CAMERA|AUDIOMETER|CLINICAL|BLE_HR|ACCELEROMETER=1` (or `/dev/xen/<sensor>` device-node presence). With no flags/nodes set, every capability honestly reports unavailable and HAL collection is refused; `synthetic_test` still works for contract testing.

## Import your openGym catalogue (optional)

The engine ships a 24-exercise seed catalogue so it works immediately. To bring in
the full catalogue from your existing openGym clone (metadata only — exercise
names, muscles, equipment, instructions):

```bash
python3 - <<'PY'
import json, glob, urllib.request
files = sorted(glob.glob("path/to/your/openGym/catalogue/exercises/*.json"))
payload = {"exercises": [json.load(open(f)) for f in files]}
# the import endpoint requires auth: register/login first and send the
# returned "token" as a Bearer header (or reuse the fitness_session cookie)
token = "paste-your-session-token"
req = urllib.request.Request("http://127.0.0.1:8080/api/catalog/import-opengym",
                             data=json.dumps(payload).encode(),
                             headers={"Content-Type": "application/json",
                                      "Authorization": f"Bearer {token}"}, method="POST")
print(urllib.request.urlopen(req).read().decode())
PY
```

## API highlights

- `GET /api/health` — service status (public; no per-user counts)
- `POST /api/auth/register`, `POST /api/auth/login`, `POST /api/auth/logout`, `GET /api/auth/me` — password accounts; opaque session tokens (only SHA-256 hashes stored, 30-day TTL, Bearer header or `fitness_session` cookie)
- `POST /api/auth/claim-legacy` — signed-in user claims pre-account (`local` profile) data after upgrading an old database
- `GET /api/auth/passkey/status` — honest passkey readiness report (credential store ready; assertion verification needs native platform integration, no client blob is accepted as proof)
- `GET /api/exercises?q=&muscle=&equipment=` — library search (body-map filtering by muscle)
- `POST /api/exercises` — add a custom exercise
- `POST /api/catalog/import-opengym` — bulk-import openGym catalogue JSON
- `POST /api/plan/generate` — goal/days/minutes/equipment → split + volume + progression
- `POST /api/schedule/resolve` — weekday routine or rotation → today's session
- `POST /api/sessions` — save a session; returns detected PRs
- `GET|PUT|PATCH|DELETE /api/sessions/{id}` — read, replace (edit), move (PATCH `date`/`title`), delete
- `POST /api/guided/start`, `POST /api/guided/routine`, `POST /api/guided/complete` — guided run: autofill, ordered sets, RIR, skip
- `GET /api/routines`, `GET /api/routines/{id}`, `POST /api/routines/{id}/session` — starter routines (PPL, Upper/Lower, Full Body, 5x5)
- `GET|POST /api/body-weight?target_kg=&weekly_rate_kg=` — weigh-ins, stats and goal chart
- `POST /api/activity`, `GET /api/rings?date=` — Apple-style daily rings
- `GET|PUT /api/rings/goals` — per-user ring goals (base + day-of-week overrides), honoured by `/api/rings`, `/api/health/summary` and `/api/progress`
- `GET /api/health/zones?age=&hr_max=&formula=tanaka|hunt&workout_id=` — heart-rate zones (Tanaka default HRmax, HUNT option, Karvonen bands; optional per-workout time-in-zone)
- `GET /api/progress` — trends, streak, awards, heatmap, muscle map, structural balance, body weight
- `GET /api/progress/heatmap|muscle-map|structural-balance`, `GET /api/progress/one-rm[/{exercise_id}]` — progress depth
- `POST /api/progression/advice` — named progressions (linear/Greyskull/double/triple/time) with explanations
- `POST /api/sync/merge`, `POST /api/sync/merge-field`, `POST /api/sync/pairing-code` — sync merge + pairing (authenticated, profile-checked; 409 on conflict, nothing discarded)
- `PUT|GET /api/sync/docs/{id}`, `GET /api/sync/docs` — stored per-profile sync documents (PUT merges against the stored revision)
- `GET /api/export`, `GET /api/export/sessions.csv`, `POST /api/import/full` — full JSON/CSV data freedom
- `POST /api/tools/plates|one-rep-max|warmup` — lifter's calculator tools
- `POST /api/import/strong-hevy` — import Strong/Hevy CSV history
- `GET /api/health/types` — canonical health-kind catalogue (70+ kinds) with Apple HealthKit, Android Health Connect and Huawei Health Service Kit identifiers, canonical units and aggregation class (public)
- `POST|GET /api/health/samples?kind=&from=&to=&limit=&offset=`, `DELETE /api/health/samples/{id}` — measured/logged samples (steps, distance, energy, exercise/stand time, heart rate, HRV, SpO2, blood pressure as one paired sample, glucose, temperatures, body measures, VO2 max, mobility/running/cycling metrics, mindful minutes, nutrition, hydration, hearing exposure, cycle records); units are converted to canonical (mi→m, lb→kg, mg/dL→mmol/L, °F→°C, fraction→% SpO2, kPa→mmHg…) and ranges validated server-side; duplicates by id/external_id are skipped and counted
- `POST|GET /api/health/sleep`, `DELETE /api/health/sleep/{id}` — sleep sessions with stages (in_bed/awake/core/deep/rem)
- `POST|GET /api/health/workouts`, `DELETE /api/health/workouts/{id}` — health workouts (activity type, energy, distance, avg/max heart rate)
- `GET|PUT /api/health/characteristics` — date of birth, biological sex, blood type, wheelchair use, activity-move mode
- `GET /api/health/summary?date=` — derived day totals from samples + logged ring day (shown side by side), rings, latest vitals, last sleep with totals/efficiency, reference-range flags
- `GET /api/health/stats?kind=&end_date=` — per-kind summary, daily series, Apple-style 90-day vs prior-365-day trend, flags
- `GET /api/health/export`, `POST /api/health/import/json` — health JSON export/import (also folded into `/api/export` + `/api/import/full`); re-imports are idempotent
- `POST /api/health/import/apple-xml` — Apple Health `export.xml` import (raw XML body or JSON `{"xml": ...}`, up to 64 MiB): quantity/category records, blood-pressure correlations paired into one sample, sleep stages grouped into sessions, workouts with heart-rate statistics, activity summaries applied to your ring days; unknown/clinical types are counted and skipped, never invented
- `GET /api/health/insights?date=` — v0.8 aggregate: sleep scores + consistency/debt, personal-baseline deviations, readiness with contributors and biggest drag, training load ratio/status, BP 7-day protocol (day 1 discarded), glucose time-in-range, mobility trend alerts, sleep-session vitals, coverage score, correlations (guarded, correlation-not-causation), longevity categories with drivers (+ clearly labelled own unvalidated age-gap experiment only with 3+ contributors), simplified generic race predictor, hearing dose, body-composition trends, cycle analysis incl. deviation notices + retrospective ovulation estimate, per-kind goal status/alerts, medication adherence, lab trends, sensor-record provenance counts
- `GET /api/health/clinician-report?from=&to=&days=` — printable Markdown period report (vitals, BP protocol, glucose, sleep scores, workouts, screenings, medications/adherence, labs, goals/alerts)
- `POST|GET /api/health/assessments`, `DELETE /api/health/assessments/{id}` — GAD-7/PHQ-9 screening records (server recomputes total/band; screening-not-diagnosis wording)
- `POST|GET /api/health/medications`, `POST|GET /api/health/medication-doses`, `GET /api/health/medications/adherence?days=`, `DELETE .../{id}` — medication list with daily-dose schedules, taken/missed dose events, adherence %
- `POST|GET /api/health/labs`, `DELETE /api/health/labs/{id}` — manual lab results with reference-range flags against the range supplied with each result
- `POST|GET /api/health/sensor-records`, `DELETE /api/health/sensor-records/{id}` — sensor-ready contracts for `ecg_waveform`, `audiogram`, `clinical_record`, `continuous_spo2`, `continuous_respiratory_rate`, `ppg_derived`, `camera_movement_test`, `live_hr_stream`: payloads stored verbatim with required provenance (`measured_device|imported_record|manual_entry|synthetic_test_payload`); synthetic payloads can be tested end-to-end today and are never presented as measured readings, so the XEN HAL device layer plugs straight in
- `POST|GET /api/health/goals`, `DELETE /api/health/goals/{id}` — per-kind goals with personal alert thresholds over the fixed reference ranges
- `GET /api/xen/capabilities` — XEN HAL capability report for this device (auth): per-capability availability/provider, record kinds + health kinds fed, device paths, and whether live capture is possible at all. On the Linux test server everything reports unavailable until a XEN HAL backs it
- `POST /api/xen/sensor-records/collect` — collect one sensor record through the XEN adapter (`fitness-core::xen_sensor`): `{capability|record_kind, provider: hal|synthetic_test|imported, start_at, end_at, payload, ...}`; `hal` is refused (400) unless the capability probed available, `synthetic_test` is labelled `synthetic_test_payload`, `imported` keeps its source
- `POST /api/xen/health-samples/collect` — same adapter for one typed sample (`{kind, provider, start_at, value, ...}`), validated by the health engine (ranges/units) before deduped insert
- `POST /mcp` — agent MCP server (JSON-RPC 2.0 over HTTP, same session Bearer/cookie auth as REST, every tool profile-scoped): `initialize`, `ping`, `tools/list`, `tools/call`. Tools are split read (`readOnlyHint: true`) vs write, with destructive deletes annotated. The catalogue covers exercise search/routines/plan generation, guided sessions (start/complete), sessions + body weight + activity, all health domains (samples, sleep, workouts, characteristics, summary/stats/insights), assessments, medications/adherence/doses, labs, sensor records, per-kind goals, the XEN adapter collectors, and full export/import — the on-device XEN agent can run the engine end to end. `GET /mcp` returns server info
- New kinds (83 total): `stress_score`, `state_of_mind_valence`, `basal_body_temperature_c`, expanded cycle codes (cervical mucus, sexual activity, contraception, pregnancy/progesterone tests, lactation, perimenopause, menopause); sleep sessions gain `is_nap` (naps excluded from nightly scores); all new domains fold into `/api/health/export`, `/api/export`, `/api/import/full`, `/api/health/import/json` and claim-legacy

## XEN sensors & agent MCP (v0.9)

fitness-engine targets XEN OS only, so v0.9 replaces the old "native shells"
plan with the two XEN-native surfaces:

**Sensor/HAL adapter (`fitness-core/src/xen_sensor.rs`)** — the contract
between XEN device buses and the engine's two ingest shapes
(`SensorRecord` payloads and typed `HealthSample`s):

- `XenHalProbe` → `capability_report`: PPG heart-rate/HRV, ECG, continuous
  SpO2, respiratory rate, camera movement, audiometer, clinical records,
  BLE HR, accelerometer activity and wrist temperature, each with its
  record kind, health kinds, XEN device path and honest availability.
- Providers are explicit: `hal` (real buses; produces `measured_device`
  provenance **only** when the capability probed available — otherwise
  collection is refused, never relabelled), `synthetic_test` (contract
  testing on sensor-less machines; always `synthetic_test_payload`, still
  range-validated, still barred from diagnosis classifications), and
  `imported` (file/other-system records with their source kept).
- Server probe: `FITNESS_XEN_*` env flags or `/dev/xen/*` device-node
  presence. On Linux with neither set, every capability reports
  unavailable and live capture is never claimed. A real XEN HAL build
  fills the same probe from the actual buses and feeds the `hal` provider —
  sensor tuning then happens at the driver layer, below this contract.

**Agent MCP (`crates/fitness-server/src/xen_mcp.rs`, `POST /mcp`)** — the
on-device XEN agent drives the engine end to end over JSON-RPC 2.0
(`initialize` / `ping` / `tools/list` / `tools/call`), authenticated with
the same session tokens as REST and scoped to the caller's profile on
every tool. 67 tools, cleanly split: read tools (catalogue, routines,
plans, sessions, guided snapshots, body weight, progress/rings, health
types/samples/sleep/workouts/characteristics, summary/stats/insights,
assessments, medications/adherence/doses, labs, sensor records, goals,
XEN capabilities, full export, lifter calculators) never mutate stored
data; write tools (session save/update/patch/delete, guided complete,
body-weight/activity saves, every health-domain create/delete, XEN
collectors, full + health import) go through the exact same handlers,
validation, dedup and profile isolation as the REST API. Synthetic vs
measured data stays visible through the provenance fields.

## Test

```bash
cargo test
```

Core engine tests cover: weekday/rotation scheduling, superset ordering, catalogue
import + search, media-by-reference + base joining, equipment-respecting plan
generation, deload/volume logic, guided auto-fill/skip/RIR/snapshot, PR detection,
1RM/plate/warm-up maths, named progression systems, rest-timer lifecycle, ring
closure, streaks, awards, 12-week trends, year heatmap levels, the three-mode
muscle map partition, per-exercise 1RM curves, structural balance, body-weight
stats and goal pacing, starter routines backed by the seed catalogue, sync
field-level merge/conflicts/tombstones and pairing codes, Strong/Hevy CSV import,
and accounts: PBKDF2 test vectors, register/login + duplicate/weak/unknown-email
rules, hashed expiring session tokens, the per-profile isolation guard, and the
passkey-ready credential store (binding, ownership, sign-count rollback), Strong/Hevy CSV import, and the health engine: kind-catalogue mappings for Apple/Health Connect/Huawei, unit conversions (distance/mass/glucose/temperature/SpO2/blood-pressure/energy), range validation, summaries and daily series, 90-vs-365-day trends, sleep totals/efficiency, reference-range flags, characteristics validation, the v0.8 insights suite (sleep score/consistency/debt, baselines, readiness, training load, BP protocol discard-day-1, glucose TIR, mobility alerts, sleep vitals, correlations, longevity + age-gap guards, race/hearing/body-comp, cycle deviation + retrospective ovulation + post-menopause bleeding notice, GAD-7/PHQ-9 validation/bands, medication adherence, lab reference flags, sensor-record contract incl. provenance and synthetic labelling, per-kind goals, new-kind mappings/conversions), and an Apple export.xml fixture (steps, heart rate, SpO2 fraction, blood-pressure correlation pairing, sleep-stage grouping, workout statistics, activity summaries, unknown-type counting, deterministic dedup ids, and the v0.9 XEN adapter: empty-probe honesty (nothing live, synthetic always available), probe flipping PPG/BLE capabilities + the live flag, synthetic records/samples labelled synthetic (and still range-validated), HAL refused when a capability is absent and accepted as `measured_device`/`xen-hal:<capability>` when present, synthetic diagnosis-classification rejection through the adapter, imported provenance preservation, and kind↔capability matching).

## Roadmap (honest remaining work)

1. **XEN HAL device layer** — fitness-engine is XEN-only (no iOS/Android
   shells). The v0.9 adapter contracts are the integration point: on real
   XEN hardware the driver layer fills `XenHalProbe` from the actual buses
   (PPG/ECG/SpO2/respiratory/camera/audio/BLE/accelerometer) and feeds the
   `hal` provider, so readings land as `measured_device` through the same
   validation/dedup/insights path the synthetic provider already exercises.
   Remaining device work: real bus drivers + per-device sensor tuning,
   interval-overlap dedup between devices (the server currently dedups
   exact ids/external ids, not overlapping intervals from different
   sources), characteristics parsing from Apple exports, passkey
   verification in the XEN system credential service, and XEN
   widgets/notifications/live-HR surfaces for wearables. Nothing claims
   live capture until a HAL actually backs a capability.
2. **Animated media** — the catalogue importer accepts media references; wiring the
   existing openGym WebP/MP4 library (from your clone) by reference is a hosting
   decision, not bundled here.
3. **Accounts/sync proper** — landed: password registration/login with salted
   PBKDF2-HMAC-SHA256 hashes (210k iterations, stored per hash), opaque session
   tokens stored only as SHA-256 hashes (30-day TTL, Bearer or cookie), the PWA
   account gate, and per-profile isolation of sessions, body weight, activities
   and stored sync docs behind protected APIs (catalogue/tool reads stay public).
   Pre-account databases migrate in place: old rows sit under the `local`
   profile until a signed-in user claims them. Still to build: WebAuthn passkey
   assertion verification in the XEN system credential service (the credential store is ready;
   nothing here fakes it), email verification/password reset, login rate
   limiting, and device-pairing transport beyond the pairing codes.
4. **XEN wearable surfaces** — live HR/Burn-Bar-style metrics and watch/companion
   displays fed by the same live-HR stream contract; live route/GPS cardio
   (LiftFG-style) after that.
5. **Apple-style content/social layer** — trainer video/audio/meditation,
   programs/Collections/Stacks, music, sharing/competitions, Family-style
   multi-user: a content and product layer on top of this engine, not engine
   work. Modules presets, AI coach, webhooks/calendar/Strava and
   27-language localisation (openGym's ecosystem extras) remain later;
   the agent MCP server landed in v0.9.

## License

MIT OR Apache-2.0 (your choice), matching the workspace manifest.
