//! A stand-in for the models behind Claude Code, Codex, OpenCode and Pi. What it does is in the user's message:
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
    /// What the last request said beside the messages, for the same.
    pub system: Arc<Mutex<String>>,
    /// Tool calls to make for messages with this text, which Skipper wrote itself.
    pub plans: Plans,
}

type Plans = Arc<Mutex<Vec<(String, Value)>>>;

impl Model {
    pub async fn start(delay_ms: u64) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(String::new()));
        let delay = Duration::from_millis(delay_ms);
        let memory = seen.clone();
        let system = Arc::new(Mutex::new(String::new()));
        let rules = system.clone();
        let plans = Plans::default();
        let known = plans.clone();
        tokio::spawn(async move {
            let mut number = 0;
            while let Ok((stream, _)) = listener.accept().await {
                number += 1;
                let memory = (memory.clone(), rules.clone());
                tokio::spawn(answer(stream, number, delay, memory, known.clone()));
            }
        });
        Self {
            url,
            delay,
            seen,
            system,
            plans,
        }
    }
}

/// Handles one request. Errors only mean that the agent hung up.
async fn answer(
    stream: TcpStream,
    number: u32,
    delay: Duration,
    (memory, system): (Arc<Mutex<String>>, Arc<Mutex<String>>),
    plans: Plans,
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
    if first.starts_with("POST /v1/responses") {
        let request: Value = serde_json::from_slice(&body).ok()?;
        return answer_codex(stream, &request, number, delay, &memory).await;
    }
    if !first.starts_with("POST /v1/messages") || first.contains("count_tokens") {
        let missing = b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        return stream.write_all(missing).await.ok();
    }
    let request: Value = serde_json::from_slice(&body).ok()?;
    let (mut asked, results) = latest(&request);
    if request["system"]
        .to_string()
        .contains("exactly these five lines")
    {
        // It decides about a permission, and must not be able to do anything else.
        let tools = request["tools"].as_array().map_or(0, Vec::len);
        let is_clear = tools == 0 && asked.contains("From now on");
        asked = if is_clear {
            "verdict yes"
        } else {
            "verdict no"
        }
        .into();
    }
    let is_title = asked.ends_with("Reply with only the title.");
    let seen = json!({
        "speed": request["speed"],
        "model": request["model"],
        "output_config": request["output_config"],
        "messages": request["messages"],
    });
    if !is_title {
        *memory.lock().unwrap() = seen.to_string();
        *system.lock().unwrap() = request["system"].to_string();
    }
    if asked == "fail" {
        return fail(stream).await;
    }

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
    let list = match plan_file(&request) {
        Some(path) => list.replace("PLAN_FILE", &path),
        None => list.to_owned(),
    };
    let planned = {
        let plans = plans.lock().unwrap();
        let plan = plans.iter().find(|(text, _)| asked.contains(text));
        plan.map(|(_, calls)| calls.to_string())
    };
    let list = planned.unwrap_or(list);
    let calls: Vec<Value> = serde_json::from_str(&list).unwrap_or_default();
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
        let words: Vec<Value> = words(&asked)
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

fn words(asked: &str) -> Vec<String> {
    if let Some(verdict) = asked.strip_prefix("verdict ") {
        return vec![format!(
            "ACTION: same\nWHEN: lasting\nWHERE: none\nLIMIT: none\nDECIDED: {verdict}"
        )];
    }
    // An answer that repeats what happened before would be told to the next agent again.
    let asked = match asked.rsplit_once(")\n\n") {
        Some((news, message)) if news.contains("in this chat") => message,
        _ => asked,
    };
    let to = asked.strip_prefix("count ");
    match to.and_then(|to| to.parse::<u32>().ok()) {
        Some(to) => (1..=to).map(|number| format!("{number} ")).collect(),
        None => vec!["Done: ".to_owned(), asked.to_owned()],
    }
}

/// The same for Codex, which speaks to its model in another format.
async fn answer_codex(
    mut stream: BufReader<TcpStream>,
    request: &Value,
    number: u32,
    delay: Duration,
    seen: &Mutex<String>,
) -> Option<()> {
    let (mut asked, results) = latest_codex(request);
    if request.to_string().contains("exactly these five lines") {
        asked = if asked.contains("From now on") {
            "verdict yes"
        } else {
            "verdict no"
        }
        .into();
    }
    *seen.lock().unwrap() = request.to_string();
    if asked == "fail" {
        return fail(stream).await;
    }
    let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
    stream.write_all(head.as_bytes()).await.ok()?;
    let mut events = Events { stream };
    let id = format!("resp_{number}");
    events
        .send(json!({ "type": "response.created", "response": { "id": id } }))
        .await?;
    // A task's title comes first.
    let list = asked.rsplit("\n\n").next().unwrap_or_default();
    let calls: Vec<Value> = serde_json::from_str(list).unwrap_or_default();
    let item = if let Some(call) = calls.get(results) {
        let id = format!("rs_{number}");
        let thought = json!([{ "type": "summary_text", "text": "Let me see." }]);
        for event in [
            json!({ "type": "response.output_item.added", "output_index": 0,
                    "item": { "type": "reasoning", "id": id, "summary": [] } }),
            json!({ "type": "response.reasoning_summary_part.added", "item_id": id,
                    "output_index": 0, "summary_index": 0 }),
            json!({ "type": "response.reasoning_summary_text.delta", "item_id": id,
                    "output_index": 0, "summary_index": 0, "delta": "Let me see." }),
            json!({ "type": "response.output_item.done", "output_index": 0, "item": {
                    "type": "reasoning", "id": id, "summary": thought,
                    "encrypted_content": "x" } }),
        ] {
            events.send(event).await?;
        }
        let mut item = call.clone();
        item["id"] = format!("fc_{number}").into();
        item["call_id"] = format!("call_{number}").into();
        // Only Codex knows the number of a shell that it has just started.
        if let (Some(arguments), Some(shell)) = (item["arguments"].as_str(), running_shell(request))
        {
            item["arguments"] = arguments.replace("\"RUNNING\"", &shell).into();
        }
        item
    } else {
        let id = format!("msg_{number}");
        events
            .send(
                json!({ "type": "response.output_item.added", "output_index": 0, "item": {
                    "type": "message", "id": id, "role": "assistant", "content": [],
                }}),
            )
            .await?;
        let words = words(&asked);
        for word in &words {
            events
                .send(json!({ "type": "response.output_text.delta", "item_id": id,
                              "output_index": 0, "content_index": 0, "delta": word }))
                .await?;
            tokio::time::sleep(delay).await;
        }
        json!({ "type": "message", "id": id, "role": "assistant",
                "content": [{ "type": "output_text", "text": words.concat() }] })
    };
    events
        .send(json!({ "type": "response.output_item.done", "output_index": 0, "item": item }))
        .await?;
    events
        .send(
            json!({ "type": "response.completed", "response": { "id": id, "usage": {
                "input_tokens": 1000, "output_tokens": 20, "total_tokens": 1020,
                "input_tokens_details": { "cached_tokens": 0 },
                "output_tokens_details": { "reasoning_tokens": 0 },
            }}}),
        )
        .await
}

async fn fail(mut stream: BufReader<TcpStream>) -> Option<()> {
    let error = json!({ "error": { "message": "The model said no", "type": "invalid" } });
    let error = error.to_string();
    let head = "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json";
    let length = error.len();
    let text = format!("{head}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{error}");
    stream.write_all(text.as_bytes()).await.ok()
}

fn running_shell(request: &Value) -> Option<String> {
    let seen = request["input"].to_string();
    let (_, after) = seen.rsplit_once("session ID ")?;
    Some(after.chars().take_while(char::is_ascii_digit).collect())
}

fn latest_codex(request: &Value) -> (String, usize) {
    let mut asked = String::new();
    let mut results = 0;
    for item in request["input"].as_array().into_iter().flatten() {
        let kind = item["type"].as_str().unwrap_or_default();
        if kind.ends_with("_output") {
            results += 1;
        } else if item["role"] == "user" {
            for block in item["content"].as_array().into_iter().flatten() {
                // Codex adds notes of its own.
                let text = block["text"].as_str().unwrap_or_default().trim();
                if !text.is_empty() && !text.starts_with('<') && !text.starts_with("# AGENTS") {
                    asked = text.to_owned();
                    results = 0;
                }
            }
        }
    }
    (asked, results)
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

/// Where Claude Code wants the plan, which it says in one of its notes.
fn plan_file(request: &Value) -> Option<String> {
    let all = request.to_string();
    let folder = all.find("/plans/")?;
    let end = folder + all[folder..].find(".md")? + 3;
    let start = all[..folder].rfind([' ', '"', '`', '(', '\n'])? + 1;
    Some(all[start..end].to_owned())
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
            // So does Skipper while an agent plans.
            let text = text.rsplit("</system-reminder>").next().unwrap_or(text);
            let text = text.trim();
            if !text.is_empty() && !text.starts_with("<system-reminder>") {
                asked = text.to_owned();
                results = 0;
            }
        }
    }
    (asked, results)
}
