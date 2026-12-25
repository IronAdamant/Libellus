//! A stdio MCP server: newline-delimited JSON-RPC 2.0.
//!
//! Hostile input never crashes it. Invalid UTF-8, malformed or deeply nested
//! JSON, oversized lines, and batches each get a JSON-RPC error and the loop
//! carries on. Unknown methods are errors. A failed tool call sets `isError`.

use crate::groups;
use crate::json::{self, Value};
use crate::tool::Tool;
use std::io::{BufRead, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

/// Longest accepted input line, in bytes.
pub const MAX_LINE: usize = 4 * 1024 * 1024;

const PROTOCOLS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub struct Server {
    pub name: &'static str,
    pub version: &'static str,
    pub instructions: &'static str,
    pub tools: &'static [Tool],
    pub groups: &'static [&'static str],
    /// Tools that change nothing, sent with `readOnlyHint` in `tools/list`.
    pub read_only: &'static [&'static str],
    /// The project folder, used to find AGENTS.md. `None` turns groups off.
    pub project: fn() -> Option<PathBuf>,
}

enum Next {
    Eof,
    Data(Vec<u8>),
    TooLong(Option<Value>),
}

fn read_line(r: &mut impl BufRead) -> std::io::Result<Next> {
    let mut buf: Vec<u8> = Vec::new();
    let mut too_long = false;
    let mut overflow_id: Option<Value> = None;
    loop {
        let chunk = r.fill_buf()?;
        if chunk.is_empty() {
            return Ok(if buf.is_empty() && !too_long {
                Next::Eof
            } else if too_long {
                Next::TooLong(overflow_id)
            } else {
                Next::Data(buf)
            });
        }
        let (take, done) = match chunk.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (chunk.len(), false),
        };
        if !too_long {
            if buf.len() + take > MAX_LINE + 1 {
                let want = crate::mcp_id::OVERSIZED_PREFIX_BYTES
                    .saturating_sub(buf.len())
                    .min(take);
                buf.extend_from_slice(&chunk[..want]);
                overflow_id = crate::mcp_id::extract_top_level_id(&buf);
                too_long = true;
                buf.clear();
                buf.shrink_to(0);
            } else {
                buf.extend_from_slice(&chunk[..take]);
            }
        }
        r.consume(take);
        if done {
            if too_long {
                return Ok(Next::TooLong(overflow_id));
            }
            while matches!(buf.last(), Some(b'\n' | b'\r')) {
                buf.pop();
            }
            return Ok(Next::Data(buf));
        }
    }
}

const MCP_HELP: &str = "libellus-mcp: stdio MCP server for Libellus (JSON-RPC 2.0 over stdin/stdout)\n\nUSAGE\n  libellus-mcp                start the stdio MCP server\n  libellus-mcp --help | -h    show this help text and exit\n  libellus-mcp --version | -V show server version and exit\n";

/// Entry point for the `libellus-mcp` binary: handles `--help`/`-h` and
/// `--version`/`-V`, rejects unexpected arguments with exit code 2, and
/// only enters `serve` when invoked with no arguments.
pub fn run_cli(server: &Server, args: &[String]) -> i32 {
    match args {
        [] => serve(server),
        [arg] if matches!(arg.as_str(), "--help" | "-h") => write_stdout(MCP_HELP),
        [arg] if matches!(arg.as_str(), "--version" | "-V") => write_stdout(&format!(
            "{{\"name\":\"{}-mcp\",\"version\":\"{}\"}}\n",
            server.name, server.version
        )),
        [first, extra, ..] if matches!(first.as_str(), "--help" | "-h" | "--version" | "-V") => {
            eprintln!(
                "error: {}-mcp {first} takes no extra arguments, got \"{}\"",
                server.name,
                crate::fsx::clip(extra, 60)
            );
            2
        }
        [arg, ..] => {
            eprintln!(
                "error: {}-mcp takes no arguments (use --help or --version), got \"{}\"",
                server.name,
                crate::fsx::clip(arg, 60)
            );
            2
        }
    }
}

