//! Users, sessions, projects and members, in SQLite.
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use rand::rngs::OsRng;
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

pub const MIN_PASSWORD: usize = 10;
const SESSION_DAYS: u32 = 30;

#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub admin: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Role {
    Viewer,
    Editor,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub slug: String,
    pub title: String,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    Name,
    Password,
    Exists,
    Missing,
    Db(String),
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        match e {
            rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => Error::Exists,
            other => Error::Db(other.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// A user name or project slug: safe in a path and in a page.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 60
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

fn hash(password: &str) -> Result<String> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(Error::Password);
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| Error::Db(e.to_string()))
}

fn secret() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Secrets are random and long: a plain digest is enough to keep them out of the database.
fn digest(secret: &str) -> String {
    Sha256::digest(secret.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn user_row(r: &rusqlite::Row) -> rusqlite::Result<User> {
    Ok(User { id: r.get(0)?, name: r.get(1)?, admin: r.get(2)? })
}

pub struct Store(Mutex<Connection>);

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        Store::with(Connection::open(path)?)
    }

    pub fn memory() -> Result<Store> {
        Store::with(Connection::open_in_memory()?)
    }

    fn with(db: Connection) -> Result<Store> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS users (id INTEGER PRIMARY KEY, name TEXT UNIQUE NOT NULL,
                 password TEXT NOT NULL, admin INTEGER NOT NULL, token TEXT UNIQUE);
             CREATE TABLE IF NOT EXISTS sessions (digest TEXT PRIMARY KEY,
                 user INTEGER NOT NULL REFERENCES users ON DELETE CASCADE, expires TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS projects (slug TEXT PRIMARY KEY, title TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS members (project TEXT NOT NULL REFERENCES projects ON DELETE CASCADE,
                 user INTEGER NOT NULL REFERENCES users ON DELETE CASCADE, editor INTEGER NOT NULL,
                 PRIMARY KEY (project, user));",
        )?;
        Ok(Store(Mutex::new(db)))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn create_user(&self, name: &str, password: &str, admin: bool) -> Result<()> {
        if !valid_name(name) {
            return Err(Error::Name);
        }
        let hashed = hash(password)?;
        self.db().execute("INSERT INTO users (name, password, admin) VALUES (?1, ?2, ?3)", params![name, hashed, admin])?;
        Ok(())
    }

    pub fn verify(&self, name: &str, password: &str) -> Option<User> {
        self.check(name, password).map(|(user, _)| user)
    }

    /// The user and the stored hash the password matched, for [`Store::session_for`].
    pub fn check(&self, name: &str, password: &str) -> Option<(User, String)> {
        let found = self
            .db()
            .query_row("SELECT id, name, admin, password FROM users WHERE name = ?1", [name], |r| {
                Ok((user_row(r)?, r.get::<_, String>(3)?))
            })
            .optional()
            .ok()
            .flatten();
        match found {
            Some((user, stored)) => {
                let parsed = PasswordHash::new(&stored).ok()?;
                Argon2::default().verify_password(password.as_bytes(), &parsed).ok()?;
                Some((user, stored))
            }
            None => {
                // the same work as for a known user: the time taken does not tell which names exist
                let _ = hash("a password nobody has");
                None
            }
        }
    }

    /// A new password ends the sessions and the token of the user.
    pub fn set_password(&self, name: &str, password: &str) -> Result<()> {
        let hashed = hash(password)?;
        let db = self.db();
        if db.execute("UPDATE users SET password = ?1, token = NULL WHERE name = ?2", params![hashed, name])? == 0 {
            return Err(Error::Missing);
        }
        db.execute("DELETE FROM sessions WHERE user = (SELECT id FROM users WHERE name = ?1)", [name])?;
        Ok(())
    }

    pub fn delete_user(&self, name: &str) -> Result<()> {
        match self.db().execute("DELETE FROM users WHERE name = ?1", [name])? {
            0 => Err(Error::Missing),
            _ => Ok(()),
        }
    }

    pub fn users(&self) -> Vec<User> {
        self.list("SELECT id, name, admin FROM users ORDER BY name", [], user_row)
    }

    fn list<T, P: rusqlite::Params>(&self, sql: &str, p: P, row: fn(&rusqlite::Row) -> rusqlite::Result<T>) -> Vec<T> {
        let db = self.db();
        let Ok(mut statement) = db.prepare(sql) else { return Vec::new() };
        let Ok(rows) = statement.query_map(p, row) else { return Vec::new() };
        rows.filter_map(std::result::Result::ok).collect()
    }

    pub fn new_session(&self, user: i64) -> Result<String> {
        let id = secret();
        let db = self.db();
        db.execute("DELETE FROM sessions WHERE expires < datetime('now')", [])?;
        db.execute(
            "INSERT INTO sessions VALUES (?1, ?2, datetime('now', ?3))",
            params![digest(&id), user, format!("+{SESSION_DAYS} days")],
        )?;
        Ok(id)
    }

    /// A session only while the password is still the one checked: a login overtaken by a reset gets none.
    pub fn session_for(&self, user: i64, checked: &str) -> Result<String> {
        let id = self.new_session(user)?;
        let stale = self.db().execute(
            "DELETE FROM sessions WHERE digest = ?1 AND NOT EXISTS (SELECT 1 FROM users WHERE id = ?2 AND password = ?3)",
            params![digest(&id), user, checked],
        )?;
        if stale == 0 {
            Ok(id)
        } else {
            Err(Error::Missing)
        }
    }

    pub fn session(&self, id: &str) -> Option<User> {
        self.db()
            .query_row(
                "SELECT u.id, u.name, u.admin FROM sessions s JOIN users u ON u.id = s.user
                 WHERE s.digest = ?1 AND s.expires > datetime('now')",
                [digest(id)],
                user_row,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn end_session(&self, id: &str) {
        let _ = self.db().execute("DELETE FROM sessions WHERE digest = ?1", [digest(id)]);
    }

    /// A new personal token (the one before stops working): to publish from the program.
    pub fn new_token(&self, user: i64) -> Result<String> {
        let token = secret();
        self.db().execute("UPDATE users SET token = ?1 WHERE id = ?2", params![digest(&token), user])?;
        Ok(token)
    }

    pub fn by_token(&self, token: &str) -> Option<User> {
        self.db()
            .query_row("SELECT id, name, admin FROM users WHERE token = ?1", [digest(token)], user_row)
            .optional()
            .ok()
            .flatten()
    }

    pub fn create_project(&self, slug: &str, title: &str) -> Result<()> {
        if !valid_name(slug) || title.trim().is_empty() {
            return Err(Error::Name);
        }
        self.db().execute("INSERT INTO projects VALUES (?1, ?2)", [slug, title.trim()])?;
        Ok(())
    }

    pub fn delete_project(&self, slug: &str) -> Result<()> {
        match self.db().execute("DELETE FROM projects WHERE slug = ?1", [slug])? {
            0 => Err(Error::Missing),
            _ => Ok(()),
        }
    }

    pub fn project(&self, slug: &str) -> Option<Project> {
        self.db()
            .query_row("SELECT slug, title FROM projects WHERE slug = ?1", [slug], |r| {
                Ok(Project { slug: r.get(0)?, title: r.get(1)? })
            })
            .optional()
            .ok()
            .flatten()
    }

    pub fn projects_for(&self, user: &User) -> Vec<Project> {
        self.list(
            "SELECT slug, title FROM projects WHERE ?1 OR slug IN (SELECT project FROM members WHERE user = ?2)
             ORDER BY title",
            params![user.admin, user.id],
            |r| Ok(Project { slug: r.get(0)?, title: r.get(1)? }),
        )
    }

    /// What ``user`` may do with the project; an administrator edits every project.
    pub fn role(&self, user: &User, slug: &str) -> Option<Role> {
        self.project(slug)?;
        if user.admin {
            return Some(Role::Editor);
        }
        self.db()
            .query_row("SELECT editor FROM members WHERE project = ?1 AND user = ?2", params![slug, user.id], |r| {
                r.get::<_, bool>(0)
            })
            .optional()
            .ok()
            .flatten()
            .map(|editor| if editor { Role::Editor } else { Role::Viewer })
    }

    pub fn set_member(&self, slug: &str, name: &str, role: Option<Role>) -> Result<()> {
        let db = self.db();
        let id: i64 = db
            .query_row("SELECT id FROM users WHERE name = ?1", [name], |r| r.get(0))
            .optional()?
            .ok_or(Error::Missing)?;
        match role {
            Some(role) => db.execute(
                "INSERT INTO members VALUES (?1, ?2, ?3) ON CONFLICT (project, user) DO UPDATE SET editor = ?3",
                params![slug, id, role == Role::Editor],
            )?,
            None => db.execute("DELETE FROM members WHERE project = ?1 AND user = ?2", params![slug, id])?,
        };
        Ok(())
    }

    pub fn members(&self, slug: &str) -> Vec<(String, Role)> {
        self.list(
            "SELECT u.name, m.editor FROM members m JOIN users u ON u.id = m.user WHERE m.project = ?1 ORDER BY u.name",
            [slug],
            |r| Ok((r.get(0)?, if r.get(1)? { Role::Editor } else { Role::Viewer })),
        )
    }
}
