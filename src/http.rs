//! A small web server for this computer: the page, and the same answers as the command line.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

pub struct Reply(pub u16, pub &'static str, pub Vec<u8>);

impl Reply {
    pub fn health() -> Self {
        let body = concat!(
            r#"{"ok":true,"app":""#, env!("CARGO_PKG_NAME"),
            r#"","version":""#, env!("CARGO_PKG_VERSION"), r#""}"#,
        );
        Self(200, "application/json", body.into())
    }
}

/// Serves until stopped. `handle` gets the method, the path and the body.
pub fn serve(addr: &str, handle: impl Fn(&str, &str, &[u8]) -> Reply + Send + Sync + 'static) -> std::io::Result<()> {
    let l = TcpListener::bind(addr)?;
    eprintln!("open http://{}", l.local_addr()?);
    let handle = std::sync::Arc::new(handle);
    for s in l.incoming().flatten() {
        let h = handle.clone();
        std::thread::spawn(move || one(s, &*h));
    }
    Ok(())
}

fn one(s: TcpStream, handle: &dyn Fn(&str, &str, &[u8]) -> Reply) -> Option<()> {
    s.set_read_timeout(Some(Duration::from_secs(20))).ok()?;
    let mut r = BufReader::new(&s);
    let mut head = String::new();
    // Headers end at an empty line; 64 KB is more than any browser sends.
    let mut lines = (&mut r).take(65536);
    while lines.read_line(&mut head).ok()? > 2 {}
    let mut first = head.lines().next()?.split(' ');
    let (method, path) = (first.next()?, first.next()?);
    let find = |k: &str| head.lines().find_map(|l| l.split_once(':').filter(|x| x.0.eq_ignore_ascii_case(k)).map(|x| x.1.trim()));
    let len = find("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    // Another website open in the browser may not use this server.
    let foreign = find("origin").is_some_and(|o| o.split("://").nth(1) != find("host"));
    let Reply(code, kind, body) = if foreign {
        Reply(403, "text/plain", b"not from another site".to_vec())
    } else if len > 1 << 30 {
        Reply(413, "text/plain", b"too large".to_vec())
    } else {
        let mut body = Vec::new();
        r.take(len as u64).read_to_end(&mut body).ok()?;
        handle(method, path, &body)
    };
    let mut o = format!("HTTP/1.1 {code} -\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n", body.len()).into_bytes();
    o.extend(body);
    (&s).write_all(&o).ok()
}
