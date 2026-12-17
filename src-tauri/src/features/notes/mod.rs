use std::{
    collections::HashMap,
    sync::{atomic::{AtomicU64, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};

use argon2::{Algorithm, Argon2, Params, Version};
use ring::{aead, rand::{SecureRandom, SystemRandom}};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, String>;
type Key = Zeroizing<[u8; 32]>;
const IDLE: Duration = Duration::from_secs(300);
const LOCKED: &str = "Unlock this category to access its notes.";

struct Access { key: Key, salt: Vec<u8>, touched: Instant }
#[derive(Default)]
struct Session {
    keys: HashMap<i64, Access>,
    generation: u64,
}

impl Session {
    fn synchronize(&mut self, generation: u64) {
        if self.generation != generation {
            self.keys.clear();
            self.generation = generation;
        }
    }
}

#[derive(Default)]
pub(crate) struct Vault {
    session: Mutex<Session>,
    generation: AtomicU64,
}

impl Vault {
    pub(crate) fn lock_all(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut session) = self.session.try_lock() {
            session.synchronize(self.generation.load(Ordering::Acquire));
        }
    }

    pub(crate) fn start(vault: Arc<Self>) {
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(5));
            if let Ok(mut session) = vault.session.try_lock() {
                session.synchronize(vault.generation.load(Ordering::Acquire));
                expire(&mut session.keys);
            }
        });
    }
}

fn expire(keys: &mut HashMap<i64, Access>) {
    keys.retain(|_, access| access.touched.elapsed() < IDLE);
}

fn database(connection: &mut Connection) -> rusqlite::Result<()> {
    connection.execute_batch("PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON; PRAGMA temp_store=MEMORY;")?;
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version == 1 { return Ok(()); }
    if version != 0 { return Err(rusqlite::Error::InvalidQuery); }
    let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version == 1 { return tx.commit(); }
    if version != 0 { return Err(rusqlite::Error::InvalidQuery); }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS note_groups (
           id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, position INTEGER NOT NULL,
           salt BLOB, wrapped_key BLOB
         );
         CREATE TABLE IF NOT EXISTS notes (
           id INTEGER PRIMARY KEY AUTOINCREMENT, group_id INTEGER NOT NULL REFERENCES note_groups(id),
           payload BLOB NOT NULL, pinned INTEGER NOT NULL DEFAULT 0, trashed INTEGER NOT NULL DEFAULT 0,
           modified INTEGER NOT NULL DEFAULT (unixepoch()), revision INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX IF NOT EXISTS notes_group ON notes(group_id, trashed);
         ALTER TABLE notes ADD COLUMN position INTEGER;
         INSERT INTO note_groups (id,name,position) VALUES(0,\"Uncategorised\",-1);
         PRAGMA user_version=1;",
    )?;
    tx.commit()
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).map_err(|_| "Secure randomness is unavailable.")?;
    Ok(bytes)
}

fn derive(password: &str, salt: &[u8]) -> Result<Key> {
    if password.is_empty() || password.len() > 1024 { return Err("Enter a valid category password.".into()); }
    let params = Params::new(65_536, 3, 4, Some(32)).map_err(|_| "Invalid encryption parameters.")?;
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(|_| "Could not derive the category key.")?;
    Ok(key)
}

fn cipher(key: &Key) -> Result<aead::LessSafeKey> {
    aead::UnboundKey::new(&aead::AES_256_GCM, key.as_ref()).map(aead::LessSafeKey::new)
        .map_err(|_| "Invalid encryption key.".into())
}

fn encrypt(key: &Key, context: &str, plain: &[u8]) -> Result<Vec<u8>> {
    let nonce = random::<12>()?;
    let mut bytes = Zeroizing::new(plain.to_vec());
    cipher(key)?.seal_in_place_append_tag(
        aead::Nonce::assume_unique_for_key(nonce), aead::Aad::from(context.as_bytes()), &mut *bytes,
    ).map_err(|_| "Could not encrypt this note.")?;
    let mut record = nonce.to_vec();
    record.extend_from_slice(&bytes);
    Ok(record)
}

