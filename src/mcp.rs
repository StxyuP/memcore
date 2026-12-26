//! Minimal stdio MCP server exposing exactly 3 runtime tools (same surface as the Python v4 server).

use crate::json::{py_compact, py_pretty, value_to_j, J};
use crate::store::BrainStore;
use crate::VERSION;
use serde_json::Value;
use std::io::{BufRead, Write};
use std::path::PathBuf;

fn schema(props: Vec<(&str, J)>) -> J {
    J::obj(vec![
        ("type", J::s("object")),
        ("properties", J::Obj(props.into_iter().map(|(k, v)| (k.to_string(), v)).collect())),
    ])
}

fn prop(desc: Option<&str>) -> J {
    match desc {
        Some(d) => J::obj(vec![("type", J::s("string")), ("description", J::s(d))]),
        None => J::obj(vec![("type", J::s("string"))]),
    }
}

pub fn tools_json() -> J {
    J::Arr(vec![
        J::obj(vec![
            ("name", J::s("brain_read")),
            (
                "description",
                J::s("Read MemCore Personal Brain. Without query/slug: returns compact index of core + project cards. With slug: reads a specific Markdown card (with staleness check). With query: searches across cards with Thai-safe FTS5 trigram."),
            ),
            (
                "inputSchema",
                schema(vec![
                    ("project", prop(Some("Project name or 'core' / 'lessons'."))),
                    ("query", prop(Some("Search query (Thai or English)."))),
                    ("slug", prop(Some("Exact card slug to read."))),
                    (
                        "limit",
                        J::obj(vec![
                            ("type", J::s("integer")),
                            ("description", J::s("Max search results (default 8).")),
                        ]),
                    ),
                    (
                        "compact",
                        J::obj(vec![
                            ("type", J::s("boolean")),
                            (
                                "description",
                                J::s("Return matching snippets instead of full card content during search."),
                            ),
                        ]),
                    ),
                ]),
            ),
        ]),
        J::obj(vec![
            ("name", J::s("brain_save")),
            (
                "description",
                J::s("Upsert a verified Markdown card in MemCore Brain. Enforces admission gate: rejects worklogs/commit summaries and requires when_to_use."),
            ),
            (
                "inputSchema",
                J::obj(vec![
                    ("type", J::s("object")),
                    (
                        "required",
                        J::Arr(vec![
                            J::s("project"),
                            J::s("slug"),
                            J::s("type"),
                            J::s("content"),
                            J::s("when_to_use"),
                        ]),
                    ),
                    (
                        "properties",
                        J::obj(vec![
                            ("project", prop(Some("Target project name, 'core', or 'lessons'."))),
                            ("slug", prop(Some("Stable kebab-case topic slug (upserts if exists)."))),
                            (
                                "type",
                                J::obj(vec![
                                    ("type", J::s("string")),
                                    (
                                        "enum",
                                        J::Arr(vec![
                                            J::s("decision"),
                                            J::s("lesson"),
                                            J::s("preference"),
                                            J::s("fact"),
                                            J::s("rule"),
                                        ]),
                                    ),
                                ]),
                            ),
                            ("content", prop(Some("Concise, concrete Markdown content."))),
                            (
                                "when_to_use",
                                prop(Some("Trigger condition describing when to recall this card.")),
                            ),
                            (
                                "source_file",
                                prop(Some("Optional source file path for SHA-256 staleness tracking.")),
                            ),
                            (
                                "supersedes",
                                prop(Some("Optional existing slug (or 'project/slug') to archive when this card replaces it.")),
                            ),
                            (
                                "related",
                                J::obj(vec![
                                    ("type", J::s("array")),
                                    ("items", J::obj(vec![("type", J::s("string"))])),
                                    (
                                        "description",
                                        J::s("Optional related card refs ('slug' or 'project/slug') stored as Obsidian wikilinks."),
                                    ),
                                ]),
                            ),
                        ]),
                    ),
                ]),
            ),
        ]),
        J::obj(vec![
            ("name", J::s("brain_forget")),
            (
                "description",
                J::s("Archive a card out of active recall and record a tombstone veto so it is not re-learned."),
            ),
            (
                "inputSchema",
                J::obj(vec![
                    ("type", J::s("object")),
                    (
                        "required",
                        J::Arr(vec![J::s("project"), J::s("slug"), J::s("reason")]),
                    ),
                    (
                        "properties",
                        J::obj(vec![
                            ("project", prop(None)),
                            ("slug", prop(None)),
                            ("reason", prop(None)),
                        ]),
                    ),
                ]),
            ),
        ]),
    ])
}

