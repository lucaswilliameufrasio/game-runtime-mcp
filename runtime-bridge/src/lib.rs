use axum::{
    Router,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response as HttpResponse},
    routing::get,
};
use runtime_core::{Pending, RegisteredRuntime, Registry};
use runtime_protocol::{
    AdapterMessage, BridgeMessage, Capability, ConnectionState, ErrorCode, MAX_MESSAGE,
    MAX_REQUEST, Response, RuntimeError, RuntimeInfo, VERSION, unix_ms,
};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    sync::Semaphore,
    time::{Instant, sleep_until, timeout},
};
use uuid::Uuid;

const HEARTBEAT_LIMIT: Duration = Duration::from_secs(12);
const SEND_LIMIT: Duration = Duration::from_secs(2);

#[derive(Clone)]
struct Bridge {
    registry: Registry,
    addr: SocketAddr,
    sockets: Arc<Semaphore>,
}

pub fn router(registry: Registry, addr: SocketAddr) -> Router {
    Router::new()
        .route("/runtime", get(upgrade))
        .with_state(Bridge {
            registry,
            addr,
            sockets: Arc::new(Semaphore::new(64)),
        })
}

pub fn allowed_host(headers: &HeaderMap, addr: SocketAddr) -> bool {
    let mut hosts = headers.get_all(header::HOST).iter();
    let Some(host) = hosts.next().and_then(|value| value.to_str().ok()) else {
        return false;
    };
    hosts.next().is_none()
        && (host == addr.to_string() || host == format!("localhost:{}", addr.port()))
}

async fn upgrade(
    State(bridge): State<Bridge>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> HttpResponse {
    if !allowed_host(&headers, bridge.addr) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let origin = if let Some(value) = origins.next() {
        let Some(origin) = value.to_str().ok().filter(|origin| {
            bridge
                .registry
                .projects()
                .any(|project| project.origins.contains(*origin))
        }) else {
            return StatusCode::FORBIDDEN.into_response();
        };
        Some(origin.to_owned())
    } else {
        None
    };
    if origins.next().is_some() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(permit) = bridge.sockets.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    ws.max_frame_size(MAX_MESSAGE)
        .max_message_size(MAX_MESSAGE)
        .write_buffer_size(0)
        .max_write_buffer_size(MAX_MESSAGE * 2)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            serve(socket, bridge.registry, origin).await;
        })
}

async fn register(
    socket: &mut WebSocket,
    registry: &Registry,
    origin: Option<&str>,
) -> Result<(RegisteredRuntime, Option<String>), RuntimeError> {
    let Some(Ok(Message::Text(text))) = socket.recv().await else {
        return Err(RuntimeError::new(
            ErrorCode::Protocol,
            "registration must be a text frame",
        ));
    };
    if text.len() > MAX_REQUEST {
        return Err(RuntimeError::new(
            ErrorCode::InvalidArgument,
            "registration is too large",
        ));
    }
    let Ok(AdapterMessage::Register {
        version,
        token,
        runtime_id,
        project_id,
        engine,
        build_id,
        role,
        capabilities,
    }) = serde_json::from_str(&text)
    else {
        return Err(RuntimeError::new(
            ErrorCode::Protocol,
            "invalid registration",
        ));
    };
    if version != VERSION {
        return Err(RuntimeError::new(
            ErrorCode::IncompatibleVersion,
            "bridge requires protocol version 1",
        ));
    }
    if capabilities.len() > 32 {
        return Err(RuntimeError::new(
            ErrorCode::InvalidArgument,
            "too many capabilities",
        ));
    }
    let info = RuntimeInfo {
        runtime_id,
        project_id,
        engine,
        build_id,
        role,
        capabilities,
        connection_state: ConnectionState::Connected,
        connection_id: Uuid::new_v4().to_string(),
        connected_at_ms: unix_ms(),
    };
    if let Some(origin) = origin {
        return registry.register_browser(info, origin, &token);
    }
    if !registry
        .project(&info.project_id)
        .is_ok_and(|project| project.authenticates(&token))
    {
        return Err(RuntimeError::new(
            ErrorCode::Unauthorized,
            "runtime authentication denied",
        ));
    }
    registry
        .register(info)
        .map(|registration| (registration, None))
}

async fn send(socket: &mut WebSocket, value: &BridgeMessage) -> bool {
    let Ok(json) = serde_json::to_string(value) else {
        return false;
    };
    matches!(
        timeout(SEND_LIMIT, socket.send(Message::Text(json.into()))).await,
        Ok(Ok(()))
    )
}

struct Registration<'a> {
    registry: &'a Registry,
    id: &'a str,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.registry.unregister(self.id);
    }
}

struct Traffic {
    expires: Instant,
    window: Instant,
    count: u32,
}