fn decrypt(key: &Key, context: &str, record: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let nonce: [u8; 12] = record.get(..12).and_then(|slice| slice.try_into().ok())
        .ok_or("Encrypted data is incomplete.")?;
    let mut bytes = Zeroizing::new(record[12..].to_vec());
    let length = cipher(key)?.open_in_place(
        aead::Nonce::assume_unique_for_key(nonce), aead::Aad::from(context.as_bytes()), &mut bytes,
    ).map_err(|_| "The password is incorrect or the encrypted data was damaged.")?.len();
    bytes.truncate(length);
    Ok(bytes)
}

fn note_context(group: i64, note: i64) -> String { format!("NYX Notes v1 / category {group} / note {note}") }
fn key_context(group: i64) -> String { format!("NYX Notes v1 / category {group} / key") }
fn db(error: rusqlite::Error) -> String { error.to_string() }

#[derive(Serialize)]
struct Group { id: i64, name: String, protected: bool, locked: bool }

#[derive(Serialize, Deserialize)]
pub(crate) struct Content { title: String, body: String, game_id: Option<i64> }

#[derive(Serialize)]
struct Summary { id: i64, group: i64, title: String, pinned: bool, trashed: bool, game_id: Option<i64> }

type Record = (i64, i64, Vec<u8>, bool, bool, i64);

fn record(row: &rusqlite::Row<'_>) -> rusqlite::Result<Record> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Action {
    Status,
    Read { note: i64 },
    List { query: String, trash: bool },
    CreateGroup { name: String },
    RenameGroup { group: i64, name: String },
    Reorder { order: Vec<i64> },
    ReorderNote { note: i64, anchor: i64, before: bool },
    DeleteGroup { group: i64 },
    DeleteLockedGroup { group: i64, confirmed_name: String },
    Create { group: i64, title: String },
    Save { note: i64, revision: i64, content: Content },
    Pin { note: i64, pinned: bool },
    Move { note: i64, target: i64, allow_plaintext: bool },
    Trash { note: i64, trashed: bool },
    Purge { note: i64 },
    EmptyTrash,
    Protect { group: i64, password: String },
    Unlock { group: i64, password: String },
    Lock { group: i64 },
    LockAll,
    Touch { group: i64 },
    Unprotect { group: i64, password: String },
    ChangePassword { group: i64, password: String, new_password: String },
}

fn named_group(group: i64) -> Result<()> {
    if group == 0 { return Err("Choose a named category for this action.".into()); }
    Ok(())
}

fn group_salt(connection: &Connection, group: i64) -> Result<Option<Vec<u8>>> {
    connection.query_row("SELECT salt FROM note_groups WHERE id=?1", [group], |row| row.get(0)).map_err(db)
}

fn group_key<'a>(connection: &Connection, keys: &'a HashMap<i64, Access>, group: i64) -> Result<Option<&'a Key>> {
    let Some(salt) = group_salt(connection, group)? else { return Ok(None); };
    keys.get(&group).filter(|access| access.salt == salt).map(|access| Some(&access.key)).ok_or_else(|| LOCKED.into())
}

fn unlock_key(connection: &Connection, group: i64, password: Zeroizing<String>) -> Result<(Key, Vec<u8>)> {
    let (salt, wrapped): (Vec<u8>, Vec<u8>) = connection.query_row(
        "SELECT salt, wrapped_key FROM note_groups WHERE id=?1 AND salt IS NOT NULL", [group],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional().map_err(db)?.ok_or("This category has no password.")?;
    let wrapping = derive(&password, &salt)?;
    let raw = decrypt(&wrapping, &key_context(group), &wrapped)?;
    let mut key = Zeroizing::new([0; 32]);
    if raw.len() != key.len() { return Err("Invalid category key.".into()); }
    key.copy_from_slice(&raw);
    Ok((key, salt))
}

fn password_record(group: i64, key: &Key, password: Zeroizing<String>) -> Result<([u8; 16], Vec<u8>)> {
    if password.chars().count() < 12 { return Err("Use a passphrase of at least 12 characters.".into()); }
    let salt = random::<16>()?;
    let wrapping = derive(&password, &salt)?;
    Ok((salt, encrypt(&wrapping, &key_context(group), key.as_ref())?))
}

fn encode(content: &Content, key: Option<&Key>, group: i64, note: i64) -> Result<Vec<u8>> {
    if content.title.trim().is_empty() || content.title.chars().count() > 120 || content.body.len() > 1_048_576 {
        return Err("Use a title of 1–120 characters and keep the note under 1 MiB.".into());
    }
    let raw = Zeroizing::new(serde_json::to_vec(content).map_err(|error| error.to_string())?);
    match key {
        Some(key) => encrypt(key, &note_context(group, note), &raw),
        None => Ok(raw.to_vec()),
    }
}

fn decode(payload: &[u8], key: Option<&Key>, group: i64, note: i64) -> Result<Content> {
    let plain;
    let bytes = if let Some(key) = key {
        plain = decrypt(key, &note_context(group, note), payload)?;
        plain.as_slice()
    } else { payload };
    serde_json::from_slice(bytes).map_err(|_| "Could not read this note.".into())
}

fn get(connection: &Connection, note: i64) -> Result<Record> {
    connection.query_row("SELECT id,group_id,payload,pinned,trashed,revision FROM notes WHERE id=?1", [note], record)
        .optional().map_err(db)?.ok_or_else(|| "This note no longer exists.".into())
}

fn group_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 70 { return Err("Use a category name of 1–70 characters.".into()); }
    Ok(name)
}