fn write_stdout(text: &str) -> i32 {
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|_| out.flush()) {
        Ok(()) => 0,
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

pub fn serve(server: &Server) -> i32 {
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    loop {
        let reply = match read_line(&mut input) {
            Ok(Next::Eof) => return 0,
            Ok(Next::TooLong(id)) => Some(rpc_error(
                &id.unwrap_or(Value::Null),
                -32600,
                &format!("line longer than {MAX_LINE} bytes"),
            )),
            Ok(Next::Data(bytes)) if bytes.iter().all(u8::is_ascii_whitespace) => None,
            Ok(Next::Data(bytes)) => handle(server, &bytes),
            Err(e) => {
                eprintln!("{}: stdin error: {e}", server.name);
                return 1;
            }
        };
        if let Some(r) = reply {
            if writeln!(out, "{r}").and_then(|_| out.flush()).is_err() {
                return 0;
            }
        }
    }
}

/// Handle one raw line. `None` means no reply (a notification).
pub fn handle(server: &Server, bytes: &[u8]) -> Option<String> {
    let text = match std::str::from_utf8(bytes) {
        Ok(t) => t,
        Err(_) => {
            return Some(rpc_error(
                &Value::Null,
                -32700,
                "parse error: input is not valid UTF-8",
            ))
        }
    };
    let msg = match json::parse(text) {
        Ok(v) => v,
        Err(e) => {
            return Some(rpc_error(
                &Value::Null,
                -32700,
                &format!("parse error: {e}"),
            ))
        }
    };
    if !matches!(msg, Value::Object(_)) {
        let why = if matches!(msg, Value::Array(_)) {
            "batches are not supported"
        } else {
            "request must be an object"
        };
        return Some(rpc_error(&Value::Null, -32600, why));
    }
    let id = msg.get("id");
    let id_ok = matches!(
        id,
        None | Some(Value::Null | Value::String(_) | Value::Number(_))
    );
    if !id_ok {
        return Some(rpc_error(
            &Value::Null,
            -32600,
            "id must be a string, number or null",
        ));
    }
    let reply_id = id.cloned().unwrap_or(Value::Null);
    match msg.get("jsonrpc").and_then(Value::as_str) {
        Some("2.0") => {}
        _ => return Some(rpc_error(&reply_id, -32600, "jsonrpc must be \"2.0\"")),
    }
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        // A response from the client (`result` or `error` with an id) is
        // never answered: replying to a reply would loop. A message with an
        // id and neither a method nor a result is a bad request.
        let response = msg.get("result").is_some() || msg.get("error").is_some();
        return if id.is_some() && !response {
            Some(rpc_error(&reply_id, -32600, "missing method"))
        } else {
            None
        };
    };
    let params = msg.get("params");
    let is_notification = id.is_none();
    let result = match method {
        "initialize" => Ok(initialize(server, params)),
        "ping" => Ok(Value::obj(vec![])),
        "tools/list" => Ok(list(server)),
        "tools/call" => call(server, params),
        m if m.starts_with("notifications/") => return None,
        m => Err((-32601, format!("method not found: {m}"))),
    };
    if is_notification {
        return None;
    }
    Some(match result {
        Ok(v) => rpc_ok(&reply_id, v),
        Err((code, m)) => rpc_error(&reply_id, code, &m),
    })
}

fn initialize(server: &Server, params: Option<&Value>) -> Value {
    let asked = params
        .and_then(|p| p.get("protocolVersion"))
        .and_then(Value::as_str);
    let version = match asked {
        Some(v) if PROTOCOLS.contains(&v) => v,
        _ => PROTOCOLS[1],
    };
    let enabled = enabled(server);
    let mut text = server.instructions.to_string();
    if let Some(n) = &enabled.notice {
        text.push_str("\n\nNOTICE: ");
        text.push_str(n);
    }
    Value::obj(vec![
        ("protocolVersion", Value::str(version)),
        (
            "capabilities",
            Value::obj(vec![(
                "tools",
                Value::obj(vec![("listChanged", Value::Bool(false))]),
            )]),
        ),
        (
            "serverInfo",
            Value::obj(vec![
                ("name", Value::str(server.name)),
                ("version", Value::str(server.version)),
            ]),
        ),
        ("instructions", Value::String(text)),
    ])
}

fn enabled(server: &Server) -> groups::Enabled {
    let project = (server.project)();
    groups::enabled(server.tools, server.name, server.groups, project.as_deref())
}

fn list(server: &Server) -> Value {
    let enabled = enabled(server);
    let tools: Vec<Value> = enabled
        .tools
        .iter()
        .map(|t| {
            let mut d = t.description.to_string();
            if let Some(n) = &enabled.notice {
                d.push_str(" NOTICE: ");
                d.push_str(n);
            }
            let mut pairs = vec![
                ("name", Value::str(t.name)),
                ("description", Value::String(d)),
                ("inputSchema", t.schema()),
            ];
            if server.read_only.contains(&t.name) {
                pairs.push((
                    "annotations",
                    Value::obj(vec![("readOnlyHint", Value::Bool(true))]),
                ));
            }
            Value::obj(pairs)
        })
        .collect();
    Value::obj(vec![("tools", Value::Array(tools))])
}

