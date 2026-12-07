use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use clap::{Parser, Subcommand};
use rmcp::{
    ServiceExt,
    model::{CallToolRequestParams, CallToolResult, JsonObject},
    service::{RoleClient, RoleServer, RunningService},
    transport::{
        StreamableHttpClientTransport, StreamableHttpServerConfig, StreamableHttpService,
        async_rw::AsyncRwTransport, streamable_http_client::StreamableHttpClientTransportConfig,
        streamable_http_server::session::local::LocalSessionManager,
    },
};
use runtime_core::{Registry, SetupError, load_projects};
use runtime_mcp::{
    GameServer, contract_schemas,
    scenario::{JobState, JobStatus},
};
use runtime_protocol::MAX_REQUEST;
use serde_json::{Value, json};
use std::{fs::OpenOptions, io::Write, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use tokio::{
    net::TcpListener,
    sync::Semaphore,
    time::{sleep, timeout},
};

const PORT: &str = "127.0.0.1:38041";
const HTTP_TOKEN: &str = "GAME_RUNTIME_MCP_HTTP_TOKEN";

#[derive(Parser)]
#[command(version, about = "Inspect and playtest instrumented development games")]
struct Cli {
    #[command(subcommand)]
    command: CliCommand,
}

#[derive(Subcommand)]
enum CliCommand {
    /// Create a disabled configuration template without overwriting files.
    Init {
        #[arg(default_value = "game-runtime.toml")]
        path: PathBuf,
    },
    /// Start the runtime bridge plus MCP stdio (default) or Streamable HTTP.
    Serve {
        #[arg(long, default_value = "game-runtime.toml")]
        config: Vec<PathBuf>,
        #[arg(long, default_value = PORT)]
        bind: SocketAddr,
        #[arg(long)]
        http: bool,
    },
    /// Validate project configuration and credential availability without starting a server.
    Doctor {
        #[arg(long, default_value = "game-runtime.toml")]
        config: Vec<PathBuf>,
    },
    /// Discover connected instances through a running --http server.
    List {
        #[arg(long, default_value = PORT)]
        addr: SocketAddr,
    },
    /// Issue a one-use browser pairing code through a running --http server.
    Pair {
        project_id: String,
        origin: String,
        #[arg(long, default_value = PORT)]
        addr: SocketAddr,
    },
    /// Start a trusted project profile through a running --http server.
    Launch {
        project_id: String,
        profile: String,
        #[arg(long, default_value = PORT)]
        addr: SocketAddr,
    },
    /// Run a saved scenario through a running --http server and wait for its report.
    Test {
        runtime_id: String,
        scenario_id: String,
        #[arg(long, default_value = PORT)]
        addr: SocketAddr,
    },
    /// Print versioned runtime/scenario schemas, or MCP tool schemas with --tools.
    Schema {
        #[arg(long)]
        tools: bool,
    },
    Version,
}

#[tokio::main]
async fn main() -> Result<(), SetupError> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::try_new(
            std::env::var("GAME_RUNTIME_LOG")
                .unwrap_or_else(|_| "game_runtime_mcp=info,runtime_bridge=info".into()),
        )?)
        .json()
        .init();
    match Cli::parse().command {
        CliCommand::Init { path } => {
            let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
            file.write_all(include_bytes!("template.toml"))?;
        }
        CliCommand::Doctor { config } => {
            let projects = load_projects(&config)?;
            let registry = Registry::new(projects, PORT.parse()?)?;
            let ids: Vec<_> = registry.projects().map(|project| &project.id).collect();
            print_json(&json!({ "valid": true, "projects": ids }))?;
        }
        CliCommand::Serve { config, bind, http } => serve(config, bind, http).await?,
        CliCommand::List { addr } => {
            let client = connect(addr).await?;
            print_json(&call(&client, "game_list_instances", json!({})).await?)?;
            client.cancel().await?;
        }
        CliCommand::Pair {
            project_id,
            origin,
            addr,
        } => {
            let client = connect(addr).await?;
            print_json(
                &call(
                    &client,
                    "game_create_browser_pairing",
                    json!({ "project_id": project_id, "origin": origin }),
                )
                .await?,
            )?;
            client.cancel().await?;
        }
        CliCommand::Launch {
            project_id,
            profile,
            addr,
        } => {
            let client = connect(addr).await?;
            print_json(
                &call(
                    &client,
                    "game_launch",
                    json!({ "project_id": project_id, "profile": profile }),
                )
                .await?,
            )?;
            client.cancel().await?;
        }
        CliCommand::Test {
            runtime_id,
            scenario_id,
            addr,
        } => {
            let client = connect(addr).await?;
            let status: JobStatus = serde_json::from_value(
                call(
                    &client,
                    "game_run_scenario",
                    json!({ "runtime_id": runtime_id, "scenario_id": scenario_id }),
                )
                .await?,
            )?;
            let outcome = timeout(Duration::from_secs(120), async {
                loop {
                    let result =
                        call(&client, "game_get_job", json!({ "job_id": status.job_id })).await?;
                    let current: JobStatus = serde_json::from_value(result.clone())?;
                    if current.state != JobState::Running {
                        return Ok::<_, SetupError>((current, result));
                    }
                    sleep(Duration::from_millis(250)).await;
                }
            })
            .await;
            let (current, result) = match outcome {
                Ok(result) => result?,
                Err(_) => {
                    let _ = call(
                        &client,
                        "game_cancel_job",
                        json!({ "job_id": status.job_id }),
                    )
                    .await;
                    return Err("timed out waiting for QA job".into());
                }
            };
            print_json(&result)?;
            client.cancel().await?;
            if current.state != JobState::Passed {
                return Err("scenario did not pass; inspect the report in the job result".into());
            }
        }
        CliCommand::Schema { tools } => {
            let value = if tools {
                serde_json::to_value(GameServer::schemas())?
            } else {
                contract_schemas()
            };
            print_json(&value)?;
        }
        CliCommand::Version => println!("{}-benchmark", env!("CARGO_PKG_VERSION")),
    }
    Ok(())
}

