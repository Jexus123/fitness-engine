use fitness_core::{apply_media_base_to_exercise, Equipment, Exercise, MediaRef, Muscle};
use rusqlite::{params, Connection, OptionalExtension};

/// Insert an exercise only if the id is free (item 4): seed/catalogue
/// rows (owner "") and other profiles' custom rows can never be
/// overwritten through create/import paths. Returns true if inserted.
pub(crate) fn insert_exercise_new(conn: &Connection, e: &Exercise, owner: &str) -> bool {
    match conn.execute(
        "INSERT OR IGNORE INTO exercises (id,name,primary_muscle,secondary_json,equipment_json,body_part,category,instructions_json,custom,media_ref,media_json,owner_profile_id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![
            e.id,
            e.name,
            e.primary.as_str(),
            serde_json::to_string(&e.secondary).unwrap_or_else(|_| "[]".into()),
            serde_json::to_string(&e.equipment).unwrap_or_else(|_| "null".into()),
            e.body_part,
            e.category,
            serde_json::to_string(&e.instructions).unwrap_or_else(|_| "[]".into()),
            if e.custom { 1 } else { 0 },
            e.media_ref,
            serde_json::to_string(&e.media).unwrap_or_else(|_| "[]".into()),
            owner,
        ],
    ) {
        Ok(n) => n == 1,
        Err(_) => false,
    }
}

/// Update only the caller's own custom exercise row. Returns true if updated.
pub(crate) fn update_own_exercise(conn: &Connection, e: &Exercise, owner: &str) -> bool {
    match conn.execute(
        "UPDATE exercises SET name=?2, primary_muscle=?3, secondary_json=?4, equipment_json=?5,
           body_part=?6, category=?7, instructions_json=?8, custom=1, media_ref=?9, media_json=?10
         WHERE id=?1 AND owner_profile_id=?11 AND custom=1",
        params![
            e.id,
            e.name,
            e.primary.as_str(),
            serde_json::to_string(&e.secondary).unwrap_or_else(|_| "[]".into()),
            serde_json::to_string(&e.equipment).unwrap_or_else(|_| "null".into()),
            e.body_part,
            e.category,
            serde_json::to_string(&e.instructions).unwrap_or_else(|_| "[]".into()),
            e.media_ref,
            serde_json::to_string(&e.media).unwrap_or_else(|_| "[]".into()),
            owner,
        ],
    ) {
        Ok(n) => n == 1,
        Err(_) => false,
    }
}

/// Owner of an exercise id: None = no such row, Some("") = shared
/// seed/catalogue row, Some(profile) = that profile's custom row.
pub(crate) fn exercise_owner(conn: &Connection, id: &str) -> Option<String> {
    conn.query_row(
        "SELECT owner_profile_id FROM exercises WHERE id=?1",
        params![id],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// Server-side slug for generated exercise ids (item 4): lowercase
/// alphanumerics joined by single dashes, truncated, never empty.
pub(crate) fn sanitise_exercise_slug(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true; // trims leading separators
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let slug = out.trim_end_matches('-');
    if slug.is_empty() {
        "custom-exercise".to_string()
    } else {
        slug.to_string()
    }
}

pub(crate) fn row_exercise(row: &rusqlite::Row) -> rusqlite::Result<Exercise> {
    let sec_str: String = row.get(3)?;
    let eq_str: String = row.get(4)?;
    let ins_str: String = row.get(7)?;
    let custom: i64 = row.get(8)?;
    Ok(Exercise {
        id: row.get(0)?,
        name: row.get(1)?,
        primary: Muscle::from_loose(&row.get::<_, String>(2)?),
        secondary: serde_json::from_str(&sec_str).unwrap_or_default(),
        equipment: serde_json::from_str(&eq_str).unwrap_or(Equipment::BodyWeight),
        body_part: row.get(5)?,
        category: row.get(6)?,
        instructions: serde_json::from_str(&ins_str).unwrap_or_default(),
        custom: custom != 0,
        media_ref: row.get(9)?,
        media: {
            let media_str: String = row
                .get::<_, Option<String>>(10)?
                .unwrap_or_else(|| "[]".to_string());
            serde_json::from_str::<Vec<MediaRef>>(&media_str).unwrap_or_default()
        },
    })
}

pub(crate) const EX_COLS: &str = "id,name,primary_muscle,secondary_json,equipment_json,body_part,category,instructions_json,custom,media_ref,media_json,owner_profile_id";

pub(crate) fn load_catalog(conn: &Connection) -> Vec<Exercise> {
    load_catalog_for(conn, None)
}

/// Shared seed/catalogue rows (owner "") plus, when signed in, the
/// caller's own custom exercises. Other profiles' customs stay invisible.
pub(crate) fn load_catalog_for(conn: &Connection, owner: Option<&str>) -> Vec<Exercise> {
    let (sql, rows): (String, Vec<Exercise>) = match owner {
        Some(uid) => {
            let sql = format!("SELECT {} FROM exercises WHERE owner_profile_id='' OR owner_profile_id=?1 ORDER BY name", EX_COLS);
            let mut stmt = conn.prepare(&sql).expect("prepare catalog");
            let rows = stmt
                .query_map(params![uid], row_exercise)
                .expect("query catalog");
            (sql, rows.filter_map(|r| r.ok()).collect())
        }
        None => {
            let sql = format!(
                "SELECT {} FROM exercises WHERE owner_profile_id='' ORDER BY name",
                EX_COLS
            );
            let mut stmt = conn.prepare(&sql).expect("prepare catalog");
            let rows = stmt.query_map([], row_exercise).expect("query catalog");
            (sql, rows.filter_map(|r| r.ok()).collect())
        }
    };
    let _ = sql;
    rows
}

pub(crate) fn media_base() -> String {
    std::env::var("FITNESS_MEDIA_BASE_URL").unwrap_or_default()
}

pub(crate) fn with_media_base(mut ex: Exercise) -> Exercise {
    let base = media_base();
    if !base.is_empty() {
        apply_media_base_to_exercise(&mut ex, &base);
    }
    ex
}
