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
| Guided sessions | Yes, autofill | Log-focused | Prompt-based | One-handed logging | **GuidedSession: ordered sets (supersets alternate), auto-fill from last performance, rest timer state machine** |
| Performance tools | PR detection | PRs | — | Estimated maxes, trends | **PR detection (weight / est. 1RM / set volume), Epley + Brzycki 1RM, plate calculator, warm-up generator (40/60/75/90%)** |
| Apple-Fitness layer | None | HealthKit writes | Health-style tracking | Streaks | **Activity rings (Move/Exercise/Stand), 12-week trends, streaks, awards — the premium retention loop openGym lacks** |
| Exercise library | 5,600+ animated | Catalog JSON | Server catalog | Catalogue + video | **Seed catalogue ships in the binary; full openGym catalogue (6,554 catalogue files; 922 are female/variant stubs the importer skips cleanly, leaving ~5,632 base exercises) imports in one API call — media refs supported, animated media itself is not bundled** |
| Self-hosting | Docker (Node) | Files + sync tools | Single binary | Browser only | **Single static binary + SQLite, one `docker run`** |
| Imports | — | Strong/Hevy | — | Backup export | **Strong + Hevy CSV import into the session tree** |
| Platforms | iOS/Android/watch/web | Native iOS/watch/Android | iOS + PWA | PWA only | **Installable PWA today; pure-Rust core + JSON contract is UniFFI-ready for native iOS/Android/watch shells (next step, see Roadmap)** |

## Architecture

```
crates/fitness-core      pure Rust, no I/O — the engine
  model.rs               Muscle, Equipment, Exercise, workout tree, Schedule
  catalog.rs             seed catalogue, search/filter, openGym JSON importer
  engine.rs              plan generator, volume landmarks, guided sessions
  performance.rs         1RM, PRs, plates, warm-ups, rest timer, progression
  rings.rs               Apple-style rings, trends, streaks, awards
  import.rs              Strong/Hevy CSV → session tree
crates/fitness-server    Axum + SQLite single binary
  API + embedded PWA (Summary rings, Workout builder + rest timer,
  Plan generator, Progress trends/awards)
```

## Run it

```bash
cargo run --release -p fitness-server
# open http://127.0.0.1:8080
```

Or with Docker:

```bash
docker build -t fitness .
docker run -p 8080:8080 -v fitness-data:/data fitness
```

Environment: `FITNESS_PORT` (default `8080`), `FITNESS_DB` (default `fitness.db`).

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

- `GET /api/health` — service status + counts
- `GET /api/exercises?q=&muscle=&equipment=` — library search (body-map filtering by muscle)
- `POST /api/exercises` — add a custom exercise
- `POST /api/catalog/import-opengym` — bulk-import openGym catalogue JSON
- `POST /api/plan/generate` — goal/days/minutes/equipment → split + volume + progression
- `POST /api/schedule/resolve` — weekday routine or rotation → today's session
- `POST /api/sessions` — save a session; returns detected PRs
- `POST /api/activity`, `GET /api/rings?date=` — Apple-style daily rings
- `GET /api/progress` — trends, streak, awards
- `POST /api/tools/plates|one-rep-max|warmup` — lifter's calculator tools
- `POST /api/import/strong-hevy` — import Strong/Hevy CSV history

## Test

```bash
cargo test
```

Core engine tests cover: weekday/rotation scheduling, superset ordering, catalogue
import + search, equipment-respecting plan generation, deload/volume logic, guided
auto-fill, PR detection, 1RM/plate/warm-up maths, rest-timer lifecycle, ring
closure, streaks, awards, 12-week trends, and Strong/Hevy CSV import.

## Roadmap (honest remaining work)

1. **Native shells** — UniFFI bindings over `fitness-core` (the same shape Syntax
   uses) for SwiftUI iOS/watchOS and Jetpack Compose Android, with HealthKit /
   Health Connect writes.
2. **Animated media** — the catalogue importer accepts media references; wiring the
   existing openGym WebP/MP4 library (from your clone) by reference is a hosting
   decision, not bundled here.
3. **Accounts/sync** — the server is single-user local-first today (no auth);
   multi-device sync + passkeys (openGym has passkeys) are the next server step.
4. **Live Activities / watch app** on the native shells; live route/GPS cardio
   (LiftFG-style) after that.

## License

MIT OR Apache-2.0 (your choice), matching the workspace manifest.
