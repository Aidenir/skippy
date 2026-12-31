use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use skipper_protocol::{
    Change, Chat, ChatId, Cursor, Event, Item, ItemId, LogId, Request, RequestId, RequestState,
    Snapshot, TextAppended, Timestamp, Turn,
};
use tokio::sync::watch;

/// Each entry moves the database one version up. Never change one that shipped.
const MIGRATIONS: &[&str] = &[
    include_str!("schema/001_start.sql"),
    include_str!("schema/002_projects.sql"),
    include_str!("schema/003_agent_tools.sql"),
    include_str!("schema/004_merges.sql"),
    include_str!("schema/005_automatic_work.sql"),
    include_str!("schema/006_web_pages.sql"),
    include_str!("schema/007_outside_merges.sql"),
    include_str!("schema/008_waiting_tasks.sql"),
    include_str!("schema/009_chat_choices.sql"),
    include_str!("schema/010_standing_answers.sql"),
    include_str!("schema/011_strict_answers.sql"),
    include_str!("schema/012_fixes.sql"),
    include_str!("schema/013_automatic_merges.sql"),
    include_str!("schema/014_switching_agents.sql"),
    include_str!("schema/015_later_tickets.sql"),
    include_str!("schema/016_paid_usage.sql"),
    include_str!("schema/017_search.sql"),
    include_str!("schema/018_missing_parts.sql"),
    include_str!("schema/019_task_files.sql"),
];

const LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// The one database. Every change and the event that announces it are saved together.
pub struct Store {
    connection: Mutex<Connection>,
    latest: watch::Sender<u64>,
}

/// One transaction. All reads in it see the same moment.
pub struct Tx<'a> {
    pub(crate) sql: Transaction<'a>,
    pub now: Timestamp,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        // SQLite does not always wait by itself while another program opens the same
        // database, which happens when a device is paired just as the server starts.
        let deadline = Instant::now() + LOCK_TIMEOUT;
        let connection = loop {
            match connect(path) {
                Err(error) if is_busy(&error) && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                result => break result?,
            }
        };
        let store = Self {
            connection: Mutex::new(connection),
            latest: watch::Sender::new(0),
        };
        let latest = store.read(|tx| tx.latest_seq())?;
        store.latest.send_replace(latest);
        Ok(store)
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A panic rolled its transaction back, so the connection is still good.
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn read<T>(&self, work: impl FnOnce(&Tx) -> Result<T>) -> Result<T> {
        let mut connection = self.lock();
        let tx = Tx {
            sql: connection.transaction()?,
            now: now(),
        };
        work(&tx)
    }

    pub fn write<T>(&self, work: impl FnOnce(&Tx) -> Result<T>) -> Result<T> {
        self.write_at(now(), work)
    }

    pub fn write_at<T>(&self, now: Timestamp, work: impl FnOnce(&Tx) -> Result<T>) -> Result<T> {
        let mut connection = self.lock();
        let tx = Tx {
            sql: connection.transaction_with_behavior(TransactionBehavior::Immediate)?,
            now,
        };
        let result = work(&tx)?;
        let latest = tx.latest_seq()?;
        tx.sql.commit()?;
        self.latest.send_if_modified(|old| {
            let changed = *old != latest;
            *old = latest;
            changed
        });
        Ok(result)
    }

    /// Tells when there are new events.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.latest.subscribe()
    }

    /// Copies the database into `folder`, at most once a day, and keeps the last seven.
    pub fn back_up(&self, folder: &Path) -> Result<()> {
        let day: String = self
            .lock()
            .query_row("SELECT date('now')", [], |row| row.get(0))?;
        let target = folder.join(format!("skipper-{day}.db"));
        if target.exists() {
            return Ok(());
        }
        let unfinished = folder.join("unfinished.db");
        copy_open_database(&self.lock(), &unfinished)?;
        start_new_log(&unfinished)?;
        std::fs::rename(&unfinished, &target)?;

        let mut copies: Vec<PathBuf> = std::fs::read_dir(folder)?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                let name = path.file_name().and_then(|name| name.to_str());
                name.is_some_and(|name| name.starts_with("skipper-") && name.ends_with(".db"))
            })
            .collect();
        copies.sort();
        for old in copies.iter().rev().skip(7) {
            std::fs::remove_file(old)?;
        }
        Ok(())
    }
}

