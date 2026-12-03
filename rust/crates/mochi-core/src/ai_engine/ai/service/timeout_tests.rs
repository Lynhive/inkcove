use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::sync::{atomic::AtomicBool, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::ai::{AiCompletionRequest, AiMessage, AiProvider, AiService};

use super::transport;

const SERVER_DEADLINE: Duration = Duration::from_secs(5);

fn spawn_server(
    framing: String,
    connection: &'static str,
    respond: impl FnOnce(&mut TcpStream) + Send + 'static,
) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let deadline = Instant::now() + SERVER_DEADLINE;
        let (mut socket, _) = loop {
            match listener.accept() {
                Ok(accepted) => break accepted,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    assert!(
                        Instant::now() < deadline,
                        "client never connected to SSE fixture"
                    );
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("accept failed: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        read_request(&socket).expect("read local HTTP request");

        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n{framing}\r\nConnection: {connection}\r\n\r\n"
        )
        .unwrap();
        socket.flush().unwrap();
        respond(&mut socket);
    });

    (format!("http://{address}/v1"), server)
}

fn read_request(socket: &TcpStream) -> io::Result<()> {
    let mut reader = BufReader::new(socket.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "request line was not sent",
        ));
    }

    let mut content_length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "request headers were not terminated",
            ));
        }
        if line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse::<usize>().ok();
            }
        }
    }

    let length = content_length.ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "request has no Content-Length")
    })?;
    let mut body = vec![0; length];
    reader.read_exact(&mut body)
}

fn send_bytes(socket: &mut TcpStream, bytes: &[u8]) -> bool {
    socket.write_all(bytes).is_ok() && socket.flush().is_ok()
}

fn send_delayed_frames(socket: &mut TcpStream, frames: &[Vec<u8>], delay: Duration) {
    for (index, frame) in frames.iter().enumerate() {
        if !send_bytes(socket, frame) {
            return;
        }
        if index + 1 < frames.len() {
            thread::sleep(delay);
        }
    }
}

fn send_chunk(socket: &mut TcpStream, bytes: &[u8]) -> bool {
    write!(socket, "{:x}\r\n", bytes.len()).is_ok()
        && socket.write_all(bytes).is_ok()
        && socket.write_all(b"\r\n").is_ok()
        && socket.flush().is_ok()
}

fn openai_frame(value: Value) -> Vec<u8> {
    format!("data: {value}\n\n").into_bytes()
}

fn anthropic_frame(value: Value) -> Vec<u8> {
    format!(
        "event: {}\ndata: {}\n\n",
        value["type"].as_str().unwrap(),
        value
    )
    .into_bytes()
}

fn stream_frames(frames: &[Vec<u8>]) -> Vec<u8> {
    frames.iter().flatten().copied().collect()
}

fn service(base_url: String, protocol: &str) -> AiService {
    AiService::new(AiProvider {
        base_url,
        api_key: "fixture-key".into(),
        model: "fixture-model".into(),
        stream: true,
        protocol: protocol.into(),
        ..Default::default()
    })
}

fn set_test_timeouts(service: &mut AiService, global: Option<Duration>, idle: Duration) {
    let config = ureq::Agent::config_builder()
        .proxy(None)
        .timeout_global(global)
        .http_status_as_error(false)
        .build();
    service.agent = transport::agent(config, idle);
}

fn request() -> AiCompletionRequest {
    AiCompletionRequest {
        messages: vec![AiMessage::new("user", "timeout fixture")],
        ..Default::default()
    }
}