fn convert(connection: &Connection, group: i64, key: &Key, protect: bool) -> Result<()> {
    let mut stmt = connection.prepare("SELECT id,payload FROM notes WHERE group_id=?1").map_err(db)?;
    let mut rows = stmt.query([group]).map_err(db)?;
    while let Some(row) = rows.next().map_err(db)? {
        let note: i64 = row.get(0).map_err(db)?;
        let raw = Zeroizing::new(row.get::<_, Vec<u8>>(1).map_err(db)?);
        let context = note_context(group, note);
        let converted = if protect { Zeroizing::new(encrypt(key, &context, &raw)?) }
            else { decrypt(key, &context, &raw)? };
        connection.execute("UPDATE notes SET payload=?1 WHERE id=?2", params![converted.as_slice(), note]).map_err(db)?;
    }
    Ok(())
}

fn perform(connection: &Connection, keys: &mut HashMap<i64, Access>, action: Action) -> Result<serde_json::Value> {
    use serde_json::{json, Value::Null};
    expire(keys);
    let value = match action {
        Action::Status => {
            let mut stmt = connection.prepare("SELECT id,name,salt FROM note_groups ORDER BY position,id").map_err(db)?;
            let groups = stmt.query_map([], |row| {
                let (id, name, salt): (i64, String, Option<Vec<u8>>) = (row.get(0)?, row.get(1)?, row.get(2)?);
                let locked = salt.as_ref().is_some_and(|salt| !keys.get(&id).is_some_and(|access| &access.salt == salt));
                Ok(Group { id, name, protected: salt.is_some(), locked })
            }).map_err(db)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db)?;
            json!(groups)
        }
        Action::List { query, trash } => {
            let query = query.trim().to_lowercase();
            let mut stmt = connection.prepare(
                "SELECT n.id,n.group_id,n.payload,n.pinned,n.trashed,n.revision,g.salt
                 FROM notes n JOIN note_groups g ON g.id=n.group_id WHERE n.trashed=?1
                 ORDER BY n.position IS NULL,n.position,n.pinned DESC,n.modified DESC,n.id DESC",
            ).map_err(db)?;
            let mut rows = stmt.query([trash]).map_err(db)?;
            let mut result = Vec::new();
            while let Some(row) = rows.next().map_err(db)? {
                let group = row.get(1).map_err(db)?;
                let key = if let Some(salt) = row.get::<_, Option<Vec<u8>>>(6).map_err(db)? {
                    let Some(access) = keys.get(&group).filter(|access| access.salt == salt) else { continue; };
                    Some(&access.key)
                } else { None };
                let (id, _, payload, pinned, trashed, _) = record(row).map_err(db)?;
                let content = decode(&payload, key, group, id)?;
                if query.is_empty() || content.title.to_lowercase().contains(&query) || content.body.to_lowercase().contains(&query) {
                    result.push(Summary { id, group, title: content.title, pinned, trashed, game_id: content.game_id });
                }
            }
            json!(result)
        }
        Action::Read { note } => {
            let (_, group, payload, pinned, trashed, revision) = get(connection, note)?;
            let content = decode(&payload, group_key(connection, keys, group)?, group, note)?;
            if let Some(access) = keys.get_mut(&group) { access.touched = Instant::now(); }
            json!({ "id":note, "group":group, "pinned":pinned, "trashed":trashed, "revision":revision, "content":content })
        }
        Action::CreateGroup { name } => {
            connection.execute("INSERT INTO note_groups(name,position) VALUES(?1,(SELECT COALESCE(MAX(position),-1)+1 FROM note_groups WHERE id<>0))",
                [group_name(&name)?]).map_err(db)?;
            json!(connection.last_insert_rowid())
        }
        Action::RenameGroup { group, name } => {
            named_group(group)?;
            group_key(connection, keys, group)?;
            connection.execute("UPDATE note_groups SET name=?1 WHERE id=?2", params![group_name(&name)?,group]).map_err(db)?;
            Null
        }
        Action::Reorder { order } => {
            let count: usize = connection.query_row("SELECT count(*) FROM note_groups", [], |row| row.get(0)).map_err(db)?;
            if order.len() != count || order.iter().collect::<std::collections::HashSet<_>>().len() != count {
                return Err("The category list changed. Try reordering again.".into());
            }
            for (index, group) in order.iter().enumerate() {
                if connection.execute("UPDATE note_groups SET position=?1 WHERE id=?2", params![index, group]).map_err(db)? != 1 {
                    return Err("The category list changed. Try reordering again.".into());
                }
            }
            Null
        }
        Action::ReorderNote { note, anchor, before } => {
            let (_, group, _, _, trashed, _) = get(connection, note)?;
            let (_, target_group, _, _, target_trashed, _) = get(connection, anchor)?;
            group_key(connection, keys, group)?;
            if trashed || target_trashed || group != target_group || note == anchor {
                return Err("Reorder notes within the same group of active notes.".into());
            }
            let mut stmt = connection.prepare(
                "SELECT id FROM notes WHERE group_id=?1 AND trashed=0 AND id<>?2
                 ORDER BY position IS NULL,position,pinned DESC,modified DESC,id DESC",
            ).map_err(db)?;
            let mut order = stmt.query_map(params![group,note], |row| row.get::<_, i64>(0))
                .map_err(db)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db)?;
            let index = order.iter().position(|id| *id == anchor).ok_or("This note moved. Try again.")?;
            order.insert(index + usize::from(!before), note);
            for (index, id) in order.into_iter().enumerate() {
                connection.execute("UPDATE notes SET position=?1 WHERE id=?2", params![index,id]).map_err(db)?;
            }
            Null
        }
        Action::DeleteGroup { group } => {
            named_group(group)?;
            group_key(connection, keys, group)?;
            let count: i64 = connection.query_row("SELECT count(*) FROM notes WHERE group_id=?1", [group], |row| row.get(0)).map_err(db)?;
            if count != 0 { return Err("Move or remove this category’s notes, including notes in Trash, first.".into()); }
            connection.execute("DELETE FROM note_groups WHERE id=?1", [group]).map_err(db)?;
            keys.remove(&group);
            Null
        }
        Action::DeleteLockedGroup { group, confirmed_name } => {
            named_group(group)?;
            let (name, salt): (String, Option<Vec<u8>>) = connection.query_row(
                "SELECT name,salt FROM note_groups WHERE id=?1", [group],
                |row| Ok((row.get(0)?, row.get(1)?)),
            ).map_err(db)?;
            if name != confirmed_name || !salt.is_some_and(|salt|
                keys.get(&group).is_none_or(|access| access.salt != salt)) {
                return Err("The category changed. Review it before trying again.".into());
            }
            connection.execute("DELETE FROM notes WHERE group_id=?1", [group]).map_err(db)?;
            connection.execute("DELETE FROM note_groups WHERE id=?1", [group]).map_err(db)?;
            keys.remove(&group);
            Null
        }
        Action::Create { group, title } => {
            let key = group_key(connection, keys, group)?;
            connection.execute("INSERT INTO notes(group_id,payload) VALUES(?1,X'')", [group]).map_err(db)?;
            let id = connection.last_insert_rowid();
            let payload = encode(&Content { title, body: String::new(), game_id: None }, key, group, id)?;
            connection.execute("UPDATE notes SET payload=?1 WHERE id=?2", params![payload,id]).map_err(db)?;
            json!(id)
        }
        Action::Save { note, revision, content } => {
            let (_, group, _, _, trashed, actual) = get(connection, note)?;
            if actual != revision || trashed { return Err("This note changed elsewhere. Reopen it before saving.".into()); }
            let payload = encode(&content, group_key(connection, keys, group)?, group, note)?;
            let changed = connection.execute(
                "UPDATE notes SET payload=?1,modified=unixepoch(),revision=revision+1 WHERE id=?2 AND revision=?3 AND trashed=0",
                params![payload,note,revision],
            ).map_err(db)?;
            if changed != 1 { return Err("This note changed elsewhere. Reopen it before saving.".into()); }
            if let Some(access) = keys.get_mut(&group) { access.touched = Instant::now(); }
            json!(revision+1)
        }
        Action::Pin { note, pinned } => {
            let (_, group, _, _, _, _) = get(connection, note)?;
            group_key(connection, keys, group)?;
            connection.execute("UPDATE notes SET pinned=?1 WHERE id=?2", params![pinned,note]).map_err(db)?;
            Null
        }
        Action::Move { note, target, allow_plaintext } => {
            let (_, group, payload, _, trashed, revision) = get(connection, note)?;
            if trashed { return Err("Restore this note before moving it.".into()); }
            let from = group_key(connection, keys, group)?;
            let to = group_key(connection, keys, target)?;
            if from.is_some() && to.is_none() && !allow_plaintext {
                return Err("Confirm moving into an unprotected category.".into());
            }
            let content = decode(&payload, from, group, note)?;
            let payload = encode(&content, to, target, note)?;
            if connection.execute("UPDATE notes SET group_id=?1,payload=?2,position=NULL,revision=revision+1 WHERE id=?3 AND revision=?4",
                params![target,payload,note,revision]).map_err(db)? != 1 { return Err("This note changed elsewhere.".into()); }
            Null
        }
        Action::Trash { note, trashed } => {
            let (_, group, _, _, _, _) = get(connection, note)?;
            group_key(connection, keys, group)?;
            connection.execute("UPDATE notes SET trashed=?1,revision=revision+1 WHERE id=?2", params![trashed,note]).map_err(db)?;
            Null
        }
        Action::Purge { note } => {
            let (_, group, _, _, trashed, _) = get(connection, note)?;
            group_key(connection, keys, group)?;
            if !trashed { return Err("Move the note to Trash first.".into()); }
            connection.execute("DELETE FROM notes WHERE id=?1 AND trashed=1", [note]).map_err(db)?;
            Null
        }
        Action::EmptyTrash => {
            let mut removed = connection.execute(
                "DELETE FROM notes WHERE trashed=1 AND group_id IN (SELECT id FROM note_groups WHERE salt IS NULL)", [],
            ).map_err(db)?;
            for (&group, access) in keys.iter() {
                removed += connection.execute(
                    "DELETE FROM notes WHERE trashed=1 AND group_id=?1
                     AND EXISTS (SELECT 1 FROM note_groups WHERE id=?1 AND salt=?2)",
                    params![group, access.salt],
                ).map_err(db)?;
            }
            let remaining: usize = connection.query_row("SELECT count(*) FROM notes WHERE trashed=1", [], |row| row.get(0)).map_err(db)?;
            json!({ "removed": removed, "remaining": remaining })
        }
        Action::Protect { group, password } => {
            named_group(group)?;
            let password = Zeroizing::new(password);
            if group_salt(connection, group)?.is_some() { return Err("This category already has a password.".into()); }
            let key = Zeroizing::new(random::<32>()?);
            let (salt, wrapped) = password_record(group, &key, password)?;
            convert(connection, group, &key, true)?;
            connection.execute("UPDATE note_groups SET salt=?1,wrapped_key=?2 WHERE id=?3", params![&salt[..],wrapped,group]).map_err(db)?;
            keys.remove(&group);
            Null
        }
        Action::Unlock { group, password } => {
            let (key, salt) = unlock_key(connection, group, Zeroizing::new(password))?;
            keys.insert(group, Access { key, salt, touched: Instant::now() });
            Null
        }
        Action::Lock { group } => { keys.remove(&group); Null }
        Action::LockAll => { keys.clear(); Null }
        Action::Touch { group } => {
            if let Some(access) = keys.get_mut(&group) { access.touched = Instant::now(); }
            Null
        }
        Action::Unprotect { group, password } => {
            let (key, _) = unlock_key(connection, group, Zeroizing::new(password))?;
            convert(connection, group, &key, false)?;
            connection.execute("UPDATE note_groups SET salt=NULL,wrapped_key=NULL WHERE id=?1", [group]).map_err(db)?;
            keys.remove(&group);
            Null
        }
        Action::ChangePassword { group, password, new_password } => {
            let new_password = Zeroizing::new(new_password);
            let (key, _) = unlock_key(connection, group, Zeroizing::new(password))?;
            let (salt, wrapped) = password_record(group, &key, new_password)?;
            connection.execute("UPDATE note_groups SET salt=?1,wrapped_key=?2 WHERE id=?3",
                params![&salt[..],wrapped,group]).map_err(db)?;
            keys.remove(&group);
            Null
        }
    };
    Ok(value)
}

