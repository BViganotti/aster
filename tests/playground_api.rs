//! End-to-end HTTP API tests for the embedded Playground server.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

fn request(server: &aster_play::RunningServer, method: &str, path: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(server.addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nx-aster-token: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        server.token,
        body.len()
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    let status = response
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    (status, response)
}

#[test]
fn compile_format_and_interpret_endpoints() {
    let server = aster_play::start(0, false).unwrap();
    let source = "fn main() -> i32 { print(2 + 3); 0 }";
    let (status, response) = request(
        &server,
        "POST",
        &format!("/api/compile?token={}&optimize=1", server.token),
        source,
    );
    assert_eq!(status, 200);
    assert!(response.contains("\"ok\":true"));
    assert!(response.contains("\"wasm_b64\":\""));
    assert!(response.contains("\"passes\":["));
    assert!(response.contains("\"ir\":\""));
    assert!(response.contains("\"types\":\""));

    let (status, response) = request(
        &server,
        "POST",
        &format!("/api/format?token={}", server.token),
        "fn main()->i32{1+2}",
    );
    assert_eq!(status, 200);
    assert!(response.contains("fn main() -> i32"));

    let (status, response) = request(
        &server,
        "POST",
        &format!("/api/interpret?token={}", server.token),
        source,
    );
    assert_eq!(status, 200);
    assert!(response.contains("\"ok\":true"));
    assert!(response.contains("5\\n"));
}

#[test]
fn sse_endpoint_sends_ready_event() {
    let server = aster_play::start(0, false).unwrap();
    let mut stream = TcpStream::connect(server.addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let request = format!(
        "GET /events?token={} HTTP/1.1\r\nHost: localhost\r\nConnection: keep-alive\r\n\r\n",
        server.token
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut text = String::new();
    for _ in 0..4 {
        let mut buffer = [0u8; 4096];
        let read = stream.read(&mut buffer).unwrap();
        if read == 0 {
            break;
        }
        text.push_str(&String::from_utf8_lossy(&buffer[..read]));
        if text.contains("event: ready") {
            break;
        }
    }
    assert!(text.contains("text/event-stream"), "{text}");
    assert!(text.contains("event: ready"), "{text}");
    assert!(text.contains("data: {"), "{text}");
}

#[test]
fn unauthorized_and_missing_routes_are_rejected() {
    let server = aster_play::start(0, false).unwrap();
    let mut stream = TcpStream::connect(server.addr).unwrap();
    stream
        .write_all(b"GET /?token=wrong HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    assert!(response.contains("403"), "{response}");
    let mut stream = TcpStream::connect(server.addr).unwrap();
    stream
        .write_all(b"GET /api/nope HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    assert!(response.contains("404"), "{response}");
}
