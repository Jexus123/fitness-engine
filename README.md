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
| Platforms | iOS/Android/watch/web | Native iOS/watch/Android | iOS + PWA | PWA only | **Installable PWA today; pure-Rust core + JSON contract is UniFFI-ready for native iOS/Android/watch shells (next step, see Roadmap)** |
| Accounts / sync | Passkeys + field-merge sync | — | — | — | **Password accounts + hashed session tokens, per-profile isolation, stored sync docs with merge/conflict handling; passkey-ready credential store (platform assertion verification still pending native shells)** |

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
  import.rs              Strong/Hevy CSV → session tree
crates/fitness-server    Axum + SQLite single binary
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

Environment: `FITNESS_PORT` (default `8080`), `FITNESS_DB` (default `fitness.db`), `FITNESS_MEDIA_BASE_URL` (optional base URL serving an openGym checkout's `catalogue/media/` tree, so imported exercises animate by reference), `FITNESS_COOKIE_SECURE=1` (mark the session cookie `Secure` behind TLS), `FITNESS_WEBAUTHN_RP_ID` (reported by `/api/auth/passkey/status` once platform passkey verification is wired).

## Import your openGym catalogue (optional)

The engine ships a 24-exercise seed catalogue so it works immediately. To bring in
the full catalogue from your existing openGym clone (metadata only — exercise
names, muscles, equipment, instructions):

```bash
python3 - <<'PY'
import json, glob, urllib.request
files = sorted(glob.glob("path/to/your/openGym/catalogue/exercises/*.json"))
payload = {"exercises": [json.load(open(f)) for f in files]}
req = urllib.request.Request("http://127.0.0.1:8080/api/catalog/import-opengym",
                             data=json.dumps(payload).encode(),
                             headers={"Content-Type": "application/json"}, method="POST")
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
- `GET /api/progress` — trends, streak, awards, heatmap, muscle map, structural balance, body weight
- `GET /api/progress/heatmap|muscle-map|structural-balance`, `GET /api/progress/one-rm[/{exercise_id}]` — progress depth
- `POST /api/progression/advice` — named progressions (linear/Greyskull/double/triple/time) with explanations
- `POST /api/sync/merge`, `POST /api/sync/merge-field`, `POST /api/sync/pairing-code` — sync merge + pairing (authenticated, profile-checked; 409 on conflict, nothing discarded)
- `PUT|GET /api/sync/docs/{id}`, `GET /api/sync/docs` — stored per-profile sync documents (PUT merges against the stored revision)
- `GET /api/export`, `GET /api/export/sessions.csv`, `POST /api/import/full` — full JSON/CSV data freedom
- `POST /api/tools/plates|one-rep-max|warmup` — lifter's calculator tools
- `POST /api/import/strong-hevy` — import Strong/Hevy CSV history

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
passkey-ready credential store (binding, ownership, sign-count rollback).

## Roadmap (honest remaining work)

1. **Native shells** — UniFFI bindings over `fitness-core` (the same shape Syntax
   uses) for SwiftUI iOS/watchOS and Jetpack Compose Android, with HealthKit /
   Health Connect writes.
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
   assertion verification in the native shells (the credential store is ready;
   nothing here fakes it), email verification/password reset, login rate
   limiting, and device-pairing transport beyond the pairing codes.
4. **Live Activities / watch app** on the native shells; live route/GPS cardio
   (LiftFG-style) after that.
5. **Apple-style content/social layer** — trainer video/audio/meditation,
   programs/Collections/Stacks, music, sharing/competitions, Family-style
   multi-user: a content and product layer on top of this engine, not engine
   work. Modules presets, AI coach, MCP server, webhooks/calendar/Strava and
   27-language localisation (openGym's ecosystem extras) come after the
   native shells.

## License

MIT OR Apache-2.0 (your choice), matching the workspace manifest.
