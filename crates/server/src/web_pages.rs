//! Finds the web pages that run in chats and terminals, such as a site in development, so
//! that the user can open them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{Change, ChatId, Terminal, TerminalState, WebPage, WebPageId};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinSet;
use tracing::error;

use crate::paths::DataDir;
use crate::ports::{Port, ports_of};
use crate::runner::Server;
use crate::store::{Tx, new_id, to_json};

/// How long to wait before looking again, when something happens and when nothing does.
const SOON: Duration = Duration::from_secs(5);
const LATER: Duration = Duration::from_secs(20);
const ANSWER_TIME: Duration = Duration::from_secs(3);
/// A site can need a while before it shows its first page.
const TRIES: u32 = 12;
const MAX_HEAD: u64 = 16 * 1024;

/// Something whose processes can offer pages.
struct Source {
    folder: PathBuf,
    started_in: StartedIn,
}

enum StartedIn {
    Chat(ChatId),
    Terminal(Box<Terminal>),
}

impl Source {
    fn key(&self) -> String {
        self.folder.to_string_lossy().into_owned()
    }
}

impl Tx<'_> {
    pub fn web_pages(&self) -> Result<Vec<WebPage>> {
        self.many("SELECT value FROM web_pages ORDER BY id", [])
    }

    fn sources(&self, dir: &DataDir) -> Result<Vec<Source>> {
        let mut sessions = self
            .sql
            .prepare_cached("SELECT id, chat_id FROM sessions WHERE live")?;
        let sources = sessions.query_map([], |row| {
            Ok(Source {
                folder: dir.agent(&row.get::<_, String>(0)?),
                started_in: StartedIn::Chat(ChatId(row.get(1)?)),
            })
        })?;
        let mut sources: Vec<Source> = sources.collect::<Result<_, _>>()?;
        let terminals = self.terminals()?.into_iter();
        let running = terminals.filter(|terminal| terminal.state == TerminalState::Running);
        sources.extend(running.map(|terminal| Source {
            folder: dir.terminal(&terminal.id),
            started_in: StartedIn::Terminal(Box::new(terminal)),
        }));
        Ok(sources)
    }

    fn open_pages(&self) -> Result<Vec<(String, WebPage)>> {
        let mut pages = self
            .sql
            .prepare_cached("SELECT source, value FROM web_pages")?;
        let rows = pages.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.map(|row| {
            let (source, json): (String, String) = row?;
            Ok((source, serde_json::from_str(&json)?))
        })
        .collect()
    }

    fn save_page(&self, source: &str, page: &WebPage) -> Result<()> {
        self.run(
            "INSERT INTO web_pages (id, source, port, value) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET value = excluded.value",
            params![page.id.0, source, page.port, to_json(page)?],
        )?;
        self.append(&Change::WebPage(page.clone()), None)
    }

    fn close_page(&self, page: &WebPage) -> Result<()> {
        self.run("DELETE FROM web_pages WHERE id = ?1", [&page.id.0])?;
        let gone = WebPage {
            open: false,
            ..page.clone()
        };
        self.append(&Change::WebPage(gone), None)
    }
}

/// Keeps the list of web pages right for as long as the server runs.
pub async fn look_after_web_pages(server: Arc<Server>) {
    let mut changes = server.store.watch();
    let mut tries = HashMap::new();
    loop {
        changes.mark_unchanged();
        if let Err(error) = look_once(&server, &mut tries).await {
            error!("web pages: {error:#}");
        }
        tokio::time::sleep(SOON).await;
        let _ = tokio::time::timeout(LATER - SOON, changes.changed()).await;
    }
}

/// How often each port was asked for a page without getting one.
type Tries = HashMap<(String, u16), u32>;