#[test]
fn normal_openai_stream_can_outlive_a_short_agent_global_timeout() {
    let frames = vec![
        openai_frame(json!({"choices":[{"delta":{"reasoning_content":"thinking"}}]})),
        openai_frame(
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_fixture","function":{"name":"lookup","arguments":"{\"query\":"}}]}}]}),
        ),
        openai_frame(
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\""}}]}}]}),
        ),
        openai_frame(
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"fixture\"}"}}]}}]}),
        ),
        openai_frame(json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]})),
        b"data: [DONE]\n\n".to_vec(),
    ];
    let body_len = stream_frames(&frames).len();
    let (base_url, server) = spawn_server(
        format!("Content-Length: {body_len}"),
        "close",
        move |socket| send_delayed_frames(socket, &frames, Duration::from_millis(75)),
    );

    let short_global = Duration::from_millis(260);
    let mut service = service(base_url, "openai-completions");
    set_test_timeouts(&mut service, Some(short_global), Duration::from_millis(350));
    let started = Instant::now();
    let result = service.stream_complete(&request(), |_| {});
    let elapsed = started.elapsed();
    server.join().unwrap();

    let response = result.expect("normal SSE should not inherit the agent's short total timeout");
    assert!(
        elapsed > short_global,
        "fixture stream ({elapsed:?}) must exceed the short global budget"
    );
    assert_eq!(response.reasoning.as_deref(), Some("thinking"));
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(
        response.tool_calls[0].function.arguments,
        r#"{"query":"fixture"}"#
    );
}

#[test]
fn stalled_openai_stream_read_returns_timeout() {
    let first = openai_frame(json!({"choices":[{"delta":{"content":"partial"}}]}));
    let body = stream_frames(&[
        first.clone(),
        openai_frame(json!({"choices":[{"delta":{},"finish_reason":"stop"}]})),
        b"data: [DONE]\n\n".to_vec(),
    ]);
    let first_len = first.len();
    let (release_tx, release_rx) = mpsc::channel();
    let (base_url, server) = spawn_server(
        format!("Content-Length: {}", body.len()),
        "close",
        move |socket| {
            assert!(send_bytes(socket, &body[..first_len]));
            let _ = release_rx.recv_timeout(Duration::from_secs(2));
        },
    );

    let mut service = service(base_url, "openai-completions");
    set_test_timeouts(
        &mut service,
        Some(Duration::from_secs(2)),
        Duration::from_millis(140),
    );
    let result = service.stream_complete(&request(), |_| {});
    let _ = release_tx.send(());
    server.join().unwrap();

    assert_eq!(result.unwrap_err().code, "TIMEOUT");
}

#[test]
fn anthropic_stream_idle_timeout_returns_timeout() {
    let first = anthropic_frame(json!({
        "type":"message_start",
        "message":{"usage":{"input_tokens":1,"output_tokens":0}}
    }));
    let body = stream_frames(&[
        first.clone(),
        anthropic_frame(json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}})),
        anthropic_frame(json!({"type":"message_stop"})),
    ]);
    let first_len = first.len();
    let (release_tx, release_rx) = mpsc::channel();
    let (base_url, server) = spawn_server(
        format!("Content-Length: {}", body.len()),
        "close",
        move |socket| {
            assert!(send_bytes(socket, &body[..first_len]));
            let _ = release_rx.recv_timeout(Duration::from_secs(2));
        },
    );

    let mut service = service(base_url, "anthropic-messages");
    set_test_timeouts(
        &mut service,
        Some(Duration::from_secs(2)),
        Duration::from_millis(140),
    );
    let result = service.stream_complete(&request(), |_| {});
    let _ = release_tx.send(());
    server.join().unwrap();

    assert_eq!(result.unwrap_err().code, "TIMEOUT");
}

#[test]
fn explicit_stream_deadline_still_applies_while_openai_chunks_arrive() {
    let mut frames = (0..8)
        .map(|_| openai_frame(json!({"choices":[{"delta":{"content":"x"}}]})))
        .collect::<Vec<_>>();
    frames.push(openai_frame(
        json!({"choices":[{"delta":{},"finish_reason":"stop"}]}),
    ));
    frames.push(b"data: [DONE]\n\n".to_vec());
    let body_len = stream_frames(&frames).len();
    let (base_url, server) = spawn_server(
        format!("Content-Length: {body_len}"),
        "close",
        move |socket| send_delayed_frames(socket, &frames, Duration::from_millis(65)),
    );

    let deadline = Duration::from_millis(290);
    let mut service = AiService::with_cancel_timeout(
        AiProvider {
            base_url,
            model: "fixture-model".into(),
            stream: true,
            ..Default::default()
        },
        Arc::new(AtomicBool::new(false)),
        deadline,
    );
    set_test_timeouts(&mut service, Some(deadline), Duration::from_millis(170));
    let result = service.stream_complete(&request(), |_| {});
    server.join().unwrap();

    assert_eq!(result.unwrap_err().code, "TIMEOUT");
}

