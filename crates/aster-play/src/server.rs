//! Embedded HTTP/SSE server bound to 127.0.0.1.

use crate::assets;
use crate::pipeline::{compile, run_interpreted};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_HEADER: usize = 16 * 1024;
const MAX_BODY: usize = 2 * 1024 * 1024;

struct State {
    token: String,
    clients: Mutex<Vec<mpsc::Sender<String>>>,
    started: SystemTime,
}

impl State {
    fn broadcast(&self, event: &str, data: &str) {
        let payload = format!("event: {event}\ndata: {data}\n\n");
        if let Ok(mut clients) = self.clients.lock() {
            clients.retain(|sender| sender.send(payload.clone()).is_ok());
        }
    }
}

pub struct RunningServer {
    pub addr: SocketAddr,
    pub token: String,
    shutdown: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl RunningServer {
    pub fn url(&self) -> String {
        format!("http://{}/?token={}", self.addr, self.token)
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

pub fn start(port: u16, open_browser: bool) -> std::io::Result<RunningServer> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let token = make_token();
    let state = Arc::new(State {
        token: token.clone(),
        clients: Mutex::new(Vec::new()),
        started: SystemTime::now(),
    });
    let shutdown = Arc::new(AtomicBool::new(false));
    let thread_state = Arc::clone(&state);
    let thread_shutdown = Arc::clone(&shutdown);
    let handle = thread::spawn(move || {
        while !thread_shutdown.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let state = Arc::clone(&thread_state);
                    let _ = thread::Builder::new()
                        .stack_size(8 * 1024 * 1024)
                        .spawn(move || {
                            let _ = handle_connection(stream, state);
                        });
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(40));
                }
                Err(_) => break,
            }
        }
    });
    let server = RunningServer {
        addr,
        token,
        shutdown,
        handle: Some(handle),
    };
    if open_browser {
        let url = server.url();
        eprintln!("Aster Playground: {url}");
        open_url(&url);
    }
    Ok(server)
}

fn make_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let pid = std::process::id() as u64;
    let stack = &nanos as *const u64 as u64;
    format!("{:016x}{:016x}", nanos ^ stack, pid.wrapping_mul(0x9e3779b97f4a7c15))
}

fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg(url);
        command
    };
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "start", "", url]);
        command
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let mut command = {
        let mut command = std::process::Command::new("true");
        command.arg(url);
        command
    };
    let _ = command.spawn();
}

struct Request {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn query(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

fn handle_connection(mut stream: TcpStream, state: Arc<State>) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
    let request = match read_request(&mut stream) {
        Ok(request) => request,
        Err(message) => {
            let _ = respond(&mut stream, 400, "text/plain; charset=utf-8", message.as_bytes());
            return Ok(());
        }
    };
    let authorized = request.header("x-aster-token") == Some(state.token.as_str())
        || request.query("token") == Some(state.token.as_str());
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/style.css") => respond(
            &mut stream,
            200,
            "text/css; charset=utf-8",
            assets::STYLE_CSS.as_bytes(),
        ),
        ("GET", "/app.js") => respond(
            &mut stream,
            200,
            "text/javascript; charset=utf-8",
            assets::APP_JS.as_bytes(),
        ),
        ("GET", "/favicon.svg") => respond(
            &mut stream,
            200,
            "image/svg+xml",
            assets::FAVICON_SVG.as_bytes(),
        ),
        ("GET", "/health") => respond(&mut stream, 200, "text/plain", b"ok"),
        ("GET", "/") => {
            if !authorized {
                return respond(&mut stream, 403, "text/plain", b"missing or invalid token");
            }
            respond(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                assets::INDEX_HTML.as_bytes(),
            )
        }
        ("GET", "/events") => {
            if !authorized {
                return respond(&mut stream, 403, "text/plain", b"missing or invalid token");
            }
            stream_events(stream, state)
        }
        ("POST", "/api/compile") => {
            if !authorized {
                return respond(&mut stream, 403, "text/plain", b"missing or invalid token");
            }
            let optimize = request
                .query("optimize")
                .map(|value| value == "1" || value == "true")
                .unwrap_or(true);
            let source = match String::from_utf8(request.body) {
                Ok(source) => source,
                Err(_) => return respond(&mut stream, 400, "text/plain", b"source is not UTF-8"),
            };
            if source.len() > aster_lex::MAX_SOURCE_BYTES {
                return respond(&mut stream, 413, "text/plain", b"source is too large");
            }
            let report = compile("<playground>", &source, optimize);
            state.broadcast(
                "compile",
                &format!(
                    "{{\"status\":\"{}\",\"diagnostics\":{}}}",
                    if report.ok { "ok" } else { "error" },
                    report.diagnostics.len()
                ),
            );
            respond(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                report_json(&report).as_bytes(),
            )
        }
        ("POST", "/api/format") => {
            if !authorized {
                return respond(&mut stream, 403, "text/plain", b"missing or invalid token");
            }
            let source = match String::from_utf8(request.body) {
                Ok(source) => source,
                Err(_) => return respond(&mut stream, 400, "text/plain", b"source is not UTF-8"),
            };
            match aster_tools::format_source(&source) {
                Ok(text) => respond(&mut stream, 200, "text/plain; charset=utf-8", text.as_bytes()),
                Err(err) => respond(
                    &mut stream,
                    422,
                    "text/plain; charset=utf-8",
                    err.render(&aster_lex::SourceFile::new("<format>", &source)).as_bytes(),
                ),
            }
        }
        ("POST", "/api/interpret") => {
            if !authorized {
                return respond(&mut stream, 403, "text/plain", b"missing or invalid token");
            }
            let source = match String::from_utf8(request.body) {
                Ok(source) => source,
                Err(_) => return respond(&mut stream, 400, "text/plain", b"source is not UTF-8"),
            };
            let body = match run_interpreted("<playground>", &source) {
                Ok(result) => format!(
                    "{{\"ok\":true,\"output\":{},\"return_value\":{}}}",
                    json_string(&result.output),
                    json_string(&result.return_value)
                ),
                Err(message) => format!(
                    "{{\"ok\":false,\"error\":{}}}",
                    json_string(&message)
                ),
            };
            respond(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                body.as_bytes(),
            )
        }
        _ => respond(&mut stream, 404, "text/plain", b"not found"),
    }
}