async fn look_once(server: &Server, tries: &mut Tries) -> Result<()> {
    let (sources, open) = server
        .store
        .read(|tx| Ok((tx.sources(&server.dir)?, tx.open_pages()?)))?;
    if sources.is_empty() && open.is_empty() {
        tries.clear();
        return Ok(());
    }
    let folders: Vec<PathBuf> = sources.iter().map(|source| source.folder.clone()).collect();
    let ports: BTreeMap<usize, BTreeSet<Port>> = tokio::task::spawn_blocking(move || {
        let folders: Vec<&Path> = folders.iter().map(PathBuf::as_path).collect();
        ports_of(&folders)
    })
    .await?;
    let mut found: HashMap<(String, u16), (Port, &Source)> = HashMap::new();
    for (index, ports) in ports {
        let source = &sources[index];
        for port in ports {
            found.insert((source.key(), port.number), (port, source));
        }
    }
    tries.retain(|key, _| found.contains_key(key));

    // What is left in `found` after this is new.
    let mut gone = Vec::new();
    let mut moved = Vec::new();
    for (source, mut page) in open {
        match found.remove(&(source.clone(), page.port)) {
            None => gone.push(page),
            Some((port, _)) if port.only_local != page.only_local => {
                page.only_local = port.only_local;
                moved.push((source, page));
            }
            Some(_) => {}
        }
    }
    let mut asked = JoinSet::new();
    for key in found.keys() {
        if tries.get(key).is_none_or(|tries| *tries < TRIES) {
            let key = key.clone();
            asked.spawn(async move {
                let answer = ask(key.1).await;
                (key, answer)
            });
        }
    }
    let mut new = Vec::new();
    while let Some(answer) = asked.join_next().await {
        let (key, answer) = answer?;
        match answer {
            Answer::Page => new.push(key),
            Answer::Other => {
                tries.insert(key, TRIES);
            }
            Answer::NotYet => *tries.entry(key).or_default() += 1,
        }
    }
    if gone.is_empty() && moved.is_empty() && new.is_empty() {
        return Ok(());
    }
    server.store.write(|tx| {
        for page in &gone {
            tx.close_page(page)?;
        }
        for (source, page) in &moved {
            tx.save_page(source, page)?;
        }
        for key in &new {
            let (port, source) = &found[key];
            let (project_id, task_id, chat_id, terminal_id) = match &source.started_in {
                StartedIn::Chat(id) => {
                    let Some(chat) = tx.chat(id)? else {
                        continue;
                    };
                    (chat.project_id, chat.task_id, Some(chat.id), None)
                }
                StartedIn::Terminal(terminal) => (
                    terminal.project_id.clone(),
                    terminal.task_id.clone(),
                    None,
                    Some(terminal.id.clone()),
                ),
            };
            let page = WebPage {
                id: WebPageId(new_id()),
                project_id,
                task_id,
                chat_id,
                terminal_id,
                port: port.number,
                only_local: port.only_local,
                open: true,
            };
            tx.save_page(&key.0, &page)?;
        }
        Ok(())
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Page,
    /// Something else listens there.
    Other,
    /// Nothing useful so far.
    NotYet,
}

async fn ask(port: u16) -> Answer {
    // Some tools only listen on one of the two.
    let addresses = [
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
    ];
    for address in addresses {
        let head = tokio::time::timeout(ANSWER_TIME, head_from(address)).await;
        if let Ok(Ok(head)) = head {
            return judge(&head);
        }
    }
    Answer::NotYet
}

async fn head_from(address: SocketAddr) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(address).await?;
    let request = format!(
        "GET / HTTP/1.1\r\nHost: localhost:{}\r\nAccept: text/html\r\nConnection: close\r\n\r\n",
        address.port()
    );
    stream.write_all(request.as_bytes()).await?;
    let mut head = Vec::new();
    let mut part = [0; 2048];
    let mut stream = stream.take(MAX_HEAD);
    loop {
        let count = stream.read(&mut part).await?;
        head.extend_from_slice(&part[..count]);
        if count == 0 || head.windows(4).any(|four| four == b"\r\n\r\n") {
            return Ok(String::from_utf8_lossy(&head).into_owned());
        }
    }
}

fn judge(head: &str) -> Answer {
    if head.is_empty() {
        return Answer::NotYet;
    }
    let mut lines = head.split("\r\n").take_while(|line| !line.is_empty());
    let mut first = lines.next().unwrap_or_default().split(' ');
    if !first.next().is_some_and(|name| name.starts_with("HTTP/1.")) {
        return Answer::Other;
    }
    let is_html = lines.filter_map(|line| line.split_once(':')).any(|header| {
        header.0.eq_ignore_ascii_case("content-type")
            && header
                .1
                .trim()
                .to_ascii_lowercase()
                .starts_with("text/html")
    });
    match first.next().and_then(|status| status.parse().ok()) {
        Some(200..=299) if is_html => Answer::Page,
        Some(200..=299) => Answer::Other,
        // To a page for signing in, for example.
        Some(301 | 302 | 303 | 307 | 308) => Answer::Page,
        _ => Answer::NotYet,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_something_to_look_at_is_a_page() {
        let html = "HTTP/1.1 200 OK\r\ncontent-type: Text/HTML; charset=utf-8\r\n\r\n<p>";
        assert_eq!(judge(html), Answer::Page);
        let moved = "HTTP/1.1 307 Temporary Redirect\r\nLocation: /login\r\n\r\n";
        assert_eq!(judge(moved), Answer::Page);
        let data = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\ntext/html";
        assert_eq!(judge(data), Answer::Other);
        assert_eq!(judge("SSH-2.0-OpenSSH_9.9\r\n"), Answer::Other);
        let starting = "HTTP/1.1 503 Wait\r\nContent-Type: text/html\r\n\r\n";
        assert_eq!(judge(starting), Answer::NotYet);
        assert_eq!(judge(""), Answer::NotYet);
    }
}