#[test]
fn explicit_nonstream_deadline_bounds_a_stalled_response_body() {
    let body = br#"{"choices":[{"message":{"role":"assistant","content":"reply"},"finish_reason":"stop"}]}"#.to_vec();
    let split = body.len() / 2;
    let (release_tx, release_rx) = mpsc::channel();
    let (base_url, server) = spawn_server(
        format!("Content-Length: {}", body.len()),
        "close",
        move |socket| {
            assert!(send_bytes(socket, &body[..split]));
            let _ = release_rx.recv_timeout(Duration::from_secs(2));
        },
    );

    let deadline = Duration::from_millis(280);
    let mut service = AiService::with_cancel_timeout(
        AiProvider {
            base_url,
            ..Default::default()
        },
        Arc::new(AtomicBool::new(false)),
        deadline,
    );
    set_test_timeouts(&mut service, Some(deadline), Duration::from_secs(2));
    let result = service.complete_once(&request());
    let _ = release_tx.send(());
    server.join().unwrap();

    assert_eq!(result.unwrap_err().code, "TIMEOUT");
}

#[test]
fn done_marker_finishes_a_chunked_stream_while_the_socket_stays_open() {
    let frames = vec![
        openai_frame(json!({"choices":[{"delta":{"content":"complete"}}]})),
        openai_frame(json!({"choices":[{"delta":{},"finish_reason":"stop"}]})),
        b"data: [DONE]\n\n".to_vec(),
    ];
    let (base_url, server) = spawn_server(
        "Transfer-Encoding: chunked".into(),
        "keep-alive",
        move |socket| {
            for frame in &frames {
                if !send_chunk(socket, frame) {
                    return;
                }
            }
            // A chunked body remains open until the zero-length chunk arrives.
            thread::sleep(Duration::from_millis(650));
            let _ = send_bytes(socket, b"0\r\n\r\n");
        },
    );

    let mut service = service(base_url, "openai-completions");
    set_test_timeouts(
        &mut service,
        Some(Duration::from_secs(2)),
        Duration::from_secs(1),
    );
    let started = Instant::now();
    let result = service.stream_complete(&request(), |_| {});
    let elapsed = started.elapsed();
    server.join().unwrap();

    let response = result.expect("[DONE] should complete before the chunked body is closed");
    assert!(
        elapsed < Duration::from_millis(350),
        "stream waited for socket close: {elapsed:?}"
    );
    assert_eq!(response.content, "complete");
}

#[test]
fn stream_body_timeout_classifies_ureq_and_io_timeouts_and_honors_cancel() {
    let service = AiService::new(AiProvider::default());

    for reason in [ureq::Timeout::Global, ureq::Timeout::RecvBody] {
        let wrapped = ureq::Error::Timeout(reason).into_io();
        assert_eq!(service.stream_body_error("SSE", wrapped).code, "TIMEOUT");
    }
    assert_eq!(
        service
            .stream_body_error(
                "SSE",
                io::Error::new(io::ErrorKind::TimedOut, "read timed out"),
            )
            .code,
        "TIMEOUT"
    );
    assert_eq!(
        service
            .stream_body_error(
                "SSE",
                io::Error::new(io::ErrorKind::BrokenPipe, "connection reset"),
            )
            .code,
        "NETWORK_ERROR"
    );

    service.cancel();
    assert_eq!(
        service
            .stream_body_error(
                "SSE",
                io::Error::new(io::ErrorKind::TimedOut, "read timed out"),
            )
            .code,
        "CANCELLED"
    );
}

#[test]
fn malformed_json_is_not_misclassified_as_a_timeout() {
    let body = b"{invalid json}";
    let (base_url, server) = spawn_server(
        format!("Content-Length: {}", body.len()),
        "close",
        move |socket| {
            assert!(send_bytes(socket, body));
        },
    );
    let mut service = service(base_url, "openai-completions");
    set_test_timeouts(
        &mut service,
        Some(Duration::from_secs(2)),
        Duration::from_secs(2),
    );
    let result = service.complete_once(&request());
    server.join().unwrap();
    assert_eq!(result.unwrap_err().code, "API_ERROR");
}