impl Traffic {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            expires: now + HEARTBEAT_LIMIT,
            window: now,
            count: 0,
        }
    }

    fn receive(
        &mut self,
        frame: Option<Result<Message, axum::Error>>,
        limit: usize,
    ) -> Result<Option<AdapterMessage>, ()> {
        let now = Instant::now();
        if now.duration_since(self.window) >= Duration::from_secs(1) {
            self.window = now;
            self.count = 0;
        }
        self.count += 1;
        if self.count > 128 {
            return Err(());
        }
        match frame {
            Some(Ok(Message::Text(text))) if text.len() <= limit => {
                match serde_json::from_str(&text).map_err(|_| ())? {
                    AdapterMessage::Heartbeat => {
                        self.expires = now + HEARTBEAT_LIMIT;
                        Ok(None)
                    }
                    message => Ok(Some(message)),
                }
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => Ok(None),
            _ => Err(()),
        }
    }
}

async fn serve(mut socket: WebSocket, registry: Registry, origin: Option<String>) {
    let ((info, mut requests), reconnect_token) = match timeout(
        Duration::from_secs(3),
        register(&mut socket, &registry, origin.as_deref()),
    )
    .await
    {
        Ok(Ok(registered)) => registered,
        Ok(Err(error)) => {
            send(&mut socket, &BridgeMessage::Error { error }).await;
            return;
        }
        Err(_) => return,
    };
    let registration = Registration {
        registry: &registry,
        id: &info.runtime_id,
    };
    if !send(
        &mut socket,
        &BridgeMessage::Registered {
            version: VERSION,
            runtime_id: info.runtime_id.clone(),
            capabilities: info.capabilities,
            reconnect_token,
        },
    )
    .await
    {
        return;
    }
    tracing::debug!(runtime_id = %info.runtime_id, project_id = %info.project_id, "runtime connected");
    let mut traffic = Traffic::new();
    loop {
        tokio::select! {
            request = requests.recv() => {
                let Some(request) = request else {
                    break;
                };
                if !dispatch(&mut socket, request, &mut traffic).await {
                    break;
                }
            }
            frame = socket.recv() => {
                if !matches!(traffic.receive(frame, MAX_REQUEST), Ok(None)) {
                    break;
                }
            }
            _ = sleep_until(traffic.expires) => break,
        }
    }
    drop(registration);
    let _ = timeout(SEND_LIMIT, socket.send(Message::Close(None))).await;
    tracing::debug!(runtime_id = %info.runtime_id, "runtime disconnected");
}

async fn dispatch(socket: &mut WebSocket, request: Pending, traffic: &mut Traffic) -> bool {
    let Pending {
        command,
        deadline,
        mut reply,
    } = request;
    if reply.is_closed() || deadline <= Instant::now() {
        return true;
    }
    let id = Uuid::new_v4().to_string();
    let capability = command.capability();
    let limit = if capability == Capability::Screenshot {
        MAX_MESSAGE
    } else {
        MAX_REQUEST * 4
    };
    let timeout_ms = deadline
        .saturating_duration_since(Instant::now())
        .as_millis() as u64;
    if !send(
        socket,
        &BridgeMessage::Request {
            id: id.clone(),
            timeout_ms,
            command,
        },
    )
    .await
    {
        return false;
    }
    let (result, keep_connection) = loop {
        tokio::select! {
            _ = reply.closed() => {
                send(socket, &BridgeMessage::Cancel { id }).await;
                return false;
            }
            _ = sleep_until(deadline) => {
                send(socket, &BridgeMessage::Cancel { id }).await;
                break (Err(RuntimeError::new(ErrorCode::Timeout, "adapter deadline elapsed")), false);
            }
            _ = sleep_until(traffic.expires) => {
                break (Err(RuntimeError::new(ErrorCode::Disconnected, "adapter heartbeat expired")), false);
            }
            frame = socket.recv() => match traffic.receive(frame, limit) {
                Ok(None) => continue,
                Ok(Some(AdapterMessage::Response { id: response_id, response })) if response_id == id => {
                    match *response {
                        Response::Ok { data } if data.capability() == capability => break (Ok(data), true),
                        Response::Error { error } => {
                            // Peer strings may contain project secrets; expose only the typed error code.
                            break (Err(RuntimeError::new(error.code, "adapter reported an operation error")), true);
                        }
                        _ => break (Err(RuntimeError::new(ErrorCode::Protocol, "adapter returned the wrong result type")), false),
                    }
                }
                Ok(Some(_)) => break (Err(RuntimeError::new(ErrorCode::Protocol, "unexpected adapter message or correlation ID")), false),
                Err(()) => break (Err(RuntimeError::new(ErrorCode::Disconnected, "adapter connection failed")), false),
            }
        }
    };
    let _ = reply.send(result);
    keep_connection
}