fn print_json(value: &Value) -> Result<(), SetupError> {
    let stdout = std::io::stdout();
    let mut writer = stdout.lock();
    serde_json::to_writer_pretty(&mut writer, value)?;
    writeln!(writer)?;
    Ok(())
}

async fn serve(config: Vec<PathBuf>, bind: SocketAddr, http: bool) -> Result<(), SetupError> {
    if !bind.ip().is_loopback() {
        return Err("only loopback addresses are supported".into());
    }
    let projects = load_projects(&config)?;
    let listener = TcpListener::bind(bind).await?;
    let addr = listener.local_addr()?;
    let registry = Registry::new(projects, addr)?;
    let server = GameServer::new(registry.clone());
    let router = runtime_bridge::router(registry.clone(), addr);
    tracing::info!(%addr, http, "runtime bridge listening");
    if http {
        let token = http_token()?;
        if registry
            .projects()
            .any(|project| project.authenticates(&token))
        {
            return Err("MCP HTTP credential must differ from every runtime credential".into());
        }
        let service = StreamableHttpService::<GameServer, LocalSessionManager>::new(
            move || Ok(server.clone()),
            Default::default(),
            StreamableHttpServerConfig::default()
                .with_legacy_session_mode(false)
                .with_json_response(true)
                .with_max_request_body_bytes(MAX_REQUEST)
                .enforce_origin_validation(),
        );
        let state = HttpAccess {
            addr,
            token: Arc::from(token),
            requests: Arc::new(Semaphore::new(32)),
        };
        let mcp = Router::new()
            .route_service("/mcp", service)
            .route_layer(middleware::from_fn_with_state(state, authorize_http));
        tokio::select! {
            result = axum::serve(listener, router.merge(mcp)) => result?,
            result = tokio::signal::ctrl_c() => result?,
        }
    } else {
        let bridge = tokio::spawn(async move { axum::serve(listener, router).await });
        let transport =
            AsyncRwTransport::<RoleServer, _, _>::new(tokio::io::stdin(), tokio::io::stdout())
                .with_max_line_length(MAX_REQUEST);
        let service = server.serve(transport).await?;
        service.waiting().await?;
        bridge.abort();
    }
    Ok(())
}

#[derive(Clone)]
struct HttpAccess {
    addr: SocketAddr,
    token: Arc<str>,
    requests: Arc<Semaphore>,
}

async fn authorize_http(
    State(access): State<HttpAccess>,
    request: Request,
    next: Next,
) -> Response {
    if !runtime_bridge::allowed_host(request.headers(), access.addr)
        || request.headers().contains_key(header::ORIGIN)
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut headers = request.headers().get_all(header::AUTHORIZATION).iter();
    let token = headers
        .next()
        .and_then(|header| header.as_bytes().strip_prefix(b"Bearer "));
    if headers.next().is_some()
        || !token.is_some_and(|token| bool::from(access.token.as_bytes().ct_eq(token)))
    {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
        )
            .into_response();
    }
    let Ok(_permit) = access.requests.try_acquire() else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    next.run(request).await
}

fn http_token() -> Result<String, SetupError> {
    let token = std::env::var(HTTP_TOKEN)
        .map_err(|_| format!("set {HTTP_TOKEN} to a distinct random token"))?;
    if !(32..=128).contains(&token.len())
        || !token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
    {
        return Err(format!(
            "{HTTP_TOKEN} must contain 32–128 ASCII letters, digits, hyphens or underscores"
        )
        .into());
    }
    Ok(token)
}

async fn connect(addr: SocketAddr) -> Result<RunningService<RoleClient, ()>, SetupError> {
    if !addr.ip().is_loopback() || addr.port() == 0 {
        return Err("CLI clients require a concrete loopback address".into());
    }
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(35))
        .build()?;
    let config = StreamableHttpClientTransportConfig::with_uri(format!("http://{addr}/mcp"))
        .auth_header(http_token()?);
    let transport = StreamableHttpClientTransport::with_client(http, config);
    Ok(timeout(Duration::from_secs(5), ().serve(transport)).await??)
}

async fn call(
    client: &RunningService<RoleClient, ()>,
    name: &'static str,
    args: Value,
) -> Result<Value, SetupError> {
    let args: JsonObject = serde_json::from_value(args)?;
    let response = timeout(
        Duration::from_secs(35),
        client.call_tool(CallToolRequestParams::new(name).with_arguments(args)),
    )
    .await??;
    let result: CallToolResult = serde_json::from_value(serde_json::to_value(response)?)?;
    if result.is_error == Some(true) {
        return Err(format!(
            "tool {name} reported an error: {:?}",
            result.structured_content
        )
        .into());
    }
    result
        .structured_content
        .ok_or_else(|| "tool did not provide structured content".into())
}