#[tauri::command]
pub(crate) async fn notebook(window: tauri::WebviewWindow, app: AppHandle, action: Action) -> Result<serde_json::Value> {
    if window.label() != "main" { return Err("Open Notes in the NYX window.".into()); }
    let vault = app.state::<Arc<Vault>>().inner().clone();
    let generation = vault.generation.load(Ordering::Acquire);
    let path = app.state::<crate::features::data_location::Location>().file("notes.sqlite3")?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut session = vault.session.lock().map_err(|_| "Notes are temporarily unavailable.")?;
        let current = vault.generation.load(Ordering::Acquire);
        session.synchronize(current);
        if generation != current {
            return Err(LOCKED.into());
        }
        let mut connection = crate::data_location::open_database(&path, rusqlite::OpenFlags::default()).map_err(db)?;
        connection.busy_timeout(Duration::from_secs(3)).map_err(db)?;
        database(&mut connection).map_err(db)?;
        let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(db)?;
        let result = perform(&tx, &mut session.keys, action);
        let current = vault.generation.load(Ordering::Acquire);
        if generation != current {
            session.synchronize(current);
            return Err(LOCKED.into());
        }
        let response = result?;
        tx.commit().map_err(db)?;
        Ok(response)
    }).await.map_err(|error| error.to_string())?
}


