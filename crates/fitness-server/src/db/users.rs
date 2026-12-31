use fitness_core::UserAccount;
use rusqlite::{params, Connection, OptionalExtension};

pub(crate) fn row_user(row: &rusqlite::Row) -> rusqlite::Result<UserAccount> {
    Ok(UserAccount {
        id: row.get(0)?,
        email: row.get(1)?,
        display_name: row.get(2)?,
        password_hash: row.get(3)?,
        created_at: row.get(4)?,
    })
}

pub(crate) fn load_user_by_id(conn: &Connection, id: &str) -> Option<UserAccount> {
    conn.query_row(
        "SELECT id,email,display_name,password_hash,created_at FROM users WHERE id=?1",
        params![id],
        row_user,
    )
    .optional()
    .ok()
    .flatten()
}

/// Single-account lookup by (already normalised) email (item 12):
/// auth handlers must not load every user per request.
pub(crate) fn load_user_by_email(conn: &Connection, email: &str) -> Option<UserAccount> {
    conn.query_row(
        "SELECT id,email,display_name,password_hash,created_at FROM users WHERE email=?1",
        params![email],
        row_user,
    )
    .optional()
    .ok()
    .flatten()
}
