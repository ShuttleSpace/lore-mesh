use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process;

fn fail(message: &str) -> ! {
    eprintln!("OHOS_HTTP_FAIL {message}");
    process::exit(1);
}

fn parse_http_url(url: &str) -> (&str, u16, &str) {
    let rest = url
        .strip_prefix("http://")
        .unwrap_or_else(|| fail("only http:// URLs are supported"));
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (
            host,
            port.parse::<u16>()
                .unwrap_or_else(|_| fail("invalid URL port")),
        ),
        None => (authority, 80),
    };
    if host.is_empty() {
        fail("missing URL host");
    }
    (host, port, path)
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        fail("usage: ohos_http_transfer <GET|PUT> <url> [body-file] [output-file]");
    }
    let method = args[1].to_ascii_uppercase();
    if method != "GET" && method != "PUT" {
        fail("method must be GET or PUT");
    }
    let (host, port, path) = parse_http_url(&args[2]);
    let body = if method == "PUT" {
        if args.len() < 4 {
            fail("PUT requires a body file");
        }
        fs::read(&args[3]).unwrap_or_else(|_| fail("failed to read PUT body"))
    } else {
        Vec::new()
    };
    let output = if method == "GET" && args.len() >= 4 {
        Some(args[3].clone())
    } else {
        None
    };

    let mut stream = TcpStream::connect((host, port))
        .unwrap_or_else(|_| fail("failed to connect to object store endpoint"));
    let host_header = if port == 80 {
        host.to_string()
    } else {
        format!("{host}:{port}")
    };
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    if method == "PUT" {
        request.push_str("Content-Type: application/octet-stream\r\n");
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .unwrap_or_else(|_| fail("failed to write request headers"));
    if !body.is_empty() {
        stream
            .write_all(&body)
            .unwrap_or_else(|_| fail("failed to write request body"));
    }
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .unwrap_or_else(|_| fail("failed to read HTTP response"));
    let header_end = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap_or_else(|| fail("malformed HTTP response"));
    let header = String::from_utf8_lossy(&response[..header_end]);
    let status_line = header.lines().next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or_else(|| fail("missing HTTP status"));
    let response_body = &response[header_end + 4..];
    if let Some(path) = output {
        fs::write(path, response_body).unwrap_or_else(|_| fail("failed to write GET output"));
    }
    println!("OHOS_HTTP_STATUS {status}");
    if !(200..300).contains(&status) {
        process::exit(1);
    }
}