#[cfg(test)]
mod tests {
    use super::*;

    fn action(connection: &Connection, keys: &mut HashMap<i64, Access>, json: serde_json::Value) -> Result<serde_json::Value> {
        perform(connection, keys, serde_json::from_value(json).unwrap())
    }

    #[test]
    fn deleting_a_locked_category_requires_its_name_and_includes_trash() {
        use serde_json::json;
        let mut connection = Connection::open_in_memory().unwrap();
        database(&mut connection).unwrap();
        let tx = connection.transaction().unwrap();
        let mut keys = HashMap::new();
        action(&tx, &mut keys, json!({"kind":"create_group","name":"Private"})).unwrap();
        let note = action(&tx, &mut keys, json!({"kind":"create","group":1,"title":"Trashed"})).unwrap();
        action(&tx, &mut keys, json!({"kind":"trash","note":note,"trashed":true})).unwrap();
        let other = action(&tx, &mut keys, json!({"kind":"create","group":0,"title":"Keep"})).unwrap();
        let remove = json!({"kind":"delete_locked_group","group":1,"confirmed_name":"Private"});
        assert!(action(&tx, &mut keys, remove.clone()).is_err());
        action(&tx, &mut keys, json!({"kind":"protect","group":1,"password":"long test passphrase"})).unwrap();
        action(&tx, &mut keys, json!({"kind":"unlock","group":1,"password":"long test passphrase"})).unwrap();
        assert!(action(&tx, &mut keys, remove.clone()).is_err());
        action(&tx, &mut keys, json!({"kind":"lock","group":1})).unwrap();
        assert!(action(&tx, &mut keys, json!({"kind":"delete_locked_group","group":1,"confirmed_name":"Other"})).is_err());
        action(&tx, &mut keys, remove).unwrap();
        assert!(group_salt(&tx, 1).is_err());
        assert!(get(&tx, note.as_i64().unwrap()).is_err());
        assert!(get(&tx, other.as_i64().unwrap()).is_ok());
    }

