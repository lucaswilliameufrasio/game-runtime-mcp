use futures_util::{SinkExt, StreamExt};
use rmcp::{
    ServiceExt,
    model::{CallToolRequestParams, ReadResourceRequestParams},
    transport::TokioChildProcess,
};
use serde_json::{Value, json};
use std::{fs, net::TcpListener, path::PathBuf, time::Duration};
use tokio::{
    net::TcpStream,
    process::Command,
    time::{sleep, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use uuid::Uuid;

const TOKEN_A: &str = "A_mock_token_with_32_plus_characters";
const TOKEN_B: &str = "B_mock_token_with_32_plus_characters";
type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("runtime-tests-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn project(&self, id: &str, access: &str) -> PathBuf {
        let root = self.0.join(id);
        fs::create_dir(&root).unwrap();
        let config = root.join("game-runtime.toml");
        fs::write(
            &config,
            format!(
                r#"
development = true
project_id = "{id}"
engine = "mock"
token_env = "TOKEN_{id}"
access = "{access}"
origins = ["http://127.0.0.1:5173"]
capabilities = ["state", "input", "logs", "screenshot"]
max_instances = 2
"#
            ),
        )
        .unwrap();
        config
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn recv(socket: &mut Socket) -> Value {
    let message = timeout(Duration::from_secs(15), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

async fn register(
    url: &str,
    project: &str,
    id: &str,
    token: &str,
    version: u16,
) -> (Socket, Value) {
    register_with_origin(url, project, id, token, version, None).await
}

async fn register_with_origin(
    url: &str,
    project: &str,
    id: &str,
    token: &str,
    version: u16,
    origin: Option<&str>,
) -> (Socket, Value) {
    let mut request = url.into_client_request().unwrap();
    if let Some(origin) = origin {
        request
            .headers_mut()
            .insert("origin", origin.parse().unwrap());
    }
    let (mut socket, _) = connect_async(request).await.unwrap();
    socket.send(Message::text(json!({
        "type": "register", "version": version, "token": token, "runtime_id": id,
        "project_id": project, "engine": "mock", "build_id": "test-build", "role": "test_player",
        "capabilities": ["state", "input", "screenshot"]
    }).to_string())).await.unwrap();
    let response = recv(&mut socket).await;
    (socket, response)
}

async fn reply(socket: &mut Socket, request: &Value, x: i32) {
    socket
        .send(Message::text(
            json!({
                "type": "response", "id": request["id"], "response": {
                    "status": "ok", "data": { "kind": "state", "value": {
                        "frame": 3, "timestamp_ms": 42, "fields": { "x": x }
                    } }
                }
            })
            .to_string(),
        ))
        .await
        .unwrap();
}

fn params(tool: &'static str, arguments: Value) -> CallToolRequestParams {
    CallToolRequestParams::new(tool).with_arguments(arguments.as_object().unwrap().clone())
}

async fn ready(url: &str) {
    timeout(Duration::from_secs(5), async {
        loop {
            if let Ok((mut socket, _)) = connect_async(url).await {
                socket.close(None).await.unwrap();
                break;
            }
            sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stdio_schemas_authentication_isolation_cancellation_and_recovery() {
    let fixture = Fixture::new();
    let config_a = fixture.project("a", "read_write");
    let config_b = fixture.project("b", "read_only");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let mut child = Command::new(env!("CARGO_BIN_EXE_game-runtime-mcp"));
    child
        .args(["serve", "--bind", &address.to_string(), "--config"])
        .arg(config_a)
        .arg("--config")
        .arg(config_b)
        .env("TOKEN_a", TOKEN_A)
        .env("TOKEN_b", TOKEN_B);
    let client = ().serve(TokioChildProcess::new(child).unwrap()).await.unwrap();
    let tools = client.list_all_tools().await.unwrap();
    assert!(tools.len() >= 20);
    for tool in &tools {
        assert_eq!(tool.input_schema["type"], "object", "{}", tool.name);
        assert_eq!(
            tool.output_schema.as_ref().unwrap()["type"],
            "object",
            "{}",
            tool.name
        );
    }
    let screenshot = tools
        .iter()
        .find(|tool| tool.name == "game_capture_screenshot")
        .unwrap();
    assert!(screenshot.input_schema["properties"]["max_width"].is_object());
    assert!(screenshot.output_schema.as_ref().unwrap()["properties"]["artifact"].is_object());

    let url = format!("ws://{address}/runtime");
    ready(&url).await;

    for (name, value) in [("origin", "http://example.test"), ("host", "example.test")] {
        let mut request = url.as_str().into_client_request().unwrap();
        request.headers_mut().insert(name, value.parse().unwrap());
        let error = connect_async(request).await.unwrap_err();
        assert!(error.to_string().contains("403"));
    }
    let (_, denied) = register(&url, "b", "test-a", TOKEN_A, 1).await;
    assert_eq!(denied["error"]["code"], "unauthorized");
    let (_, version) = register(&url, "a", "test-a", TOKEN_A, 2).await;
    assert_eq!(version["error"]["code"], "incompatible_version");
    let (mut a, accepted_a) = register(&url, "a", "test-a", TOKEN_A, 1).await;
    let (mut b, accepted_b) = register(&url, "b", "test-b", TOKEN_B, 1).await;
    assert_eq!(
        accepted_a["capabilities"],
        json!(["state", "screenshot", "input"])
    );
    assert_eq!(accepted_b["capabilities"], json!(["state", "screenshot"]));
    let (_, duplicate) = register(&url, "a", "test-a", TOKEN_A, 1).await;
    assert_eq!(duplicate["error"]["code"], "busy");

    let instances = client
        .call_tool(params("game_list_instances", json!({})))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(instances).unwrap()["structuredContent"]["instances"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let resource = client
        .read_resource(ReadResourceRequestParams::new("game://runtimes"))
        .await
        .unwrap();
    assert!(serde_json::to_string(&resource).unwrap().contains("test-b"));

    let invalid = client
        .call_tool(params(
            "game_send_input",
            json!({
                "runtime_id": "test-b", "steps": [{ "action": "right", "frames": 1 }]
            }),
        ))
        .await
        .unwrap_err();
    assert!(format!("{invalid:?}").contains("unsupported_capability"));

    let a_call = client.call_tool(params("game_get_state", json!({"runtime_id": "test-a"})));
    let b_call = client.call_tool(params("game_get_state", json!({"runtime_id": "test-b"})));
    let responder = async {
        let (a_request, b_request) = tokio::join!(recv(&mut a), recv(&mut b));
        assert_ne!(a_request["id"], b_request["id"]);
        reply(&mut b, &b_request, 20).await;
        reply(&mut a, &a_request, 10).await;
    };
    let (a_result, b_result, _) = tokio::join!(a_call, b_call, responder);
    assert_eq!(
        serde_json::to_value(a_result.unwrap()).unwrap()["structuredContent"]["fields"]["x"],
        10
    );
    assert_eq!(
        serde_json::to_value(b_result.unwrap()).unwrap()["structuredContent"]["fields"]["x"],
        20
    );

    let job_client = client.peer().clone();
    let task = tokio::spawn(async move {
        job_client
            .call_tool(params(
                "game_send_input",
                json!({
                    "runtime_id": "test-a", "steps": [{ "action": "right", "frames": 120 }]
                }),
            ))
            .await
    });
    let in_flight = recv(&mut a).await;
    assert_eq!(in_flight["command"]["operation"], "input");
    task.abort();
    let cancelled = recv(&mut a).await;
    assert_eq!(cancelled["type"], "cancel");
    assert_eq!(cancelled["id"], in_flight["id"]);
    let _ = a.next().await;
    let (_a, registered) = register(&url, "a", "test-a", TOKEN_A, 1).await;
    assert_eq!(registered["type"], "registered");

    let unknown_path = client
        .read_resource(ReadResourceRequestParams::new("game://reports/a/.."))
        .await
        .unwrap_err();
    assert!(format!("{unknown_path:?}").contains("invalid_argument"));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn http_cli_and_origin_gate() {
    let fixture = Fixture::new();
    let config = fixture.project("a", "read_only");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let mut server = Command::new(env!("CARGO_BIN_EXE_game-runtime-mcp"));
    let _server = server
        .args([
            "serve",
            "--http",
            "--bind",
            &address.to_string(),
            "--config",
        ])
        .arg(config)
        .env("TOKEN_a", TOKEN_A)
        .env("GAME_RUNTIME_MCP_HTTP_TOKEN", TOKEN_B)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let url = format!("ws://{address}/runtime");
    ready(&url).await;
    let (_socket, registered) = register(&url, "a", "via-http", TOKEN_A, 1).await;
    assert_eq!(registered["type"], "registered");
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let endpoint = format!("http://{address}/mcp");
    assert_eq!(http.post(&endpoint).send().await.unwrap().status(), 401);
    assert_eq!(
        http.post(&endpoint)
            .bearer_auth(TOKEN_B)
            .header("origin", "http://127.0.0.1:5173")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let result = Command::new(env!("CARGO_BIN_EXE_game-runtime-mcp"))
        .args(["list", "--addr", &address.to_string()])
        .env("GAME_RUNTIME_MCP_HTTP_TOKEN", TOKEN_B)
        .output()
        .await
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap()["instances"][0]["runtime_id"],
        "via-http"
    );
}

#[tokio::test]
async fn browser_pairing_is_single_use_and_reconnect_is_bound_to_identity() {
    const ORIGIN: &str = "http://127.0.0.1:5173";
    let fixture = Fixture::new();
    let config = fixture.project("a", "read_only");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let mut child = Command::new(env!("CARGO_BIN_EXE_game-runtime-mcp"));
    child
        .args(["serve", "--bind", &address.to_string(), "--config"])
        .arg(config)
        .env("TOKEN_a", TOKEN_A);
    let client = ().serve(TokioChildProcess::new(child).unwrap()).await.unwrap();
    let url = format!("ws://{address}/runtime");
    ready(&url).await;
    let issue = |origin: &str| {
        params(
            "game_create_browser_pairing",
            json!({"project_id":"a", "origin":origin}),
        )
    };
    assert!(
        client
            .call_tool(issue("http://localhost:5173"))
            .await
            .is_err()
    );
    let pairing = client.call_tool(issue(ORIGIN)).await.unwrap();
    let data = serde_json::to_value(pairing).unwrap();
    let code = data["structuredContent"]["code"].as_str().unwrap();
    assert!(code.starts_with("grmp_"));
    let (_, static_denied) =
        register_with_origin(&url, "a", "browser-a", TOKEN_A, 1, Some(ORIGIN)).await;
    assert_eq!(static_denied["error"]["code"], "unauthorized");
    let (_, native_denied) = register(&url, "a", "browser-a", code, 1).await;
    assert_eq!(native_denied["error"]["code"], "unauthorized");
    let (mut browser, registered) =
        register_with_origin(&url, "a", "browser-a", code, 1, Some(ORIGIN)).await;
    let session = registered["reconnect_token"].as_str().unwrap();
    assert!(session.starts_with("grms_"));
    assert_eq!(registered["capabilities"], json!(["state", "screenshot"]));
    let (_, reused) = register_with_origin(&url, "a", "browser-b", code, 1, Some(ORIGIN)).await;
    assert_eq!(reused["error"]["code"], "unauthorized");
    let (_, mismatch) =
        register_with_origin(&url, "a", "browser-b", session, 1, Some(ORIGIN)).await;
    assert_eq!(mismatch["error"]["code"], "unauthorized");
    browser.close(None).await.unwrap();
    timeout(Duration::from_secs(3), async {
        loop {
            let result = client
                .call_tool(params(
                    "game_get_runtime_info",
                    json!({"runtime_id":"browser-a"}),
                ))
                .await;
            if result.is_err() {
                break;
            }
            sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    let (_, reconnected) =
        register_with_origin(&url, "a", "browser-a", session, 1, Some(ORIGIN)).await;
    assert_eq!(reconnected["type"], "registered");
    assert!(reconnected.get("reconnect_token").is_none());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn missed_deadline_cancels_and_disconnects_a_heartbeat_live_adapter() {
    let fixture = Fixture::new();
    let config = fixture.project("a", "read_write");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let mut child = Command::new(env!("CARGO_BIN_EXE_game-runtime-mcp"));
    child
        .args(["serve", "--bind", &address.to_string(), "--config"])
        .arg(config)
        .env("TOKEN_a", TOKEN_A);
    let client = ().serve(TokioChildProcess::new(child).unwrap()).await.unwrap();
    let url = format!("ws://{address}/runtime");
    ready(&url).await;
    let (mut socket, registered) = register(&url, "a", "stalled", TOKEN_A, 1).await;
    assert_eq!(registered["type"], "registered");
    let peer = client.peer().clone();
    let input = tokio::spawn(async move {
        peer.call_tool(params(
            "game_send_input",
            json!({
                "runtime_id": "stalled", "steps": [{ "action": "right", "frames": 120 }]
            }),
        ))
        .await
    });
    let request = recv(&mut socket).await;
    assert_eq!(request["type"], "request");
    let busy = client
        .call_tool(params("game_get_state", json!({"runtime_id": "stalled"})))
        .await
        .unwrap_err();
    assert!(format!("{busy:?}").contains("busy"));
    let cancellation = timeout(Duration::from_secs(14), async {
        loop {
            tokio::select! {
                frame = socket.next() => {
                    let frame = frame.unwrap().unwrap();
                    break serde_json::from_str::<Value>(frame.to_text().unwrap()).unwrap();
                }
                _ = sleep(Duration::from_secs(2)) => {
                    socket.send(Message::text(r#"{"type":"heartbeat"}"#)).await.unwrap();
                }
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(cancellation["type"], "cancel");
    assert_eq!(cancellation["id"], request["id"]);
    let error = input.await.unwrap().unwrap_err();
    assert!(format!("{error:?}").contains("timeout"));
    assert!(socket.next().await.unwrap().unwrap().is_close());
    let (_socket, replacement) = register(&url, "a", "stalled", TOKEN_A, 1).await;
    assert_eq!(replacement["type"], "registered");
    client.cancel().await.unwrap();
}

#[test]
fn doctor_rejects_traversal_and_symlink() {
    let fixture = Fixture::new();
    let config = fixture.project("a", "read_only");
    let original = fs::read_to_string(&config).unwrap();
    let check = |extra: &str| {
        fs::write(&config, format!("{original}\n{extra}")).unwrap();
        std::process::Command::new(env!("CARGO_BIN_EXE_game-runtime-mcp"))
            .args(["doctor", "--config"])
            .arg(&config)
            .env("TOKEN_a", TOKEN_A)
            .output()
            .unwrap()
    };
    assert!(!check("artifacts = '../escape'").status.success());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&fixture.0, config.parent().unwrap().join("linked")).unwrap();
        assert!(!check("artifacts = 'linked'").status.success());
    }
    assert!(check("artifacts = 'safe'").status.success());
}
