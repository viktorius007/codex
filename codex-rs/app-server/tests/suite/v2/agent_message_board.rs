//! Board tools share namespace metadata; SQLite and in-memory MCP servers deliver native agent mail.

use super::connection_handling_websocket as websocket;
use anyhow::Context;
use app_test_support::MockResponsesConfig;
use app_test_support::TestAppServer;
use codex_app_server_protocol::ThreadStartParams;
use codex_app_server_protocol::TurnCompletedNotification;
use codex_app_server_protocol::TurnStartParams;
use codex_app_server_protocol::TurnStartResponse;
use codex_app_server_protocol::TurnStatus;
use codex_app_server_protocol::UserInput;
use codex_features::Feature;
use codex_message_board_mcp::AppServerNotifications;
use codex_message_board_mcp::launch_in_memory_with_app_server;
use codex_protocol::AgentPath;
use codex_protocol::ThreadId;
use codex_rmcp_client::RmcpClient;
use core_test_support::responses;
use pretty_assertions::assert_eq;
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::io::AsyncBufReadExt;
use tokio::time::Duration;
use tokio::time::timeout;

#[path = "../../../../message-board/tests/common/mod.rs"]
mod board_host;

#[test_case::test_case(None, "collaboration"; "default_namespace")]
#[test_case::test_case(Some("agents"), "agents"; "configured_namespace")]
#[tokio::test]
async fn board_tools_share_multi_agent_namespace(
    configured_namespace: Option<&str>,
    namespace: &str,
) -> anyhow::Result<()> {
    let server = responses::start_mock_server().await;
    let mock = responses::mount_sse_sequence(
        &server,
        vec![
            responses::sse(vec![
                responses::ev_function_call_with_namespace(
                    "list-channels",
                    namespace,
                    "get_channels",
                    "{}",
                ),
                responses::ev_completed("response-1"),
            ]),
            responses::sse(vec![
                responses::ev_assistant_message("done", "Done."),
                responses::ev_completed("response-2"),
            ]),
        ],
    )
    .await;
    let codex_home = TempDir::new()?;
    let namespace_config = configured_namespace
        .map(|name| format!("tool_namespace = {name:?}"))
        .unwrap_or_default();
    MockResponsesConfig::new(&server.uri())
        .enable_feature(Feature::AgentMessageBoard)
        .disable_feature(Feature::CodeMode)
        .disable_feature(Feature::CodeModeOnly)
        .with_extra_config(&format!(
            "[features.multi_agent_v2]\nenabled = true\n{namespace_config}\n\
             [features.tool_registry]\nerror_on_tool_collisions = true"
        ))
        .write(codex_home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(codex_home.path())
        .build_initialized()
        .await?;
    let thread = app.start_thread(ThreadStartParams::default()).await?.thread;
    let request = app
        .send_turn_start_request(TurnStartParams {
            thread_id: thread.id,
            input: vec![UserInput::Text {
                text: "List the shared board channels.".into(),
                text_elements: Vec::new(),
            }],
            ..Default::default()
        })
        .await?;
    let _: TurnStartResponse = app.read_response(request).await?;
    timeout(
        Duration::from_secs(60),
        app.read_stream_until_notification_message("turn/completed"),
    )
    .await??;

    let requests = mock.requests();
    assert_eq!(requests.len(), 2);
    // Strict collision checking rejects different descriptions before sampling.
    // Both tool families must also be advertised under the configured name.
    for name in ["spawn_agent", "get_channels", "post"] {
        assert!(requests[0].tool_by_name(namespace, name).is_some());
    }
    let result: Value = serde_json::from_str(
        &requests[1]
            .function_call_output_text("list-channels")
            .context("board tool must execute through the installed extension")?,
    )?;
    assert_eq!(
        result,
        json!({"results": [], "n_returned": 0, "has_more": false, "next_cursor": null})
    );
    // Exercise MCP delivery once, independently of the native tool namespace.
    if configured_namespace.is_some() {
        return Ok(());
    }

    // Reuse the real WebSocket server to exercise the detached executable's callback.
    // Its second agent is a native child, so ordinary direct-input injection is forbidden.
    let (mut app_process, address) = websocket::spawn_websocket_server(codex_home.path()).await?;
    let mut ws = websocket::connect_websocket(address).await?;
    websocket::send_initialize_request(&mut ws, /*id*/ 1, "board-notifications").await?;
    websocket::read_response_for_id(&mut ws, /*id*/ 1).await?;
    let program = codex_utils_cargo_bin::cargo_bin("codex-message-board-mcp")?;
    let mut board_process =
        tokio::process::Command::from(codex_utils_process::background_command(program))
            .arg("--sqlite-home")
            .arg(codex_home.path())
            .args([
                "--listen",
                "127.0.0.1:0",
                "--app-server",
                &format!("ws://{address}"),
            ])
            .env(
                "CODEX_MESSAGE_BOARD_TOKEN",
                "sqlite-notifications-test-token",
            )
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
    let ready = timeout(
        websocket::DEFAULT_READ_TIMEOUT,
        tokio::io::BufReader::new(board_process.stdout.take().context("board stdout")?)
            .lines()
            .next_line(),
    )
    .await??
    .context("board server readiness")?;
    let ready: Value = serde_json::from_str(&ready)?;
    let in_memory = launch_in_memory_with_app_server(Arc::new(
        AppServerNotifications::connect(format!("ws://{address}").parse()?).await?,
    ))
    .await?;
    // The board must reconnect before sending its first notice after a known disconnect.
    app_process.kill().await?;
    let (restarted, _) = websocket::spawn_websocket_server_with_args(
        codex_home.path(),
        &format!("ws://{address}"),
        &["-c".into(), "features.agent_message_board_mcp=true".into()],
    )
    .await?;
    app_process = restarted;
    ws = websocket::connect_websocket(address).await?;
    websocket::send_initialize_request(&mut ws, /*id*/ 1, "board-notifications").await?;
    websocket::read_response_for_id(&mut ws, /*id*/ 1).await?;
    let root = websocket::start_thread(&mut ws, /*id*/ 2).await?;
    const SPAWN_PROMPT: &str = "Spawn a worker.";
    const FOLLOWUP_PROMPT: &str = "Follow up with the worker.";
    const SPAWN_CALL: &str = "spawn-notification-recipient";
    const FOLLOWUP_CALL: &str = "consume-notification";
    let spawn = responses::sse(vec![
        responses::ev_function_call_with_namespace(
            SPAWN_CALL,
            namespace,
            "spawn_agent",
            r#"{"task_name":"worker","message":"Say ready.","fork_turns":"none"}"#,
        ),
        responses::ev_completed("spawn-recipient"),
    ]);
    let followup = responses::sse(vec![
        responses::ev_function_call_with_namespace(
            FOLLOWUP_CALL,
            namespace,
            "followup_task",
            r#"{"target":"/root/worker","message":"Read the notification."}"#,
        ),
        responses::ev_completed("resume-recipient"),
    ]);
    let done = responses::sse(vec![
        responses::ev_assistant_message("done-message", "Done."),
        responses::ev_completed("done-response"),
    ]);
    // Child completions can wake a new parent turn. Route commands by their request
    // contents so either thread can finish, including any automatic parent wakes.
    let root_for_mock = root.clone();
    let delivered = responses::mount_response_handler(&server, move |request| {
        let thread = request.header("thread-id");
        let messages = request.message_input_texts("user");
        let body = match (thread.as_deref(), messages.last().map(String::as_str)) {
            (Some(thread), Some(SPAWN_PROMPT))
                if thread == root_for_mock && !request.has_function_call(SPAWN_CALL) =>
            {
                &spawn
            }
            (Some(thread), Some(FOLLOWUP_PROMPT))
                if thread == root_for_mock && !request.has_function_call(FOLLOWUP_CALL) =>
            {
                &followup
            }
            _ => &done,
        };
        responses::sse_response(body.clone())
    })
    .await;
    let child_id =
        start_parent_turn_and_wait_for_child(&mut ws, /*id*/ 3, &root, SPAWN_PROMPT).await?;
    let root_id = ThreadId::from_string(&root)?;
    let host = Arc::new(board_host::Host {
        members: [
            (root_id, AgentPath::root()),
            (
                child_id,
                AgentPath::root()
                    .join("worker")
                    .map_err(anyhow::Error::msg)?,
            ),
        ]
        .into(),
        clock: Default::default(),
        fail_clock: true.into(),
        agent_path_calls: Default::default(),
        active: true.into(),
        fail_notifications: false.into(),
        notifications: Default::default(),
    });
    in_memory
        .bind_agent(root_id.into(), root_id, host.clone())
        .await?;
    in_memory
        .bind_agent(root_id.into(), child_id, host.clone())
        .await?;

    // The automatic in-memory board uses the host callback. The two detached
    // boards below use thread/inject_items to reach the same worker.
    let text = "A notice from the automatic in-memory board.";
    websocket::send_request(
        &mut ws,
        "mcpServer/tool/call",
        /*id*/ 4,
        Some(json!({
            "threadId": root,
            "server": "codex_message_board",
            "tool": "post",
            "arguments": {"new_channel_name": "delivery", "text": text, "agents_to_notify": ["/root/worker"]},
            "_meta": {"sessionId": root}
        })),
    )
    .await?;
    let posted = websocket::read_response_for_id(&mut ws, /*id*/ 4)
        .await?
        .result;
    assert_ne!(posted["isError"], true, "{posted:?}");
    let mut posts = vec![(text.to_string(), posted["structuredContent"].clone())];
    for (backend, url, token) in [
        (
            "SQLite",
            ready["url"].as_str().context("board URL")?,
            "sqlite-notifications-test-token",
        ),
        (
            "in-memory",
            in_memory.url(),
            in_memory
                .authorization()
                .to_str()?
                .strip_prefix("Bearer ")
                .context("in-memory bearer token")?,
        ),
    ] {
        let client = RmcpClient::new_streamable_http_client(
            "board-notifications",
            url,
            Some(token.into()),
            /*http_headers*/ None,
            /*env_http_headers*/ None,
            codex_config::types::OAuthCredentialsStoreMode::File,
            Default::default(),
            codex_exec_server::Environment::default_for_tests().get_http_client(),
            /*auth_provider*/ None,
        )
        .await?;
        client
            .initialize(
                rmcp::model::InitializeRequestParams::default(),
                /*timeout*/ None,
                Box::new(|_, _| Box::pin(async { anyhow::bail!("unexpected elicitation") })),
            )
            .await?;
        let text = format!("A notice from the detached {backend} board.");
        let posted = client
            .call_tool(
                "post".into(),
                Some(json!({
                    "new_channel_name":"delivery",
                    "text":text,
                    "agents_to_notify":["/root/worker"]
                })),
                |_| Ok(Some(json!({"threadId":root,"sessionId":root}))),
                /*timeout*/ None,
            )
            .await?;
        assert_ne!(posted.is_error, Some(true), "{posted:?}");
        let post = posted.structured_content.context("posted metadata")?;
        posts.push((text, post));
        client.shutdown().await;
    }

    // Queue-only mail must be available when the parent follows up with its idle child.
    let followed_up_child =
        start_parent_turn_and_wait_for_child(&mut ws, /*id*/ 5, &root, FOLLOWUP_PROMPT).await?;
    assert_eq!(followed_up_child, child_id);
    let delivered_items = delivered
        .requests()
        .into_iter()
        .flat_map(|request| {
            request
                .inputs_of_type("agent_message")
                .into_iter()
                .map(responses::strip_metadata_from_json)
                .map(responses::strip_response_item_ids_from_json)
                .map(move |item| (request.header("thread-id"), item))
        })
        .collect::<Vec<_>>();
    for (text, post) in posts {
        let notification = format!(
            "Message Type: CHANNEL_POST\nSender: /root\nChannel: delivery\nMessage ID: {}\nThread ID: {}\nPayload:\n{text}",
            post["message_id"].as_str().context("message id")?,
            post["thread_id"].as_str().context("thread id")?,
        );
        let expected = json!({
            "type":"agent_message","author":"/root","recipient":"/root/worker",
            "content":[{"type":"input_text","text":notification}]
        });
        assert_eq!(
            delivered_items
                .iter()
                .filter(|(_, item)| item["content"] == expected["content"])
                .collect::<Vec<_>>(),
            vec![&(Some(child_id.to_string()), expected)],
        );
    }
    in_memory.shutdown().await?;
    assert_eq!(
        *host.notifications.lock().expect("host notifications"),
        Vec::new(),
        "app-server delivery must bypass the host callback"
    );
    board_process.kill().await?;
    app_process.kill().await?;
    Ok(())
}

async fn start_parent_turn_and_wait_for_child(
    ws: &mut websocket::WsClient,
    id: i64,
    root: &str,
    prompt: &str,
) -> anyhow::Result<ThreadId> {
    websocket::send_request(
        ws,
        "turn/start",
        id,
        Some(json!({"threadId": root, "input": [{"type": "text", "text": prompt}]})),
    )
    .await?;
    let started: TurnStartResponse =
        serde_json::from_value(websocket::read_response_for_id(ws, id).await?.result)?;
    // A user prompt can steer an active parent wake and inherit its root turn.
    let root_turn_id = started
        .turn
        .root_turn_id
        .as_deref()
        .context("root turn ID")?;
    let mut parent_completed = false;
    let mut child_id = None;
    loop {
        let completion = websocket::read_notification_for_method(ws, "turn/completed").await?;
        let completion: TurnCompletedNotification =
            serde_json::from_value(completion.params.context("completion params")?)?;
        let turn = completion.turn;
        if turn.root_turn_id.as_deref() != Some(root_turn_id) {
            continue;
        }
        assert_eq!(turn.status, TurnStatus::Completed, "{:?}", turn.error);
        if completion.thread_id != root {
            child_id = Some(ThreadId::from_string(&completion.thread_id)?);
        } else if turn.id == started.turn.id {
            parent_completed = true;
        }
        if parent_completed && let Some(child_id) = child_id {
            return Ok(child_id);
        }
    }
}