    #[test]
    fn password_protection_hides_search_and_trash_and_authenticates_saved_payloads() {
        use serde_json::json;
        let mut db = Connection::open_in_memory().unwrap();
        database(&mut db).unwrap();
        let mut keys = HashMap::new();
        let tx = db.transaction().unwrap();
        action(&tx, &mut keys, json!({"kind":"create_group","name":"Private"})).unwrap();
        action(&tx, &mut keys, json!({"kind":"create_group","name":"General"})).unwrap();
        action(&tx, &mut keys, json!({"kind":"protect","group":1,"password":"long private test passphrase"})).unwrap();
        assert_eq!(action(&tx, &mut keys, json!({"kind":"unlock","group":1,"password":"incorrect password"})).unwrap_err(),
            "The password is incorrect or the encrypted data was damaged.");
        action(&tx, &mut keys, json!({"kind":"unlock","group":1,"password":"long private test passphrase"})).unwrap();
        let id = action(&tx, &mut keys, json!({"kind":"create","group":1,"title":"Private title"})).unwrap().as_i64().unwrap();
        let content = json!({"title":"Private title","body":"sensitive-marker","game_id":440});
        action(&tx, &mut keys, json!({"kind":"save","note":id,"revision":0,"content":content})).unwrap();
        assert!(action(&tx, &mut keys, json!({"kind":"save","note":id,"revision":0,"content":content})).is_err());
        let original = get(&tx, id).unwrap().2;
        assert!(!original.windows(b"sensitive-marker".len()).any(|part| part == b"sensitive-marker"));
        assert!(!original.windows(b"Private title".len()).any(|part| part == b"Private title"));
        assert!(action(&tx, &mut keys, json!({"kind":"move","note":id,"target":2,"allow_plaintext":false})).is_err());
        assert_eq!(action(&tx, &mut keys, json!({"kind":"list","query":"sensitive-marker","trash":false})).unwrap()
            .as_array().unwrap().len(), 1);
        action(&tx, &mut keys, json!({"kind":"trash","note":id,"trashed":true})).unwrap();
        action(&tx, &mut keys, json!({"kind":"lock","group":1})).unwrap();
        assert_eq!(action(&tx, &mut keys, json!({"kind":"list","query":"","trash":true})).unwrap(), json!([]));
        assert_eq!(action(&tx, &mut keys, json!({"kind":"trash","note":id,"trashed":false})).unwrap_err(), LOCKED);
        let loose = action(&tx, &mut keys, json!({"kind":"create","group":0,"title":"Disposable fixture"})).unwrap();
        action(&tx, &mut keys, json!({"kind":"trash","note":loose,"trashed":true})).unwrap();
        assert_eq!(action(&tx, &mut keys, json!({"kind":"empty_trash"})).unwrap(), json!({"removed":1,"remaining":1}));
        action(&tx, &mut keys, json!({"kind":"change_password","group":1,"password":"long private test passphrase",
            "new_password":"another private passphrase"})).unwrap();
        assert_eq!(get(&tx, id).unwrap().2, original);
        action(&tx, &mut keys, json!({"kind":"unlock","group":1,"password":"another private passphrase"})).unwrap();
        assert_eq!(action(&tx, &mut keys, json!({"kind":"read","note":id})).unwrap()["content"], content);
        assert!(decrypt(&keys[&1].key, &note_context(1, id + 1), &original).is_err());
        let mut corrupt = original;
        *corrupt.last_mut().unwrap() ^= 1;
        tx.execute("UPDATE notes SET payload=?1 WHERE id=?2", params![corrupt,id]).unwrap();
        assert!(action(&tx, &mut keys, json!({"kind":"read","note":id})).is_err());
        assert_eq!(action(&tx, &mut keys, json!({"kind":"empty_trash"})).unwrap(), json!({"removed":1,"remaining":0}));
    }

