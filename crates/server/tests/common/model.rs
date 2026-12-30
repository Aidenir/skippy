//! A stand-in for the model behind Claude Code. What it does is in the user's message:
//! a JSON list of tool calls to make one by one, `count <n>`, or anything else.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

pub struct Model {
    pub url: String,
    pub delay: Duration,
    /// The texts of the last request, for checks on what the model got to see.
    pub seen: Arc<Mutex<String>>,
}

impl Model {
    pub async fn start(delay_ms: u64) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(String::new()));
        let delay = Duration::from_millis(delay_ms);
        let memory = seen.clone();
        tokio::spawn(async move {
            let mut number = 0;
            while let Ok((stream, _)) = listener.accept().await {
                number += 1;
                tokio::spawn(answer(stream, number, delay, memory.clone()));
            }
        });
        Self { url, delay, seen }
    }
}

/// Handles one request. Errors only mean that Claude Code hung up.
async fn answer(
    stream: TcpStream,
    number: u32,
    delay: Duration,
    seen: Arc<Mutex<String>>,
) -> Option<()> {
    let mut stream = BufReader::new(stream);
    let mut first = String::new();
    stream.read_line(&mut first).await.ok()?;
    let mut length = 0;
    loop {
        let mut header = String::new();
        stream.read_line(&mut header).await.ok()?;
        let header = header.trim().to_lowercase();
        if header.is_empty() {
            break;
        }
        if let Some(value) = header.strip_prefix("content-length:") {
            length = value.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.ok()?;
    if !first.starts_with("POST /v1/messages") || first.contains("count_tokens") {
        let missing = b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        return stream.write_all(missing).await.ok();
    }
    let request: Value = serde_json::from_slice(&body).ok()?;
    let (asked, results) = latest(&request);
    *seen.lock().unwrap() = request["messages"].to_string();

    let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
    stream.write_all(head.as_bytes()).await.ok()?;
    let mut events = Events { stream };
    events
        .send(json!({ "type": "message_start", "message": {
            "id": format!("msg_{number}"), "type": "message", "role": "assistant",
            "model": request["model"], "content": [], "stop_reason": null, "stop_sequence": null,
            "usage": { "input_tokens": 1000, "output_tokens": 1 },
        }}))
        .await?;
    // A task's title comes first.
    let list = asked.rsplit("\n\n").next().unwrap_or_default();
    let calls: Vec<Value> = serde_json::from_str(list).unwrap_or_default();
    let stop = if let Some(call) = calls.get(results) {
        events
            .block(
                0,
                json!({ "type": "thinking", "thinking": "", "signature": "" }),
                &[
                    json!({ "type": "thinking_delta", "thinking": "Let me see." }),
                    json!({ "type": "signature_delta", "signature": "abc" }),
                ],
                delay,
            )
            .await?;
        let input = call["input"].to_string();
        let id = format!("toolu_{number}");
        events
            .block(
                1,
                json!({ "type": "tool_use", "id": id, "name": call["name"], "input": {} }),
                &[json!({ "type": "input_json_delta", "partial_json": input })],
                delay,
            )
            .await?;
        "tool_use"
    } else {
        let words = match asked.strip_prefix("count ") {
            Some(to) => (1..=to.parse::<u32>().ok()?)
                .map(|number| format!("{number} "))
                .collect(),
            None => vec!["Done: ".to_owned(), asked],
        };
        let words: Vec<Value> = words
            .into_iter()
            .map(|word| json!({ "type": "text_delta", "text": word }))
            .collect();
        events
            .block(0, json!({ "type": "text", "text": "" }), &words, delay)
            .await?;
        "end_turn"
    };
    events
        .send(json!({
            "type": "message_delta",
            "delta": { "stop_reason": stop, "stop_sequence": null },
            "usage": { "output_tokens": 20 },
        }))
        .await?;
    events.send(json!({ "type": "message_stop" })).await
}

struct Events {
    stream: BufReader<TcpStream>,
}

impl Events {
    async fn send(&mut self, event: Value) -> Option<()> {
        let text = format!("event: {}\ndata: {event}\n\n", event["type"].as_str()?);
        self.stream.write_all(text.as_bytes()).await.ok()
    }

    async fn block(
        &mut self,
        index: u32,
        start: Value,
        deltas: &[Value],
        delay: Duration,
    ) -> Option<()> {
        self.send(json!({ "type": "content_block_start", "index": index, "content_block": start }))
            .await?;
        for delta in deltas {
            self.send(json!({ "type": "content_block_delta", "index": index, "delta": delta }))
                .await?;
            tokio::time::sleep(delay).await;
        }
        self.send(json!({ "type": "content_block_stop", "index": index }))
            .await
    }
}

/// The last thing the user said, and how many tool results came after it.
fn latest(request: &Value) -> (String, usize) {
    let mut asked = String::new();
    let mut results = 0;
    for message in request["messages"].as_array().into_iter().flatten() {
        if message["role"] != "user" {
            continue;
        }
        let texts: Vec<&str> = match &message["content"] {
            Value::String(text) => vec![text],
            Value::Array(blocks) => {
                results += blocks
                    .iter()
                    .filter(|block| block["type"] == "tool_result")
                    .count();
                blocks
                    .iter()
                    .filter_map(|block| block["text"].as_str())
                    .collect()
            }
            _ => Vec::new(),
        };
        for text in texts {
            // Claude Code adds notes of its own.
            let text = text.trim();
            if !text.is_empty() && !text.starts_with("<system-reminder>") {
                asked = text.to_owned();
                results = 0;
            }
        }
    }
    (asked, results)
}
