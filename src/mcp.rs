//! An MCP server on standard input and output: one JSON message a line.

use crate::json::{Json, quote};
use std::io::{BufRead, Write};

pub enum Content {
    Text(String),
    Png(Vec<u8>),
}

/// Answers messages until the input ends. `tools` is the JSON list of tools; `call` runs one.
pub fn serve(name: &str, about: &str, tools: &str, mut call: impl FnMut(&str, &Json) -> Result<Vec<Content>, String>) {
    let (input, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    for line in input.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(a) = answer(name, about, tools, &mut call, &line)
            && writeln!(out, "{a}").and_then(|_| out.flush()).is_err()
        {
            break;
        }
    }
}

/// The answer to one message; none for a notification.
pub fn answer(name: &str, about: &str, tools: &str, call: &mut impl FnMut(&str, &Json) -> Result<Vec<Content>, String>, line: &str) -> Option<String> {
    let Some(m) = Json::parse(line.trim_start_matches('\u{FEFF}').trim()) else {
        return Some(r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"not valid JSON"}}"#.into());
    };
    let id = m.get("id");
    let Some(method) = m.get("method").str() else {
        // An answer to something never asked, or nonsense.
        return (*id == Json::Null).then(|| r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"no method"}}"#.into());
    };
    if *id == Json::Null {
        return None;
    }
    let args = m.get("params");
    let result = match method {
        "initialize" => {
            let v = args.get("protocolVersion").str().unwrap_or("2025-06-18");
            format!(
                r#"{{"protocolVersion":{},"capabilities":{{"tools":{{}}}},"serverInfo":{{"name":"{name}","version":"{}"}},"instructions":{}}}"#,
                quote(v),
                env!("CARGO_PKG_VERSION"),
                quote(about)
            )
        }
        "ping" => "{}".into(),
        "tools/list" => format!(r#"{{"tools":{tools}}}"#),
        "tools/call" => {
            let (list, bad) = match call(args.get("name").str().unwrap_or(""), args.get("arguments")) {
                Ok(l) => (l, false),
                Err(e) => (vec![Content::Text(e)], true),
            };
            let list: Vec<_> = list
                .iter()
                .map(|c| match c {
                    Content::Text(t) => format!(r#"{{"type":"text","text":{}}}"#, quote(t)),
                    Content::Png(b) => format!(r#"{{"type":"image","mimeType":"image/png","data":"{}"}}"#, base64(b)),
                })
                .collect();
            format!(r#"{{"content":[{}],"isError":{bad}}}"#, list.join(","))
        }
        _ => return Some(format!(r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":-32601,"message":{}}}}}"#, quote(&format!("no method {method}")))),
    };
    Some(format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#))
}

pub fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let v = (c[0] as usize) << 16 | (*c.get(1).unwrap_or(&0) as usize) << 8 | *c.get(2).unwrap_or(&0) as usize;
        for i in 0..4 {
            o.push(if i > c.len() { '=' } else { A[v >> (18 - 6 * i) & 63] as char });
        }
    }
    o
}