    #[test]
    fn a_lock_requested_during_a_command_invalidates_the_session() {
        let vault = Vault::default();
        let mut session = vault.session.lock().unwrap();
        session.keys.insert(1, Access { key: Zeroizing::new([7; 32]), salt: vec![1; 16], touched: Instant::now() });
        vault.lock_all();
        session.synchronize(vault.generation.load(Ordering::Acquire));
        assert!(session.keys.is_empty());
    }

    #[test]
    fn protects_existing_and_trashed_notes_and_discard_expired_keys() {
        use serde_json::json;
        let mut db = Connection::open_in_memory().unwrap();
        database(&mut db).unwrap();
        let mut keys = HashMap::new();
        let tx = db.transaction().unwrap();
        action(&tx, &mut keys, json!({"kind":"create_group","name":"Project"})).unwrap();
        action(&tx, &mut keys, json!({"kind":"create","group":1,"title":"Recoverable"})).unwrap();
        action(&tx, &mut keys, json!({"kind":"trash","note":1,"trashed":true})).unwrap();
        action(&tx, &mut keys, json!({"kind":"protect","group":1,"password":"long fixture password"})).unwrap();
        assert!(serde_json::from_slice::<Content>(&get(&tx, 1).unwrap().2).is_err());
        action(&tx, &mut keys, json!({"kind":"unlock","group":1,"password":"long fixture password"})).unwrap();
        keys.get_mut(&1).unwrap().touched = Instant::now() - IDLE;
        assert_eq!(action(&tx, &mut keys, json!({"kind":"read","note":1})).unwrap_err(), LOCKED);
        action(&tx, &mut keys, json!({"kind":"unprotect","group":1,"password":"long fixture password"})).unwrap();
        assert_eq!(action(&tx, &mut keys, json!({"kind":"read","note":1})).unwrap()["content"]["title"], "Recoverable");
    }

