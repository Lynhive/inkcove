use super::*;
use mochi_core::ai::session::{AiProject, AiSessionIndex, AiSessionMeta, AiSessionService};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

fn receive_json_request(socket: &mut TcpStream) -> serde_json::Value {
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut bytes = Vec::new();
    loop {
        let mut chunk = [0_u8; 4096];
        let size = socket.read(&mut chunk).unwrap();
        assert!(
            size > 0,
            "model connection closed before the request body arrived"
        );
        bytes.extend_from_slice(&chunk[..size]);
        assert!(
            bytes.len() < 1024 * 1024,
            "model request exceeded the test limit"
        );
        let Some(headers_end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let headers = String::from_utf8_lossy(&bytes[..headers_end]);
        let content_length = headers
            .lines()
            .find_map(|line| {
                line.split_once(':')
                    .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            })
            .expect("mock model request must have a content length");
        if bytes.len() >= headers_end + 4 + content_length {
            return serde_json::from_slice(
                &bytes[headers_end + 4..headers_end + 4 + content_length],
            )
            .unwrap();
        }
    }
}

fn respond_with_done(socket: &mut TcpStream) {
    let response = serde_json::json!({
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": "prompt path verified"},
            "finish_reason": "stop"
        }]
    })
    .to_string();
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        response.len(),
        response
    )
    .unwrap();
    socket.flush().unwrap();
}

fn accept_with_deadline(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match listener.accept() {
            Ok((socket, _)) => return socket,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "model request timed out");
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("mock model listener failed: {error}"),
        }
    }
}

fn host_for(root: &std::path::Path, session_id: &str) -> Arc<AppHost> {
    let snapshot = Arc::new(Mutex::new(HostSnapshot {
        session_id: Some(session_id.to_owned()),
        ..Default::default()
    }));
    Arc::new(AppHost::new(
        root,
        snapshot,
        Arc::new(AiPermissionService::new(root)),
        || {},
    ))
}

fn start_prompt_run(
    root: &std::path::Path,
    address: std::net::SocketAddr,
    settings: Arc<SettingsService>,
    session_id: &str,
    with_image: bool,
) -> RunHandle {
    let mut user = AiMessage::new("user", "check the active system prompt");
    if with_image {
        user.images = vec!["data:image/png;base64,YQ==".into()];
    }
    spawn_run(
        root,
        AiProvider {
            base_url: format!("http://{address}/v1"),
            model: "folder-prompt-test".into(),
            stream: false,
            protocol: "openai-completions".into(),
            ..Default::default()
        },
        vec![user],
        host_for(root, session_id),
        settings,
        Arc::new(MetadataIndexService::new(root)),
        Arc::new(GitService::new(root)),
        || {},
    )
}

fn wait_for_done(handle: &RunHandle) {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut done = false;
    while Instant::now() < deadline {
        match handle.rx.recv_timeout(Duration::from_millis(100)) {
            Ok(RunEvent::Done { content, .. }) => {
                assert_eq!(content, "prompt path verified");
                done = true;
            }
            Ok(RunEvent::Failed(error)) => panic!("model request failed: {error}"),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                assert!(done, "runtime ended without a final event");
                return;
            }
            _ => {}
        }
    }
    panic!("runtime did not finish before the deadline");
}

fn system_prompt(body: &serde_json::Value) -> &str {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "system")
        .and_then(|message| message["content"].as_str())
        .expect("model request must contain a system message")
}

#[test]
fn spawn_run_uses_global_and_session_folder_prompts_for_agent_and_attachment_requests() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for _ in 0..3 {
            let mut socket = accept_with_deadline(&listener);
            requests.push(receive_json_request(&mut socket));
            respond_with_done(&mut socket);
        }
        requests
    });

    let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
    settings.set(GLOBAL_SYSTEM_PROMPT_KEY, "global-prompt-sentinel");
    settings.set("app.ai.mode", "qa");
    settings.flush().unwrap();

    let sessions = AiSessionService::new(&root);
    let mut index = AiSessionIndex::default();
    index.projects = vec![
        AiProject {
            id: "folder-a".into(),
            name: "Folder A".into(),
            system_prompt: "folder-a-prompt-sentinel".into(),
            ..Default::default()
        },
        AiProject {
            id: "folder-b".into(),
            name: "Folder B".into(),
            system_prompt: "folder-b-prompt-sentinel".into(),
            ..Default::default()
        },
    ];
    index.sessions = vec![
        AiSessionMeta {
            id: "session-a".into(),
            project_id: Some("folder-a".into()),
            ..Default::default()
        },
        AiSessionMeta {
            id: "session-unassigned".into(),
            project_id: None,
            ..Default::default()
        },
    ];
    sessions.save_index(&index).unwrap();

    // The first request captures session-a's folder prompt before this move.
    let first = start_prompt_run(&root, address, Arc::clone(&settings), "session-a", false);
    index.sessions[0].project_id = Some("folder-b".into());
    sessions.save_index(&index).unwrap();
    wait_for_done(&first);
    drop(first);

    // Exercise the direct completion branch used when the turn contains an image.
    let second = start_prompt_run(&root, address, Arc::clone(&settings), "session-a", true);
    wait_for_done(&second);
    drop(second);

    let third = start_prompt_run(
        &root,
        address,
        Arc::clone(&settings),
        "session-unassigned",
        false,
    );
    wait_for_done(&third);
    drop(third);

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    let first_prompt = system_prompt(&requests[0]);
    assert!(first_prompt.contains("global-prompt-sentinel"));
    assert!(first_prompt.contains("folder-a-prompt-sentinel"));
    assert!(!first_prompt.contains("folder-b-prompt-sentinel"));

    let second_prompt = system_prompt(&requests[1]);
    assert!(second_prompt.contains("global-prompt-sentinel"));
    assert!(second_prompt.contains("folder-b-prompt-sentinel"));
    assert!(!second_prompt.contains("folder-a-prompt-sentinel"));
    assert!(requests[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|message| {
            message["role"] == "user" && message["content"].to_string().contains("image_url")
        }));

    let unassigned_prompt = system_prompt(&requests[2]);
    assert!(unassigned_prompt.contains("global-prompt-sentinel"));
    assert!(!unassigned_prompt.contains("folder-a-prompt-sentinel"));
    assert!(!unassigned_prompt.contains("folder-b-prompt-sentinel"));

    drop(settings);
}