fn json_int(args: &Value, key: &str, default: i64) -> i64 {
    match args.get(key) {
        None | Some(Value::Null) => default,
        Some(Value::Number(n)) => n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as i64),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(default),
        Some(Value::Bool(b)) => {
            if *b {
                1
            } else {
                0
            }
        }
        _ => default,
    }
}

fn arg_bool(args: &Value, key: &str, default: bool) -> bool {
    match args.get(key) {
        Some(Value::Bool(b)) => *b,
        _ => default,
    }
}

fn arg_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}

fn arg_str_list(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn envelope(req_id: Option<&Value>, result: J) -> J {
    J::obj(vec![
        ("jsonrpc", J::s("2.0")),
        ("id", value_to_j(req_id)),
        ("result", result),
    ])
}

fn text_result(text: String) -> J {
    J::obj(vec![(
        "content",
        J::Arr(vec![J::obj(vec![
            ("type", J::s("text")),
            ("text", J::Str(text)),
        ])]),
    )])
}

fn error_text_result(text: String) -> J {
    J::obj(vec![
        ("isError", J::Bool(true)),
        (
            "content",
            J::Arr(vec![J::obj(vec![
                ("type", J::s("text")),
                ("text", J::Str(text)),
            ])]),
        ),
    ])
}

pub fn handle_request(store: &BrainStore, msg: &Value) -> Option<J> {
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let req_id = msg.get("id");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);

    if method == "notifications/initialized" {
        return None;
    }

    if method == "initialize" {
        let pv = params
            .get("protocolVersion")
            .and_then(|v| v.as_str())
            .unwrap_or("2024-11-05");
        return Some(envelope(
            req_id,
            J::obj(vec![
                ("protocolVersion", J::s(pv)),
                ("capabilities", J::obj(vec![("tools", J::obj(vec![]))])),
                (
                    "serverInfo",
                    J::obj(vec![("name", J::s("memcore")), ("version", J::s(VERSION))]),
                ),
            ]),
        ));
    }

    if method == "ping" {
        return Some(envelope(req_id, J::obj(vec![])));
    }

    if method == "tools/list" {
        return Some(envelope(req_id, J::obj(vec![("tools", tools_json())])));
    }

    if method == "tools/call" {
        let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| Value::Object(Default::default()));
        let outcome: Result<J, String> = match name {
            "brain_read" => store.read_opts(
                arg_str(&args, "project").as_deref(),
                arg_str(&args, "query").as_deref(),
                arg_str(&args, "slug").as_deref(),
                json_int(&args, "limit", 8),
                arg_bool(&args, "compact", false),
            ),
            "brain_save" => {
                let project = arg_str(&args, "project").unwrap_or_default();
                let slug = arg_str(&args, "slug").unwrap_or_default();
                let ctype = arg_str(&args, "type").unwrap_or_default();
                let content = arg_str(&args, "content").unwrap_or_default();
                let wtu = arg_str(&args, "when_to_use").unwrap_or_default();
                let source = arg_str(&args, "source_file").unwrap_or_default();
                let supersedes = arg_str(&args, "supersedes").unwrap_or_default();
                let related = arg_str_list(&args, "related");
                store.save_with_links(
                    &project,
                    &slug,
                    &ctype,
                    &content,
                    &wtu,
                    &source,
                    &supersedes,
                    &related,
                )
            }
            "brain_forget" => {
                let project = arg_str(&args, "project").unwrap_or_default();
                let slug = arg_str(&args, "slug").unwrap_or_default();
                let reason = arg_str(&args, "reason").unwrap_or_default();
                store.forget(&project, &slug, &reason)
            }
            other => {
                return Some(envelope(
                    req_id,
                    error_text_result(format!("Unknown tool: {}", other)),
                ));
            }
        };
        return Some(match outcome {
            Ok(out) => envelope(req_id, text_result(py_pretty(&out))),
            Err(e) => envelope(req_id, error_text_result(format!("error: {}", e))),
        });
    }

    if req_id.is_none() {
        return None;
    }

    Some(J::obj(vec![
        ("jsonrpc", J::s("2.0")),
        ("id", value_to_j(req_id)),
        (
            "error",
            J::obj(vec![
                ("code", J::Int(-32601)),
                ("message", J::s(format!("Method not found: {}", method))),
            ]),
        ),
    ]))
}

pub fn serve_stdio(root: Option<PathBuf>) -> Result<(), String> {
    let store = BrainStore::new(root);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(resp) = handle_request(&store, &msg) {
            let s = py_compact(&resp);
            if writeln!(stdout, "{}", s).is_err() {
                break;
            }
            let _ = stdout.flush();
        }
    }
    Ok(())
}