    #[test]
    fn migrates_existing_notes_and_persists_manual_order_for_uncategorised_notes() {
        use serde_json::json;
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE note_groups (id INTEGER PRIMARY KEY AUTOINCREMENT,name TEXT NOT NULL,position INTEGER NOT NULL,salt BLOB,wrapped_key BLOB);
             CREATE TABLE notes (id INTEGER PRIMARY KEY AUTOINCREMENT,group_id INTEGER NOT NULL REFERENCES note_groups(id),
               payload BLOB NOT NULL,pinned INTEGER NOT NULL DEFAULT 0,trashed INTEGER NOT NULL DEFAULT 0,
               modified INTEGER NOT NULL DEFAULT (unixepoch()),revision INTEGER NOT NULL DEFAULT 0);
             INSERT INTO note_groups (id,name,position) VALUES(1,'Project',0);"
        ).unwrap();
        db.execute("INSERT INTO notes (group_id,payload) VALUES(1,?1)",
            [br#"{"title":"Existing","body":"Before the update","game_id":null}"#.as_slice()]).unwrap();
        database(&mut db).unwrap();
        database(&mut db).unwrap();
        let mut keys = HashMap::new();
        let tx = db.transaction().unwrap();
        assert_eq!(action(&tx, &mut keys, json!({"kind":"status"})).unwrap().as_array().unwrap().len(), 2);
        action(&tx, &mut keys, json!({"kind":"reorder","order":[1,0]})).unwrap();
        assert_eq!(action(&tx, &mut keys, json!({"kind":"status"})).unwrap()[1]["id"], 0);
        assert_eq!(action(&tx, &mut keys, json!({"kind":"read","note":1})).unwrap()["content"]["title"], "Existing");
        for title in ["First loose note", "Second loose note"] {
            action(&tx, &mut keys, json!({"kind":"create","group":0,"title":title})).unwrap();
        }
        action(&tx, &mut keys, json!({"kind":"reorder_note","note":2,"anchor":3,"before":true})).unwrap();
        action(&tx, &mut keys, json!({"kind":"pin","note":3,"pinned":true})).unwrap();
        let list = action(&tx, &mut keys, json!({"kind":"list","query":"","trash":false})).unwrap();
        let loose = list.as_array().unwrap().iter().filter(|note| note["group"] == 0)
            .map(|note| note["id"].as_i64().unwrap()).collect::<Vec<_>>();
        assert_eq!(loose, [2,3]);
        assert!(action(&tx, &mut keys, json!({"kind":"reorder_note","note":2,"anchor":1,"before":true})).is_err());
        assert!(action(&tx, &mut keys, json!({"kind":"protect","group":0,"password":"a long test password"})).is_err());
        action(&tx, &mut keys, json!({"kind":"move","note":1,"target":0,"allow_plaintext":false})).unwrap();
        assert_eq!(action(&tx, &mut keys, json!({"kind":"read","note":1})).unwrap()["group"], 0);
        tx.commit().unwrap();
    }

}