fn enabled_for(server: &Server, args: Option<&Value>) -> groups::Enabled {
    let project = match args
        .and_then(|a| a.get("project_root"))
        .and_then(Value::as_str)
    {
        Some(raw) => {
            let allow = args
                .and_then(|a| a.get("allow_home_root"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            crate::store::project_dir_with(&crate::root_ctx::RootOpts {
                project_root: Some(raw.to_string()),
                allow_home_root: allow,
            })
        }
        None => (server.project)(),
    };
    groups::enabled(server.tools, server.name, server.groups, project.as_deref())
}

const MCP_INTEGRITY_READ_TOOLS: &[&str] = &[
    "libellus_ls",
    "libellus_board",
    "libellus_ledger",
    "libellus_get",
    "libellus_capsule_inoculation",
];

fn call(server: &Server, params: Option<&Value>) -> Result<Value, (i64, String)> {
    let Some(params) = params.filter(|p| matches!(p, Value::Object(_))) else {
        return Err((-32602, "params must be an object with a tool name".into()));
    };
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Err((-32602, "params.name must be a string".into()));
    };
    let Some(tool) = server.tools.iter().find(|t| t.name == name) else {
        return Err((-32602, format!("unknown tool: {name}")));
    };
    let raw_args = params.get("arguments");
    let enabled = enabled_for(server, raw_args);
    if !enabled.tools.iter().any(|t| t.name == name) {
        return Ok(tool_result(Err(enabled.refusal(tool))));
    }
    let args = raw_args.cloned().unwrap_or(Value::Null);
    let args = crate::tool::fill_agent_default(tool, args);
    let outcome = tool.validate(&args).and_then(|a| {
        let mut res = match catch_unwind(AssertUnwindSafe(|| (tool.run)(&a))) {
            Ok(r) => r,
            Err(_) => Err("internal error: the tool panicked; nothing was reported as done".into()),
        };
        if let Ok(ref mut val) = res {
            if MCP_INTEGRITY_READ_TOOLS.contains(&tool.name) {
                if let Ok(Some(store)) = crate::store::Store::find_with(&a.root_opts()) {
                    let problems = crate::check::integrity_problems(&store);
                    crate::check::attach_integrity_warnings(val, &problems);
                }
            }
        }
        res
    });
    Ok(tool_result(outcome))
}

fn tool_result(outcome: Result<Value, String>) -> Value {
    let (text, is_error) = match outcome {
        Ok(v) => (crate::privacy_guard::fence_mcp_output(&v.to_json()), false),
        Err(e) => (crate::privacy_guard::fence_mcp_output(&e), true),
    };
    Value::obj(vec![
        (
            "content",
            Value::Array(vec![Value::obj(vec![
                ("type", Value::str("text")),
                ("text", Value::String(text)),
            ])]),
        ),
        ("isError", Value::Bool(is_error)),
    ])
}

fn rpc_ok(id: &Value, result: Value) -> String {
    Value::obj(vec![
        ("jsonrpc", Value::str("2.0")),
        ("id", id.clone()),
        ("result", result),
    ])
    .to_json()
}

fn rpc_error(id: &Value, code: i64, message: &str) -> String {
    let safe_msg = crate::privacy_guard::sanitize_markdown_fragment(message);
    Value::obj(vec![
        ("jsonrpc", Value::str("2.0")),
        ("id", id.clone()),
        (
            "error",
            Value::obj(vec![
                ("code", Value::int(code)),
                ("message", Value::String(safe_msg)),
            ]),
        ),
    ])
    .to_json()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn long_lines_are_skipped_not_buffered() {
        let mut data = vec![b'x'; MAX_LINE + 10];
        data.extend_from_slice(b"\n{}\n");
        let mut r = Cursor::new(data);
        assert!(matches!(read_line(&mut r).unwrap(), Next::TooLong(None)));
        assert!(matches!(read_line(&mut r).unwrap(), Next::Data(b) if b == b"{}"));
        assert!(matches!(read_line(&mut r).unwrap(), Next::Eof));
    }

    #[test]
    fn crlf_is_trimmed() {
        let mut r = Cursor::new(b"{}\r\n".to_vec());
        assert!(matches!(read_line(&mut r).unwrap(), Next::Data(b) if b == b"{}"));
    }
}