/// Copies a database that no server uses, whatever version wrote it.
pub fn copy_database(path: &Path, target: &Path) -> Result<()> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(LOCK_TIMEOUT)?;
    copy_open_database(&connection, target)
}

fn copy_open_database(connection: &Connection, target: &Path) -> Result<()> {
    let temporary = target.with_extension("tmp");
    let _ = std::fs::remove_file(&temporary);
    let path = temporary.to_str().context("the path is not valid text")?;
    connection.execute("VACUUM INTO ?1", [path])?;
    std::fs::File::open(&temporary)?.sync_all()?;
    std::fs::rename(&temporary, target)?;
    Ok(())
}

/// Event numbers repeat after restoring a copy that apps saw later events than. A new
/// log id makes every app start over instead of skipping events.
pub fn start_new_log(copy: &Path) -> Result<()> {
    Connection::open(copy)?.execute(
        "UPDATE meta SET value = ?1 WHERE key = 'log_id'",
        [new_id()],
    )?;
    Ok(())
}

fn connect(path: &Path) -> Result<Connection> {
    let mut connection = Connection::open(path)?;
    connection.busy_timeout(LOCK_TIMEOUT)?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    // A saved message has to survive a power cut too.
    connection.pragma_update(None, "synchronous", "FULL")?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    migrate(&mut connection)?;
    Ok(connection)
}

fn is_busy(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<rusqlite::Error>()
        .and_then(rusqlite::Error::sqlite_error_code)
        == Some(rusqlite::ErrorCode::DatabaseBusy)
}

