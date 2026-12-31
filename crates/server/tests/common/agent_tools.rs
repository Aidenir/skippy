//! Calls Skipper's own tools the way an agent's process does.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;
use skipper_protocol::ChatId;
use skipper_server::agent_tools::{ToolCall, ToolResult};
use skipper_server::store::Store;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

use super::{PATIENCE, TestServer};

/// The key that the chat's running agent was given.
pub fn tools_key(server: &TestServer, chat: &ChatId) -> String {
    let store = Store::open(&server.data_dir().join("skipper.db")).unwrap();
    let session = store.read(|tx| tx.live_session(chat)).unwrap().unwrap();
    let file = server.data_dir().join("agents").join(session.id);
    let json = std::fs::read(file.join("tools.json")).unwrap();
    let json: Value = serde_json::from_slice(&json).unwrap();
    let key = &json["mcpServers"]["skipper"]["env"]["SKIPPER_TOOLS_KEY"];
    key.as_str().unwrap().to_owned()
}

/// A server that has just started answers apps a moment before it answers agents, so an
/// agent's process tries again too.
async fn connect(socket: &Path) -> UnixStream {
    let deadline = Instant::now() + PATIENCE;
    loop {
        match UnixStream::connect(socket).await {
            Ok(stream) => return stream,
            Err(error) => assert!(Instant::now() < deadline, "{error}"),
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub async fn call_tool(server: &TestServer, call: &ToolCall) -> ToolResult {
    let socket = server.data_dir().join("tools.sock");
    let mut stream = connect(&socket).await;
    let line = serde_json::to_string(call).unwrap() + "\n";
    stream.write_all(line.as_bytes()).await.unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).await.unwrap();
    serde_json::from_str(&answer).unwrap()
}
