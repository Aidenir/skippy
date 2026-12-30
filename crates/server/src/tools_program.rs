//! `skipper-server tools`: what an agent starts to reach Skipper's tools. It speaks the
//! Model Context Protocol with the agent, and passes each call on to the server.
//!
//! It outlives the server just like its agent does. A call that gets no answer is made
//! again with the same id, so a new server finishes it and never does it twice.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::agent_tools::{KEY_VARIABLE, ToolCall, ToolResult, definitions};

/// How long a server may be gone, for example while it is updated.
const PATIENCE: Duration = Duration::from_secs(10 * 60);
const PAUSE: Duration = Duration::from_millis(250);

pub fn run(socket: &Path, is_quick: bool) -> Result<()> {
    let key = std::env::var(KEY_VARIABLE).context("the key is missing")?;
    for line in std::io::stdin().lock().lines() {
        let Ok(message) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        let (Some(id), Some(method)) = (message.get("id"), message["method"].as_str()) else {
            continue;
        };
        let id = id.clone();
        let parameters = &message["params"];
        match method {
            "initialize" => reply(&id, &welcome(parameters)),
            "ping" => reply(&id, &json!({})),
            "tools/list" => reply(&id, &json!({ "tools": definitions(is_quick) })),
            "tools/call" => {
                let call = ToolCall {
                    key: key.clone(),
                    id: uuid::Uuid::new_v4().to_string(),
                    tool: parameters["name"].as_str().unwrap_or_default().to_owned(),
                    arguments: parameters["arguments"].clone(),
                };
                let socket = socket.to_owned();
                // One call must not hold up the next.
                std::thread::spawn(move || {
                    let result = ask(&socket, &call);
                    reply(
                        &id,
                        &json!({
                            "content": [{ "type": "text", "text": result.text }],
                            "isError": result.is_error,
                        }),
                    );
                });
            }
            _ => {
                let error = json!({ "code": -32601, "message": "unknown method" });
                write(&json!({ "jsonrpc": "2.0", "id": id, "error": error }));
            }
        }
    }
    Ok(())
}

fn welcome(parameters: &Value) -> Value {
    json!({
        // What is used here is the same in every version so far.
        "protocolVersion": parameters["protocolVersion"].as_str().unwrap_or("2025-06-18"),
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "skipper", "version": env!("CARGO_PKG_VERSION") },
    })
}

fn reply(id: &Value, result: &Value) {
    write(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
}

fn write(message: &Value) {
    let mut out = std::io::stdout().lock();
    // Without an agent there is nobody to tell.
    let _ = writeln!(out, "{message}");
    let _ = out.flush();
}

fn ask(socket: &Path, call: &ToolCall) -> ToolResult {
    let mut last_seen = Instant::now();
    loop {
        match try_once(socket, call, &mut last_seen) {
            Ok(result) => return result,
            Err(_) if last_seen.elapsed() < PATIENCE => std::thread::sleep(PAUSE),
            Err(error) => {
                return ToolResult {
                    text: format!("Skipper's server does not answer: {error:#}"),
                    is_error: true,
                };
            }
        }
    }
}

fn try_once(socket: &Path, call: &ToolCall, last_seen: &mut Instant) -> Result<ToolResult> {
    let mut stream = UnixStream::connect(socket)?;
    *last_seen = Instant::now();
    writeln!(stream, "{}", serde_json::to_string(call)?)?;
    let mut line = String::new();
    let read = BufReader::new(&stream).read_line(&mut line);
    // It was there until now.
    *last_seen = Instant::now();
    read?;
    Ok(serde_json::from_str(&line)?)
}
