use fitness_core::{BodyWeightEntry, DayActivity, Session, WeeklyRingGoals};
use rusqlite::{params, Connection, OptionalExtension};

pub(crate) fn session_owner(conn: &Connection, id: &str) -> Option<String> {
    conn.query_row(
        "SELECT profile_id FROM sessions WHERE id=?1",
        params![id],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

pub(crate) fn load_sessions(conn: &Connection, profile_id: &str) -> Vec<Session> {
    let mut stmt = conn
        .prepare("SELECT data FROM sessions WHERE profile_id=?1 ORDER BY date, id")
        .expect("prepare sessions");
    let rows = stmt
        .query_map(params![profile_id], |row| row.get::<_, String>(0))
        .expect("query sessions");
    rows.filter_map(|r| r.ok())
        .filter_map(|s| serde_json::from_str(&s).ok())
        .collect()
}

pub(crate) fn load_session_by_id(conn: &Connection, profile_id: &str, id: &str) -> Option<Session> {
    let data: Option<String> = conn
        .query_row(
            "SELECT data FROM sessions WHERE profile_id=?1 AND id=?2",
            params![profile_id, id],
            |r| r.get(0),
        )
        .optional()
        .unwrap_or_default();
    let data = data?;
    serde_json::from_str(&data).ok()
}

pub(crate) fn load_body_weights(conn: &Connection, profile_id: &str) -> Vec<BodyWeightEntry> {
    let mut stmt = conn
        .prepare("SELECT date,weight_kg,note FROM body_weights WHERE profile_id=?1 ORDER BY date")
        .expect("prepare body_weights");
    let rows = stmt
        .query_map(params![profile_id], |row| {
            Ok(BodyWeightEntry {
                date: row.get(0)?,
                weight_kg: row.get(1)?,
                note: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
            })
        })
        .expect("query body_weights");
    rows.filter_map(|r| r.ok()).collect()
}

pub(crate) fn load_activities(conn: &Connection, profile_id: &str) -> Vec<DayActivity> {
    let mut stmt = conn
        .prepare("SELECT date,move_kcal,exercise_min,stand_hours,steps FROM activities WHERE profile_id=?1 ORDER BY date")
        .expect("prepare activities");
    let rows = stmt
        .query_map(params![profile_id], |row| {
            Ok(DayActivity {
                date: row.get(0)?,
                move_kcal: row.get(1)?,
                exercise_min: row.get(2)?,
                stand_hours: row.get(3)?,
                steps: row.get(4)?,
            })
        })
        .expect("query activities");
    rows.filter_map(|r| r.ok()).collect()
}

pub(crate) fn upsert_session(
    conn: &Connection,
    profile_id: &str,
    s: &Session,
) -> rusqlite::Result<()> {
    if let Some(owner) = session_owner(conn, &s.id) {
        if owner != profile_id {
            return Err(rusqlite::Error::InvalidColumnIndex(0));
        }
    }
    conn.execute(
        "INSERT INTO sessions (id,date,title,data,profile_id) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(id) DO UPDATE SET date=excluded.date, title=excluded.title, data=excluded.data
         WHERE sessions.profile_id = excluded.profile_id",
        params![
            s.id,
            s.date,
            s.title,
            serde_json::to_string(s).unwrap_or_default(),
            profile_id
        ],
    )?;
    Ok(())
}

/// Per-user ring goals (item 18): stored WeeklyRingGoals JSON per
/// profile. `RingGoals::default()` is only the new-user starting point.
pub(crate) fn load_ring_goals(conn: &Connection, profile_id: &str) -> WeeklyRingGoals {
    let data: Option<String> = conn
        .query_row(
            "SELECT data_json FROM ring_goals WHERE profile_id=?1",
            params![profile_id],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let goals: WeeklyRingGoals = data
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or_default();
    if goals.validate().is_ok() {
        goals
    } else {
        WeeklyRingGoals::default()
    }
}

pub(crate) fn save_ring_goals(
    conn: &Connection,
    profile_id: &str,
    goals: &WeeklyRingGoals,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO ring_goals (profile_id,data_json) VALUES (?1,?2)
         ON CONFLICT(profile_id) DO UPDATE SET data_json=excluded.data_json",
        params![profile_id, serde_json::to_string(goals).unwrap_or_default()],
    )?;
    Ok(())
}

pub(crate) fn upsert_activity_preserve_steps(conn: &Connection, profile_id: &str, a: &DayActivity) {
    let existing_steps: Option<u32> = conn
        .query_row(
            "SELECT steps FROM activities WHERE profile_id=?1 AND date=?2",
            params![profile_id, a.date],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let steps = if a.steps == 0 {
        existing_steps.unwrap_or(0)
    } else {
        a.steps
    };
    let _ = conn.execute(
        "INSERT INTO activities (profile_id,date,move_kcal,exercise_min,stand_hours,steps) VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT(profile_id,date) DO UPDATE SET move_kcal=excluded.move_kcal, exercise_min=excluded.exercise_min, stand_hours=excluded.stand_hours, steps=excluded.steps",
        params![profile_id, a.date, a.move_kcal, a.exercise_min, a.stand_hours, steps],
    );
}