fn read_request(stream: &mut TcpStream) -> Result<Request, String> {
    let mut buffer = Vec::new();
    let mut scratch = [0u8; 4096];
    let header_end;
    loop {
        if buffer.len() > MAX_HEADER {
            return Err("request headers are too large".into());
        }
        let read = stream.read(&mut scratch).map_err(|err| err.to_string())?;
        if read == 0 {
            return Err("connection closed before request headers".into());
        }
        buffer.extend_from_slice(&scratch[..read]);
        if let Some(index) = find_header_end(&buffer) {
            header_end = index;
            break;
        }
    }
    let header_text = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = header_text.split("\r\n");
    let first = lines.next().ok_or_else(|| "missing request line".to_string())?;
    let mut parts = first.split_whitespace();
    let method = parts.next().ok_or_else(|| "missing method".to_string())?.to_string();
    let target = parts.next().ok_or_else(|| "missing target".to_string())?.to_string();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    let (path, query_text) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (target, String::new()),
    };
    let mut query = Vec::new();
    for pair in query_text.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        query.push((percent_decode(key), percent_decode(value)));
    }
    let length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    if length > MAX_BODY {
        return Err("request body is too large".into());
    }
    let mut body = buffer[header_end + 4..].to_vec();
    while body.len() < length {
        let read = stream.read(&mut scratch).map_err(|err| err.to_string())?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&scratch[..read]);
    }
    body.truncate(length);
    Ok(Request {
        method,
        path,
        query,
        headers,
        body,
    })
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(a), Some(b)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                out.push(a * 16 + b);
                index += 3;
                continue;
            }
        }
        out.push(if bytes[index] == b'+' { b' ' } else { bytes[index] });
        index += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn respond(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        _ => "Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn stream_events(mut stream: TcpStream, state: Arc<State>) -> std::io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    if let Ok(mut clients) = state.clients.lock() {
        if clients.len() >= 32 {
            return respond(&mut stream, 429, "text/plain", b"too many event clients");
        }
        clients.push(sender);
    }
    let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nX-Content-Type-Options: nosniff\r\n\r\n";
    stream.write_all(header.as_bytes())?;
    let uptime = state
        .started
        .elapsed()
        .map(|d| d.as_secs())
        .unwrap_or(0);
    stream.write_all(
        format!("event: ready\ndata: {{\"uptime\":{uptime}}}\n\n").as_bytes(),
    )?;
    stream.flush()?;
    loop {
        match receiver.recv_timeout(Duration::from_secs(15)) {
            Ok(payload) => {
                if stream.write_all(payload.as_bytes()).is_err() {
                    break;
                }
                if stream.flush().is_err() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if stream.write_all(b": ping\n\n").is_err() || stream.flush().is_err() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    Ok(())
}

fn report_json(report: &crate::pipeline::CompileReport) -> String {
    let mut out = String::from("{\"ok\":");
    out.push_str(if report.ok { "true" } else { "false" });
    out.push_str(",\"has_main\":");
    out.push_str(if report.has_main { "true" } else { "false" });
    out.push_str(",\"tokens\":[");
    for (index, token) in report.tokens.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&json_string(token));
    }
    out.push_str("],\"types\":");
    out.push_str(&json_string(&report.types));
    out.push_str(",\"ir\":");
    out.push_str(&json_string(&report.ir));
    out.push_str(",\"optimized_ir\":");
    out.push_str(&json_string(&report.optimized_ir));
    out.push_str(",\"passes\":[");
    for (index, pass) in report.passes.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"name\":{},\"blocks\":{},\"insts\":{},\"values\":{}}}",
            json_string(&pass.name),
            pass.blocks,
            pass.insts,
            pass.values
        ));
    }
    out.push_str("],\"wasm_b64\":");
    out.push_str(&json_string(&base64(&report.wasm)));
    out.push_str(&format!(",\"wasm_size\":{}", report.wasm.len()));
    out.push_str(",\"diagnostics\":[");
    for (index, diag) in report.diagnostics.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"severity\":{},\"stage\":{},\"message\":{},\"line\":{},\"column\":{},\"rendered\":{}}}",
            json_string(&diag.severity),
            json_string(&diag.stage),
            json_string(&diag.message),
            diag.line,
            diag.column,
            json_string(&diag.rendered)
        ));
    }
    out.push_str("]}");
    out
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ch if (ch as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    let mut index = 0;
    while index + 2 < bytes.len() {
        let value = ((bytes[index] as u32) << 16)
            | ((bytes[index + 1] as u32) << 8)
            | bytes[index + 2] as u32;
        out.push(TABLE[((value >> 18) & 63) as usize] as char);
        out.push(TABLE[((value >> 12) & 63) as usize] as char);
        out.push(TABLE[((value >> 6) & 63) as usize] as char);
        out.push(TABLE[(value & 63) as usize] as char);
        index += 3;
    }
    match bytes.len() - index {
        1 => {
            let value = (bytes[index] as u32) << 16;
            out.push(TABLE[((value >> 18) & 63) as usize] as char);
            out.push(TABLE[((value >> 12) & 63) as usize] as char);
            out.push_str("==");
        }
        2 => {
            let value = ((bytes[index] as u32) << 16) | ((bytes[index + 1] as u32) << 8);
            out.push(TABLE[((value >> 18) & 63) as usize] as char);
            out.push(TABLE[((value >> 12) & 63) as usize] as char);
            out.push(TABLE[((value >> 6) & 63) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn request(server: &RunningServer, method: &str, path: &str, body: &str) -> String {
        let mut stream = TcpStream::connect(server.addr).unwrap();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nx-aster-token: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            server.token,
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        let _ = stream.read_to_string(&mut response);
        response
    }

    #[test]
    fn serves_index_and_assets() {
        let server = start(0, false).unwrap();
        let index = request(&server, "GET", &format!("/?token={}", server.token), "");
        assert!(index.contains("200 OK"));
        assert!(index.contains("Aster"));
        let css = request(&server, "GET", "/style.css", "");
        assert!(css.contains("200 OK"));
        let page = request(&server, "GET", &format!("/?token={}", server.token), "");
        assert!(page.contains("app.js"));
    }

    #[test]
    fn compile_endpoint_returns_wasm() {
        let server = start(0, false).unwrap();
        let response = request(
            &server,
            "POST",
            &format!("/api/compile?token={}&optimize=1", server.token),
            "fn main() -> i32 { print(3); 0 }",
        );
        assert!(response.contains("200 OK"), "{response}");
        assert!(response.contains("\"ok\":true"), "{response}");
        assert!(response.contains("\"wasm_b64\":\""), "{response}");
        assert!(response.contains("\"passes\":["), "{response}");
    }

    #[test]
    fn compile_reports_errors_as_json() {
        let server = start(0, false).unwrap();
        let response = request(
            &server,
            "POST",
            &format!("/api/compile?token={}", server.token),
            "fn main( {",
        );
        assert!(response.contains("\"ok\":false"));
        assert!(response.contains("\"stage\":\"parse\""));
    }

    #[test]
    fn unauthorized_compile_is_rejected() {
        let server = start(0, false).unwrap();
        let mut stream = TcpStream::connect(server.addr).unwrap();
        let body = "fn main() -> i32 { 0 }";
        let request = format!(
            "POST /api/compile HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        let _ = stream.read_to_string(&mut response);
        assert!(response.contains("403"));
    }
}