fn migrate(connection: &mut Connection) -> Result<()> {
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: u32 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let version = version as usize;
    if version > MIGRATIONS.len() {
        bail!("this data was written by a newer version of Skipper");
    }
    for migration in MIGRATIONS.iter().skip(version) {
        tx.execute_batch(migration)?;
    }
    tx.pragma_update(None, "user_version", MIGRATIONS.len() as u32)?;
    tx.execute(
        "INSERT OR IGNORE INTO meta (key, value) VALUES ('log_id', ?1)",
        [new_id()],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn now() -> Timestamp {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as Timestamp)
}

/// Sorts by the time it was made.
pub fn new_id() -> String {
    uuid::Uuid::now_v7().simple().to_string()
}

pub(crate) fn to_json(value: &impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

impl Tx<'_> {
    pub(crate) fn one<T: DeserializeOwned>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
    ) -> Result<Option<T>> {
        let json: Option<String> = self
            .sql
            .prepare_cached(sql)?
            .query_row(params, |row| row.get(0))
            .optional()?;
        Ok(json.as_deref().map(serde_json::from_str).transpose()?)
    }

    pub(crate) fn many<T: DeserializeOwned>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<T>> {
        let mut statement = self.sql.prepare_cached(sql)?;
        let rows = statement.query_map(params, |row| row.get::<_, String>(0))?;
        rows.map(|json| Ok(serde_json::from_str(&json?)?)).collect()
    }

    pub(crate) fn run(&self, sql: &str, params: impl rusqlite::Params) -> Result<usize> {
        Ok(self.sql.prepare_cached(sql)?.execute(params)?)
    }

    pub(crate) fn exists(&self, sql: &str, params: impl rusqlite::Params) -> Result<bool> {
        Ok(self.sql.prepare_cached(sql)?.exists(params)?)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .sql
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.run(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    // Events

    /// The highest number ever given out, also when that event is gone.
    pub fn latest_seq(&self) -> Result<u64> {
        let seq: Option<i64> = self
            .sql
            .prepare_cached("SELECT seq FROM sqlite_sequence WHERE name = 'events'")?
            .query_row([], |row| row.get(0))
            .optional()?;
        Ok(seq.unwrap_or(0) as u64)
    }

    pub fn cursor(&self) -> Result<Cursor> {
        Ok(Cursor {
            log_id: LogId(self.meta("log_id")?.context("the log id is missing")?),
            seq: self.latest_seq()?,
        })
    }

    pub fn events_after(&self, seq: u64, limit: u32) -> Result<Vec<Event>> {
        let mut statement = self.sql.prepare_cached(
            "SELECT seq, at, change FROM events WHERE seq > ?1 ORDER BY seq LIMIT ?2",
        )?;
        let rows = statement.query_map(params![seq as i64, limit], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        rows.map(|row| {
            let (seq, at, change) = row?;
            Ok(Event {
                seq: seq as u64,
                at: at as u64,
                change: serde_json::from_str(&change)?,
            })
        })
        .collect()
    }

    /// `step_of` marks an event that is only a step towards that item's final text.
    pub(crate) fn append(&self, change: &Change, step_of: Option<&ItemId>) -> Result<()> {
        self.run(
            "INSERT INTO events (at, change, step_of) VALUES (?1, ?2, ?3)",
            params![
                self.now as i64,
                to_json(change)?,
                step_of.map(|id| id.0.as_str())
            ],
        )?;
        Ok(())
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        Ok(Snapshot {
            cursor: self.cursor()?,
            chats: self.many("SELECT value FROM chats ORDER BY id", [])?,
            running_turns: self.many("SELECT value FROM turns WHERE running ORDER BY id", [])?,
            open_requests: self.many("SELECT value FROM requests WHERE open ORDER BY id", [])?,
            open_decisions: self.open_decisions()?,
            running_work: self.many(
                "SELECT value FROM items WHERE unfinished
                     AND value ->> '$.content.type' IN ('subagent', 'shell')
                 ORDER BY chat_id, position",
                [],
            )?,
            projects: self.projects()?,
            repositories: self.repositories()?,
            tasks: self.tasks()?,
            tickets: self.tickets()?,
            pull_requests: self.pull_requests()?,
            worktrees: self.worktrees()?,
            terminals: self.terminals()?,
            plan_limits: self.plan_limits()?,
            web_pages: self.web_pages()?,
            standing_answers: self.standing_answers()?,
            services: self.services()?,
            settings: self.settings()?,
        })
    }

    // Chats, turns, items and requests

    pub fn chat(&self, id: &ChatId) -> Result<Option<Chat>> {
        self.one("SELECT value FROM chats WHERE id = ?1", [&id.0])
    }

    pub fn is_any_agent_working(&self) -> Result<bool> {
        self.exists(
            "SELECT 1 FROM chats WHERE value ->> 'status' = 'working'",
            [],
        )
    }

    pub fn put_chat(&self, chat: &Chat) -> Result<()> {
        self.run(
            "INSERT INTO chats (id, project_id, task_id, value) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET project_id = excluded.project_id,
                 task_id = excluded.task_id, value = excluded.value",
            params![
                chat.id.0,
                chat.project_id.as_ref().map(|id| &id.0),
                chat.task_id.as_ref().map(|id| &id.0),
                to_json(chat)?
            ],
        )?;
        self.append(&Change::Chat(chat.clone()), None)
    }

    pub fn running_turn(&self, chat: &ChatId) -> Result<Option<Turn>> {
        self.one(
            "SELECT value FROM turns WHERE chat_id = ?1 AND running",
            [&chat.0],
        )
    }

    pub fn put_turn(&self, turn: &Turn) -> Result<()> {
        self.run(
            "INSERT INTO turns (id, chat_id, running, value) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET running = excluded.running, value = excluded.value",
            params![
                turn.id.0,
                turn.chat_id.0,
                turn.end.is_none(),
                to_json(turn)?
            ],
        )?;
        self.append(&Change::Turn(turn.clone()), None)
    }

    pub fn item(&self, id: &ItemId) -> Result<Option<Item>> {
        self.one("SELECT value FROM items WHERE id = ?1", [&id.0])
    }

    /// The newest items before a position, oldest first, and whether there are older ones.
    pub fn items(
        &self,
        chat: &ChatId,
        before: Option<u64>,
        limit: usize,
    ) -> Result<(Vec<Item>, bool)> {
        let before = before.map_or(i64::MAX, |position| {
            i64::try_from(position).unwrap_or(i64::MAX)
        });
        let mut items: Vec<Item> = self.many(
            "SELECT value FROM items WHERE chat_id = ?1 AND position < ?2
             ORDER BY position DESC LIMIT ?3",
            params![chat.0, before, limit as i64 + 1],
        )?;
        let has_more = items.len() > limit;
        items.truncate(limit);
        items.reverse();
        Ok((items, has_more))
    }

    /// The turns that items belong to, and what was asked in them. The newest page also
    /// gets the running turn, and requests that are open or belong to no turn.
    pub fn around_items(
        &self,
        chat: &ChatId,
        items: &[Item],
        is_newest: bool,
    ) -> Result<(Vec<Turn>, Vec<Request>)> {
        let ids: BTreeSet<&str> = items
            .iter()
            .filter_map(|item| Some(item.turn_id.as_ref()?.0.as_str()))
            .collect();
        let ids = to_json(&ids)?;
        let turns = self.many(
            "SELECT value FROM turns WHERE chat_id = ?1
                 AND (id IN (SELECT value FROM json_each(?2)) OR (?3 AND running))
             ORDER BY id",
            params![chat.0, ids, is_newest],
        )?;
        let requests = self.many(
            "SELECT value FROM requests WHERE chat_id = ?1
                 AND (value ->> 'turnId' IN (SELECT value FROM json_each(?2))
                      OR (?3 AND (open OR value ->> 'turnId' IS NULL)))
             ORDER BY id",
            params![chat.0, ids, is_newest],
        )?;
        Ok((turns, requests))
    }

    pub fn next_position(&self, chat: &ChatId) -> Result<u64> {
        let last: i64 = self.sql.query_row(
            "SELECT coalesce(max(position), 0) FROM items WHERE chat_id = ?1",
            [&chat.0],
            |row| row.get(0),
        )?;
        Ok(last as u64 + 1)
    }

    fn save_item(&self, item: &Item) -> Result<()> {
        self.run(
            "INSERT INTO items (id, chat_id, position, value) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET position = excluded.position, value = excluded.value",
            params![
                item.id.0,
                item.chat_id.0,
                item.position as i64,
                to_json(item)?
            ],
        )?;
        Ok(())
    }

    /// Announces the whole item, so the steps that led to it are no longer needed.
    pub fn put_item(&self, item: &Item) -> Result<()> {
        self.save_item(item)?;
        self.run("DELETE FROM events WHERE step_of = ?1", [&item.id.0])?;
        self.append(&Change::Item(item.clone()), None)
    }

    /// Saves an item whose text just grew by `text`, and announces only that part.
    pub fn put_appended(&self, item: &Item, text: &str) -> Result<()> {
        self.save_item(item)?;
        let change = Change::TextAppended(TextAppended {
            chat_id: item.chat_id.clone(),
            item_id: item.id.clone(),
            text: text.to_owned(),
        });
        self.append(&change, Some(&item.id))
    }

    pub fn request(&self, id: &RequestId) -> Result<Option<Request>> {
        self.one("SELECT value FROM requests WHERE id = ?1", [&id.0])
    }

    pub fn put_request(&self, request: &Request) -> Result<()> {
        self.run(
            "INSERT INTO requests (id, chat_id, open, value) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET open = excluded.open, value = excluded.value",
            params![
                request.id.0,
                request.chat_id.0,
                request.state == RequestState::Open,
                to_json(request)?
            ],
        )?;
        self.append(&Change::Request(request.clone()), None)
    }
}
