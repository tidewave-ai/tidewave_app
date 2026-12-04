mod common;

use common::{create_fake_phoenix_socket, recv_phoenix_msg, send_phoenix_msg, wait_for_event};
use serde_json::{json, Value};
use std::sync::Arc;
use tidewave_core::phoenix::PhxMessage;
use tidewave_core::ws::acp::*;
use tidewave_core::ws::connection::unit_testable_ws_handler;
use tidewave_core::ws::WsState;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::sync::mpsc;

// ============================================================================
// Tests
// ============================================================================

#[tokio::test]
async fn test_channel_init_request_flow() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);
    let ws_state = WsState::new().with_acp_state(state);

    let (out_tx, mut out_rx, in_tx, in_rx) = create_fake_phoenix_socket();

    // Start the handler in background
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx, in_rx, ws_state, uuid::Uuid::new_v4()).await;
    });

    // Join the channel
    let join_msg = PhxMessage::new("acp:test", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &join_msg);

    // Wait for join reply
    let reply = recv_phoenix_msg(&mut out_rx)
        .await
        .expect("Expected join reply");
    assert_eq!(reply.event, "phx_reply");
    assert_eq!(reply.payload.as_json()["status"], "ok");

    // Wait for process to actually start
    process_started.await.expect("Process failed to start");

    // Send init request via jsonrpc event
    let init_request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {}
    });
    let push_msg = PhxMessage::new("acp:test", "jsonrpc", init_request)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &push_msg);

    // Read what the process received on stdin
    let received_request = read_json_line(&mut test_stdout).await;
    assert_eq!(received_request["method"], "initialize");
    let proxy_id = received_request["id"].clone();

    // Write process response to stdout
    let init_response = json!({
        "jsonrpc": "2.0",
        "id": proxy_id,
        "result": {
            "protocolVersion": 1,
            "agentCapabilities": {}
        }
    });
    write_json_line(&mut test_stdin, &init_response).await;

    // Client should receive response via jsonrpc event with original ID
    let msg = recv_phoenix_msg(&mut out_rx)
        .await
        .expect("Expected response message");
    assert_eq!(msg.event, "jsonrpc");
    let response = msg.payload.as_json();
    assert_eq!(response["id"], 1);
    assert_eq!(response["result"]["protocolVersion"], 1);
}

#[tokio::test]
async fn test_channel_session_new_flow() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);
    let ws_state = WsState::new().with_acp_state(state);

    let (out_tx, mut out_rx, in_tx, in_rx) = create_fake_phoenix_socket();

    // Start the handler
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx, in_rx, ws_state, uuid::Uuid::new_v4()).await;
    });

    // Join the channel
    let join_msg = PhxMessage::new("acp:test", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &join_msg);

    // Wait for join reply
    let _ = recv_phoenix_msg(&mut out_rx).await;

    // Wait for process to start
    process_started.await.expect("Process failed to start");

    // First send initialize
    let init_request = json!({
        "jsonrpc": "2.0",
        "id": 0,
        "method": "initialize",
        "params": {}
    });
    let push_msg = PhxMessage::new("acp:test", "jsonrpc", init_request)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &push_msg);

    // Read and respond to init request
    let init_req = read_json_line(&mut test_stdout).await;
    let init_proxy_id = init_req["id"].clone();
    let init_response = json!({
        "jsonrpc": "2.0",
        "id": init_proxy_id,
        "result": {
            "protocolVersion": 1,
            "agentCapabilities": {}
        }
    });
    write_json_line(&mut test_stdin, &init_response).await;

    // Consume init response
    let _ = recv_phoenix_msg(&mut out_rx).await;

    // Send session/new request
    let session_new_request = json!({
        "jsonrpc": "2.0",
        "id": "new_123",
        "method": "session/new",
        "params": {
            "cwd": "/tmp",
            "mcpServers": []
        }
    });
    let push_msg = PhxMessage::new("acp:test", "jsonrpc", session_new_request)
        .with_ref("3")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &push_msg);

    // Read session/new from process
    let received_request = read_json_line(&mut test_stdout).await;
    assert_eq!(received_request["method"], "session/new");
    assert_eq!(received_request["params"]["cwd"], "/tmp");
    let proxy_id = received_request["id"].clone();

    // Write process response
    let session_response = json!({
        "jsonrpc": "2.0",
        "id": proxy_id,
        "result": {
            "sessionId": "sess_xyz_789"
        }
    });
    write_json_line(&mut test_stdin, &session_response).await;

    // Client receives response
    let msg = recv_phoenix_msg(&mut out_rx)
        .await
        .expect("Expected response message");
    assert_eq!(msg.event, "jsonrpc");
    let response = msg.payload.as_json();
    assert_eq!(response["id"], "new_123");
    assert_eq!(response["result"]["sessionId"], "sess_xyz_789");
}

#[tokio::test]
async fn test_channel_notification_forwarding() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);
    let ws_state = WsState::new().with_acp_state(state);

    let (out_tx, mut out_rx, in_tx, in_rx) = create_fake_phoenix_socket();

    // Start the handler
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx, in_rx, ws_state, uuid::Uuid::new_v4()).await;
    });

    // Join the channel
    let join_msg = PhxMessage::new("acp:test", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &join_msg);
    let _ = recv_phoenix_msg(&mut out_rx).await;

    // Wait for process to start
    process_started.await.expect("Process failed to start");

    // First send initialize
    let init_request = json!({
        "jsonrpc": "2.0",
        "id": 0,
        "method": "initialize",
        "params": {}
    });
    let push_msg = PhxMessage::new("acp:test", "jsonrpc", init_request)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &push_msg);

    // Read init request and send response
    let init_req = read_json_line(&mut test_stdout).await;
    let init_proxy_id = init_req["id"].clone();
    let init_response = json!({
        "jsonrpc": "2.0",
        "id": init_proxy_id,
        "result": {
            "protocolVersion": 1,
            "agentCapabilities": {}
        }
    });
    write_json_line(&mut test_stdin, &init_response).await;

    // Consume init response
    let _ = recv_phoenix_msg(&mut out_rx).await;

    // Create a session by sending session/new
    let session_new = json!({
        "jsonrpc": "2.0",
        "id": "new_1",
        "method": "session/new",
        "params": {
            "cwd": "/tmp",
            "mcpServers": []
        }
    });
    let push_msg = PhxMessage::new("acp:test", "jsonrpc", session_new)
        .with_ref("3")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &push_msg);

    // Read session/new and respond
    let new_req = read_json_line(&mut test_stdout).await;
    let new_proxy_id = new_req["id"].clone();
    let new_response = json!({
        "jsonrpc": "2.0",
        "id": new_proxy_id,
        "result": {
            "sessionId": "sess_123"
        }
    });
    write_json_line(&mut test_stdin, &new_response).await;

    // Consume session/new response
    let _ = recv_phoenix_msg(&mut out_rx).await;

    // Write notification from process
    let notification = json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": "sess_123",
            "update": "some data"
        }
    });
    write_json_line(&mut test_stdin, &notification).await;

    // Client receives notification
    let msg = recv_phoenix_msg(&mut out_rx)
        .await
        .expect("Expected notification message");
    assert_eq!(msg.event, "jsonrpc");
    let notif = msg.payload.as_json();
    assert_eq!(notif["method"], "session/update");
    assert_eq!(notif["params"]["sessionId"], "sess_123");
}

/// Test that concurrent channel joins with same spawn options only start one process
#[tokio::test]
async fn test_concurrent_channel_joins() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Create a barrier to control when the process start completes
    let (barrier_tx, barrier_rx) = tokio::sync::oneshot::channel();
    let barrier = Arc::new(tokio::sync::Mutex::new(Some(barrier_rx)));

    // Counter to track how many times the process starter is called
    let start_count = Arc::new(AtomicUsize::new(0));
    let start_count_clone = start_count.clone();

    // Create a custom process starter that increments counter and waits on barrier
    let starter: ProcessStarterFn = Arc::new(move |_spawn_opts: TidewaveSpawnOptions| {
        let barrier = barrier.clone();
        let start_count = start_count_clone.clone();

        Box::pin(async move {
            // Increment start counter
            start_count.fetch_add(1, Ordering::SeqCst);

            // Wait for barrier - this simulates slow process startup
            if let Some(rx) = barrier.lock().await.take() {
                let _ = rx.await;
            }

            // Create duplex streams for the process
            let (process_stdin, _test_stdin) = tokio::io::duplex(8192);
            let (_test_stdout, process_stdout) = tokio::io::duplex(8192);

            // Create stderr (unused)
            let (stderr_write, stderr_read) = tokio::io::duplex(1024);
            drop(stderr_write);

            Ok::<ProcessIo, anyhow::Error>((
                Box::new(process_stdout),
                Box::new(BufReader::new(process_stdin)),
                Box::new(BufReader::new(stderr_read)),
                None,
            ))
        })
    });

    let state = AcpChannelState::with_process_starter(starter);

    // Two ws handlers sharing the same AcpChannelState (same process)
    let ws_state1 = WsState::new().with_acp_state(state.clone());
    let ws_state2 = WsState::new().with_acp_state(state);

    let (out_tx1, mut out_rx1, in_tx1, in_rx1) = create_fake_phoenix_socket();
    let (out_tx2, mut out_rx2, in_tx2, in_rx2) = create_fake_phoenix_socket();

    // Start both handlers
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx1, in_rx1, ws_state1, uuid::Uuid::new_v4()).await;
    });
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx2, in_rx2, ws_state2, uuid::Uuid::new_v4()).await;
    });

    // Create futures for both joins
    let join1_future = async {
        let join_msg = PhxMessage::new("acp:test1", "phx_join", spawn_opts())
            .with_ref("1")
            .with_join_ref("j1");
        send_phoenix_msg(&in_tx1, &join_msg);
        recv_phoenix_msg(&mut out_rx1).await
    };

    let join2_future = async {
        let join_msg = PhxMessage::new("acp:test2", "phx_join", spawn_opts())
            .with_ref("1")
            .with_join_ref("j1");
        send_phoenix_msg(&in_tx2, &join_msg);
        recv_phoenix_msg(&mut out_rx2).await
    };

    // Run both joins concurrently, plus a task to release the barrier
    let barrier_release = async {
        // Wait for the process starter to be called
        let start_time = tokio::time::Instant::now();
        loop {
            if start_count.load(Ordering::SeqCst) >= 1 {
                break;
            }
            if start_time.elapsed() > tokio::time::Duration::from_secs(1) {
                panic!("Timeout waiting for process starter to be called");
            }
            tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
        }

        // Process starter should have been called exactly once
        assert_eq!(start_count.load(Ordering::SeqCst), 1);

        // Release the barrier to complete the first process start
        barrier_tx.send(()).unwrap();
    };

    // Run all three concurrently
    let (result1, result2, ()): (Option<PhxMessage>, Option<PhxMessage>, ()) =
        tokio::join!(join1_future, join2_future, barrier_release);

    // Both joins should succeed
    assert!(result1.is_some(), "First join should succeed");
    assert!(result2.is_some(), "Second join should succeed");
    assert_eq!(result1.unwrap().payload.as_json()["status"], "ok");
    assert_eq!(result2.unwrap().payload.as_json()["status"], "ok");

    // Process starter should have been called only once
    assert_eq!(start_count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_process_lifecycle_lock_is_not_removed_after_join() {
    let (starter, _test_stdin, _test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);
    let ws_state = WsState::new().with_acp_state(state.clone());

    let (out_tx, mut out_rx, in_tx, in_rx) = create_fake_phoenix_socket();

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx, in_rx, ws_state, uuid::Uuid::new_v4()).await;
    });

    let join_msg = PhxMessage::new("acp:test", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &join_msg);

    let reply = recv_phoenix_msg(&mut out_rx)
        .await
        .expect("Expected join reply");
    assert_eq!(reply.payload.as_json()["status"], "ok");

    process_started.await.expect("Process failed to start");
    assert!(state.process_lifecycle_locks.contains_key("test_acp:.:v1"));
}

/// Test that concurrent init requests from two clients only send one init to the process
#[tokio::test]
async fn test_concurrent_init_requests() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    // Two ws handlers sharing the same AcpChannelState (same process)
    let ws_state1 = WsState::new().with_acp_state(state.clone());
    let ws_state2 = WsState::new().with_acp_state(state);

    let (out_tx1, mut out_rx1, in_tx1, in_rx1) = create_fake_phoenix_socket();
    let (out_tx2, mut out_rx2, in_tx2, in_rx2) = create_fake_phoenix_socket();

    // Start both handlers
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx1, in_rx1, ws_state1, uuid::Uuid::new_v4()).await;
    });
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx2, in_rx2, ws_state2, uuid::Uuid::new_v4()).await;
    });

    // Join client 1
    let join_msg1 = PhxMessage::new("acp:test1", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &join_msg1);
    let reply1 = recv_phoenix_msg(&mut out_rx1)
        .await
        .expect("Expected join reply for client 1");
    assert_eq!(reply1.payload.as_json()["status"], "ok");

    // Wait for process to start
    process_started.await.expect("Process failed to start");

    // Join client 2 (same spawn opts = same process)
    let join_msg2 = PhxMessage::new("acp:test2", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &join_msg2);
    let reply2 = recv_phoenix_msg(&mut out_rx2)
        .await
        .expect("Expected join reply for client 2");
    assert_eq!(reply2.payload.as_json()["status"], "ok");

    // Both clients send init requests concurrently
    let init_request1 = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {}
    });
    let init_request2 = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "initialize",
        "params": {}
    });
    let push_msg1 = PhxMessage::new("acp:test1", "jsonrpc", init_request1)
        .with_ref("2")
        .with_join_ref("j1");
    let push_msg2 = PhxMessage::new("acp:test2", "jsonrpc", init_request2)
        .with_ref("2")
        .with_join_ref("j2");

    // Send both init requests as close together as possible
    send_phoenix_msg(&in_tx1, &push_msg1);
    send_phoenix_msg(&in_tx2, &push_msg2);

    // The process should receive exactly ONE init request
    let received_request = read_json_line(&mut test_stdout).await;
    assert_eq!(received_request["method"], "initialize");
    let proxy_id = received_request["id"].clone();

    // Respond from the process
    let init_response = json!({
        "jsonrpc": "2.0",
        "id": proxy_id,
        "result": {
            "protocolVersion": 1,
            "agentCapabilities": {}
        }
    });
    write_json_line(&mut test_stdin, &init_response).await;

    // Both clients should receive their init responses (with their original IDs)
    let msg1 = recv_phoenix_msg(&mut out_rx1)
        .await
        .expect("Expected response for client 1");
    assert_eq!(msg1.event, "jsonrpc");
    assert_eq!(msg1.payload.as_json()["id"], 1);
    assert_eq!(msg1.payload.as_json()["result"]["protocolVersion"], 1);

    let msg2 = recv_phoenix_msg(&mut out_rx2)
        .await
        .expect("Expected response for client 2");
    assert_eq!(msg2.event, "jsonrpc");
    assert_eq!(msg2.payload.as_json()["id"], 2);
    assert_eq!(msg2.payload.as_json()["result"]["protocolVersion"], 1);

    // Verify no additional init request was sent to the process by sending another
    // request and checking it's not an init
    let session_new = json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "session/new",
        "params": {
            "cwd": "/tmp",
            "mcpServers": []
        }
    });
    let push_msg = PhxMessage::new("acp:test1", "jsonrpc", session_new)
        .with_ref("3")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &push_msg);

    let next_request = read_json_line(&mut test_stdout).await;
    assert_eq!(
        next_request["method"], "session/new",
        "Next request to process should be session/new, not a duplicate initialize"
    );
}

#[tokio::test]
async fn test_session_resume_rejects_active_session() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let ws_state1 = WsState::new().with_acp_state(state.clone());
    let ws_state2 = WsState::new().with_acp_state(state);

    let (out_tx1, mut out_rx1, in_tx1, in_rx1) = create_fake_phoenix_socket();
    let (out_tx2, mut out_rx2, in_tx2, in_rx2) = create_fake_phoenix_socket();

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx1, in_rx1, ws_state1, uuid::Uuid::new_v4()).await;
    });
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx2, in_rx2, ws_state2, uuid::Uuid::new_v4()).await;
    });

    let join_msg1 = PhxMessage::new("acp:test1", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &join_msg1);
    let reply1 = recv_phoenix_msg(&mut out_rx1)
        .await
        .expect("Expected join reply for client 1");
    assert_eq!(reply1.payload.as_json()["status"], "ok");

    process_started.await.expect("Process failed to start");

    let join_msg2 = PhxMessage::new("acp:test2", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &join_msg2);
    let reply2 = recv_phoenix_msg(&mut out_rx2)
        .await
        .expect("Expected join reply for client 2");
    assert_eq!(reply2.payload.as_json()["status"], "ok");

    let session_new = json!({
        "jsonrpc": "2.0",
        "id": "new_1",
        "method": "session/new",
        "params": {
            "cwd": "/tmp",
            "mcpServers": []
        }
    });
    let push_msg = PhxMessage::new("acp:test1", "jsonrpc", session_new)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &push_msg);

    let new_req = read_json_line(&mut test_stdout).await;
    assert_eq!(new_req["method"], "session/new");
    let new_proxy_id = new_req["id"].clone();
    let new_response = json!({
        "jsonrpc": "2.0",
        "id": new_proxy_id,
        "result": {
            "sessionId": "sess_active"
        }
    });
    write_json_line(&mut test_stdin, &new_response).await;
    let _ = recv_phoenix_msg(&mut out_rx1).await;

    let resume = json!({
        "jsonrpc": "2.0",
        "id": "resume_1",
        "method": "session/resume",
        "params": {
            "sessionId": "sess_active"
        }
    });
    let push_msg = PhxMessage::new("acp:test2", "jsonrpc", resume)
        .with_ref("2")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &push_msg);

    let msg = wait_for_event(&mut out_rx2, "jsonrpc", 250)
        .await
        .expect("Expected session/resume to be rejected");
    let response = msg.payload.as_json();
    assert_eq!(response["id"], "resume_1");
    assert_eq!(response["error"]["code"], -32003);
    assert_eq!(
        response["error"]["message"],
        "Session already has an active connection"
    );
}

#[tokio::test]
async fn test_session_resume_rejects_in_flight_resume_for_inactive_session() {
    let (starter, _test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let ws_state1 = WsState::new().with_acp_state(state.clone());
    let ws_state2 = WsState::new().with_acp_state(state.clone());

    let (out_tx1, mut out_rx1, in_tx1, in_rx1) = create_fake_phoenix_socket();
    let (out_tx2, mut out_rx2, in_tx2, in_rx2) = create_fake_phoenix_socket();

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx1, in_rx1, ws_state1, uuid::Uuid::new_v4()).await;
    });
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx2, in_rx2, ws_state2, uuid::Uuid::new_v4()).await;
    });

    let join_msg1 = PhxMessage::new("acp:test1", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &join_msg1);
    let reply1 = recv_phoenix_msg(&mut out_rx1)
        .await
        .expect("Expected join reply for client 1");
    assert_eq!(reply1.payload.as_json()["status"], "ok");

    process_started.await.expect("Process failed to start");

    let join_msg2 = PhxMessage::new("acp:test2", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &join_msg2);
    let reply2 = recv_phoenix_msg(&mut out_rx2)
        .await
        .expect("Expected join reply for client 2");
    assert_eq!(reply2.payload.as_json()["status"], "ok");

    let process_key = "test_acp:.:v1".to_string();
    let process_state = state
        .processes
        .get(&process_key)
        .expect("Expected process to exist")
        .clone();
    let session_id = "sess_inactive".to_string();
    let session = Arc::new(SessionState::new(process_key));
    process_state
        .insert_session(session_id.clone(), session, None)
        .await;

    let resume1 = json!({
        "jsonrpc": "2.0",
        "id": "resume_1",
        "method": "session/resume",
        "params": {
            "sessionId": session_id
        }
    });
    let push_msg = PhxMessage::new("acp:test1", "jsonrpc", resume1)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &push_msg);

    let first_resume = read_json_line(&mut test_stdout).await;
    assert_eq!(first_resume["method"], "session/resume");

    let resume2 = json!({
        "jsonrpc": "2.0",
        "id": "resume_2",
        "method": "session/resume",
        "params": {
            "sessionId": "sess_inactive"
        }
    });
    let push_msg = PhxMessage::new("acp:test2", "jsonrpc", resume2)
        .with_ref("2")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &push_msg);

    let msg = wait_for_event(&mut out_rx2, "jsonrpc", 250)
        .await
        .expect("Expected second session/resume to be rejected");
    let response = msg.payload.as_json();
    assert_eq!(response["id"], "resume_2");
    assert_eq!(response["error"]["code"], -32003);
    assert_eq!(
        response["error"]["message"],
        "Session already has an active connection"
    );
}

#[tokio::test]
async fn test_late_resume_response_routes_to_reconnected_session() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let ws_state1 = WsState::new().with_acp_state(state.clone());
    let ws_state2 = WsState::new().with_acp_state(state.clone());

    let (out_tx1, mut out_rx1, in_tx1, in_rx1) = create_fake_phoenix_socket();
    let (out_tx2, mut out_rx2, in_tx2, in_rx2) = create_fake_phoenix_socket();

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx1, in_rx1, ws_state1, uuid::Uuid::new_v4()).await;
    });
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx2, in_rx2, ws_state2, uuid::Uuid::new_v4()).await;
    });

    let join_msg1 = PhxMessage::new("acp:test1", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &join_msg1);
    let reply1 = recv_phoenix_msg(&mut out_rx1)
        .await
        .expect("Expected join reply for client 1");
    assert_eq!(reply1.payload.as_json()["status"], "ok");

    process_started.await.expect("Process failed to start");

    let process_key = "test_acp:.:v1".to_string();
    let process_state = state
        .processes
        .get(&process_key)
        .expect("Expected process to exist")
        .clone();
    let session_id = "sess_late_resume".to_string();
    let session = Arc::new(SessionState::new(process_key));
    process_state
        .insert_session(session_id.clone(), session, None)
        .await;

    let resume = json!({
        "jsonrpc": "2.0",
        "id": "resume_1",
        "method": "session/resume",
        "params": {
            "sessionId": session_id
        }
    });
    let push_msg = PhxMessage::new("acp:test1", "jsonrpc", resume)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &push_msg);

    let resume_request = read_json_line(&mut test_stdout).await;
    assert_eq!(resume_request["method"], "session/resume");
    let resume_proxy_id = resume_request["id"].clone();

    drop(in_tx1);
    assert!(
        wait_for_session_channel(&process_state, &session_id, None).await,
        "Expected disconnect cleanup to unmap the session before reconnect"
    );

    let join_msg2 = PhxMessage::new("acp:test2", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &join_msg2);
    let reply2 = recv_phoenix_msg(&mut out_rx2)
        .await
        .expect("Expected join reply for client 2");
    assert_eq!(reply2.payload.as_json()["status"], "ok");

    let load = json!({
        "jsonrpc": "2.0",
        "id": "load_1",
        "method": "_tidewave.ai/session/load",
        "params": {
            "sessionId": "sess_late_resume",
            "latestId": ""
        }
    });
    let push_msg = PhxMessage::new("acp:test2", "jsonrpc", load)
        .with_ref("2")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &push_msg);

    let msg = wait_for_event(&mut out_rx2, "jsonrpc", 250)
        .await
        .expect("Expected Tidewave session/load response");
    let response = msg.payload.as_json();
    assert_eq!(response["id"], "load_1");
    assert_eq!(response["result"]["cancelled"], false);

    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": resume_proxy_id,
            "result": {
                "sessionId": "sess_late_resume"
            }
        }),
    )
    .await;

    let msg = wait_for_event(&mut out_rx2, "jsonrpc", 250)
        .await
        .expect("Expected late session/resume response on reconnected channel");
    let response = msg.payload.as_json();
    assert_eq!(response["id"], "resume_1");
    assert_eq!(response["result"]["sessionId"], "sess_late_resume");
}

#[tokio::test]
async fn test_late_successful_resume_response_does_not_claim_disconnected_channel() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let ws_state1 = WsState::new().with_acp_state(state.clone());
    let ws_state2 = WsState::new().with_acp_state(state.clone());

    let (out_tx1, mut out_rx1, in_tx1, in_rx1) = create_fake_phoenix_socket();
    let (out_tx2, mut out_rx2, in_tx2, in_rx2) = create_fake_phoenix_socket();

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx1, in_rx1, ws_state1, uuid::Uuid::new_v4()).await;
    });
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx2, in_rx2, ws_state2, uuid::Uuid::new_v4()).await;
    });

    let join_msg1 = PhxMessage::new("acp:test1", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &join_msg1);
    let reply1 = recv_phoenix_msg(&mut out_rx1)
        .await
        .expect("Expected join reply for client 1");
    assert_eq!(reply1.payload.as_json()["status"], "ok");

    process_started.await.expect("Process failed to start");

    let process_key = "test_acp:.:v1".to_string();
    let process_state = state
        .processes
        .get(&process_key)
        .expect("Expected process to exist")
        .clone();
    let session_id = "sess_late_successful_resume".to_string();
    let session = Arc::new(SessionState::new(process_key));
    process_state
        .insert_session(session_id.clone(), session, None)
        .await;

    let resume = json!({
        "jsonrpc": "2.0",
        "id": "resume_1",
        "method": "session/resume",
        "params": {
            "sessionId": session_id
        }
    });
    let push_msg = PhxMessage::new("acp:test1", "jsonrpc", resume)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &push_msg);

    let resume_request = read_json_line(&mut test_stdout).await;
    assert_eq!(resume_request["method"], "session/resume");
    let resume_proxy_id = resume_request["id"].clone();

    drop(in_tx1);
    assert!(
        wait_for_session_channel(&process_state, &session_id, None).await,
        "Expected disconnect cleanup to unmap the session before agent response"
    );

    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": resume_proxy_id,
            "result": {
                "sessionId": "sess_late_successful_resume"
            }
        }),
    )
    .await;

    assert!(
        wait_for_inactive_session(&process_state, &session_id).await,
        "Late session/resume success should not re-own the disconnected channel"
    );

    let join_msg2 = PhxMessage::new("acp:test2", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &join_msg2);
    let reply2 = recv_phoenix_msg(&mut out_rx2)
        .await
        .expect("Expected join reply for client 2");
    assert_eq!(reply2.payload.as_json()["status"], "ok");

    let load = json!({
        "jsonrpc": "2.0",
        "id": "load_1",
        "method": "_tidewave.ai/session/load",
        "params": {
            "sessionId": "sess_late_successful_resume",
            "latestId": ""
        }
    });
    let push_msg = PhxMessage::new("acp:test2", "jsonrpc", load)
        .with_ref("2")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &push_msg);

    let mut saw_resume_response = false;
    let mut saw_load_response = false;

    for _ in 0..2 {
        let msg = wait_for_event(&mut out_rx2, "jsonrpc", 250)
            .await
            .expect("Expected buffered resume and Tidewave session/load responses");
        let response = msg.payload.as_json();

        if response["id"] == "resume_1" {
            saw_resume_response = true;
            assert_eq!(
                response["result"]["sessionId"],
                "sess_late_successful_resume"
            );
        }

        if response["id"] == "load_1" {
            saw_load_response = true;
            assert_eq!(response["result"]["cancelled"], false);
        }
    }

    assert!(
        saw_resume_response,
        "Expected buffered session/resume response"
    );
    assert!(saw_load_response, "Expected Tidewave session/load response");
}

#[tokio::test]
async fn test_late_failed_resume_response_does_not_remove_reconnected_session() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let ws_state1 = WsState::new().with_acp_state(state.clone());
    let ws_state2 = WsState::new().with_acp_state(state.clone());

    let (out_tx1, mut out_rx1, in_tx1, in_rx1) = create_fake_phoenix_socket();
    let (out_tx2, mut out_rx2, in_tx2, in_rx2) = create_fake_phoenix_socket();

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx1, in_rx1, ws_state1, uuid::Uuid::new_v4()).await;
    });
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx2, in_rx2, ws_state2, uuid::Uuid::new_v4()).await;
    });

    let join_msg1 = PhxMessage::new("acp:test1", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &join_msg1);
    let reply1 = recv_phoenix_msg(&mut out_rx1)
        .await
        .expect("Expected join reply for client 1");
    assert_eq!(reply1.payload.as_json()["status"], "ok");

    process_started.await.expect("Process failed to start");

    let process_key = "test_acp:.:v1".to_string();
    let process_state = state
        .processes
        .get(&process_key)
        .expect("Expected process to exist")
        .clone();
    let session_id = "sess_failed_late_resume".to_string();
    let session = Arc::new(SessionState::new(process_key));
    process_state
        .insert_session(session_id.clone(), session, None)
        .await;

    let resume = json!({
        "jsonrpc": "2.0",
        "id": "resume_1",
        "method": "session/resume",
        "params": {
            "sessionId": session_id
        }
    });
    let push_msg = PhxMessage::new("acp:test1", "jsonrpc", resume)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &push_msg);

    let resume_request = read_json_line(&mut test_stdout).await;
    assert_eq!(resume_request["method"], "session/resume");
    let resume_proxy_id = resume_request["id"].clone();

    drop(in_tx1);
    assert!(
        wait_for_session_channel(&process_state, &session_id, None).await,
        "Expected disconnect cleanup to unmap the session before reconnect"
    );

    let join_msg2 = PhxMessage::new("acp:test2", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &join_msg2);
    let reply2 = recv_phoenix_msg(&mut out_rx2)
        .await
        .expect("Expected join reply for client 2");
    assert_eq!(reply2.payload.as_json()["status"], "ok");

    let load = json!({
        "jsonrpc": "2.0",
        "id": "load_1",
        "method": "_tidewave.ai/session/load",
        "params": {
            "sessionId": "sess_failed_late_resume",
            "latestId": ""
        }
    });
    let push_msg = PhxMessage::new("acp:test2", "jsonrpc", load)
        .with_ref("2")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &push_msg);

    let msg = wait_for_event(&mut out_rx2, "jsonrpc", 250)
        .await
        .expect("Expected Tidewave session/load response");
    assert_eq!(msg.payload.as_json()["id"], "load_1");

    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": resume_proxy_id,
            "error": {
                "code": -32002,
                "message": "Session not found"
            }
        }),
    )
    .await;

    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "sess_failed_late_resume",
                "update": "still_connected"
            }
        }),
    )
    .await;

    let mut received_update = false;
    for _ in 0..2 {
        let msg = wait_for_event(&mut out_rx2, "jsonrpc", 250)
            .await
            .expect("Expected JSON-RPC message on reconnected channel");
        if msg.payload.as_json()["params"]["update"] == "still_connected" {
            received_update = true;
            break;
        }
    }

    assert!(
        received_update,
        "Expected reconnected session to keep receiving updates"
    );
}

#[tokio::test]
async fn test_failed_resume_keeps_existing_inactive_session() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);
    let ws_state = WsState::new().with_acp_state(state.clone());

    let (out_tx, mut out_rx, in_tx, in_rx) = create_fake_phoenix_socket();

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx, in_rx, ws_state, uuid::Uuid::new_v4()).await;
    });

    let join_msg = PhxMessage::new("acp:test", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &join_msg);
    let reply = recv_phoenix_msg(&mut out_rx)
        .await
        .expect("Expected join reply");
    assert_eq!(reply.payload.as_json()["status"], "ok");

    process_started.await.expect("Process failed to start");

    let process_key = "test_acp:.:v1".to_string();
    let process_state = state
        .processes
        .get(&process_key)
        .expect("Expected process to exist")
        .clone();
    let session_id = "sess_failed_existing_resume".to_string();
    let session = Arc::new(SessionState::new(process_key));
    process_state
        .insert_session(session_id.clone(), session, None)
        .await;

    let resume = json!({
        "jsonrpc": "2.0",
        "id": "resume_1",
        "method": "session/resume",
        "params": {
            "sessionId": session_id
        }
    });
    let push_msg = PhxMessage::new("acp:test", "jsonrpc", resume)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &push_msg);

    let resume_request = read_json_line(&mut test_stdout).await;
    assert_eq!(resume_request["method"], "session/resume");
    let resume_proxy_id = resume_request["id"].clone();

    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": resume_proxy_id,
            "error": {
                "code": -32000,
                "message": "Temporary resume failure"
            }
        }),
    )
    .await;

    let msg = wait_for_event(&mut out_rx, "jsonrpc", 250)
        .await
        .expect("Expected failed resume response");
    assert_eq!(msg.payload.as_json()["id"], "resume_1");
    assert_eq!(
        msg.payload.as_json()["error"]["message"],
        "Temporary resume failure"
    );

    assert!(
        wait_for_inactive_session(&process_state, "sess_failed_existing_resume").await,
        "Failed resume should release, not delete, an existing inactive session"
    );
}

#[tokio::test]
async fn test_session_close_response_removes_lifecycle_lock() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);
    let ws_state = WsState::new().with_acp_state(state.clone());

    let (out_tx, mut out_rx, in_tx, in_rx) = create_fake_phoenix_socket();

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx, in_rx, ws_state, uuid::Uuid::new_v4()).await;
    });

    let join_msg = PhxMessage::new("acp:test", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &join_msg);
    let reply = recv_phoenix_msg(&mut out_rx)
        .await
        .expect("Expected join reply");
    assert_eq!(reply.payload.as_json()["status"], "ok");

    process_started.await.expect("Process failed to start");

    let process_key = "test_acp:.:v1".to_string();
    let process_state = state
        .processes
        .get(&process_key)
        .expect("Expected process to exist")
        .clone();
    let session_id = "sess_close_lock_cleanup".to_string();
    let session = Arc::new(SessionState::new(process_key));
    process_state
        .insert_session(session_id.clone(), session, None)
        .await;
    let _lock = process_state.session_lifecycle_lock(&session_id).await;

    let close = json!({
        "jsonrpc": "2.0",
        "id": "close_1",
        "method": "session/close",
        "params": {
            "sessionId": session_id
        }
    });
    let push_msg = PhxMessage::new("acp:test", "jsonrpc", close)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &push_msg);

    let close_request = read_json_line(&mut test_stdout).await;
    assert_eq!(close_request["method"], "session/close");
    let close_proxy_id = close_request["id"].clone();

    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": close_proxy_id,
            "result": {}
        }),
    )
    .await;

    let msg = wait_for_event(&mut out_rx, "jsonrpc", 250)
        .await
        .expect("Expected session/close response");
    assert_eq!(msg.payload.as_json()["id"], "close_1");
    assert!(process_state
        .session_state("sess_close_lock_cleanup")
        .await
        .is_none());
    assert!(
        !process_state
            .session_lifecycle_locks
            .read()
            .await
            .contains_key("sess_close_lock_cleanup"),
        "Removing a session should also remove its lifecycle lock"
    );
}

#[tokio::test]
async fn test_late_session_new_response_does_not_claim_disconnected_channel() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let ws_state1 = WsState::new().with_acp_state(state.clone());
    let ws_state2 = WsState::new().with_acp_state(state.clone());

    let (out_tx1, mut out_rx1, in_tx1, in_rx1) = create_fake_phoenix_socket();
    let (out_tx2, mut out_rx2, in_tx2, in_rx2) = create_fake_phoenix_socket();

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx1, in_rx1, ws_state1, uuid::Uuid::new_v4()).await;
    });
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx2, in_rx2, ws_state2, uuid::Uuid::new_v4()).await;
    });

    let join_msg1 = PhxMessage::new("acp:test1", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &join_msg1);
    let reply1 = recv_phoenix_msg(&mut out_rx1)
        .await
        .expect("Expected join reply for client 1");
    assert_eq!(reply1.payload.as_json()["status"], "ok");

    process_started.await.expect("Process failed to start");

    let process_key = "test_acp:.:v1".to_string();
    let process_state = state
        .processes
        .get(&process_key)
        .expect("Expected process to exist")
        .clone();

    let session_new = json!({
        "jsonrpc": "2.0",
        "id": "new_1",
        "method": "session/new",
        "params": {
            "cwd": "/tmp",
            "mcpServers": []
        }
    });
    let push_msg = PhxMessage::new("acp:test1", "jsonrpc", session_new)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &push_msg);

    let new_request = read_json_line(&mut test_stdout).await;
    assert_eq!(new_request["method"], "session/new");
    let new_proxy_id = new_request["id"].clone();

    drop(in_tx1);
    assert!(
        wait_for_event(&mut out_rx1, "jsonrpc", 100).await.is_none(),
        "Disconnected client should not receive the late session/new response"
    );

    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": new_proxy_id,
            "result": {
                "sessionId": "sess_late_new"
            }
        }),
    )
    .await;

    assert!(
        wait_for_inactive_session(&process_state, "sess_late_new").await,
        "Late session/new response should keep the session available for reconnect"
    );

    let join_msg2 = PhxMessage::new("acp:test2", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &join_msg2);
    let reply2 = recv_phoenix_msg(&mut out_rx2)
        .await
        .expect("Expected join reply for client 2");
    assert_eq!(reply2.payload.as_json()["status"], "ok");

    let load = json!({
        "jsonrpc": "2.0",
        "id": "load_1",
        "method": "_tidewave.ai/session/load",
        "params": {
            "sessionId": "sess_late_new",
            "latestId": ""
        }
    });
    let push_msg = PhxMessage::new("acp:test2", "jsonrpc", load)
        .with_ref("2")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &push_msg);

    let mut load_response = None;
    for _ in 0..2 {
        let msg = wait_for_event(&mut out_rx2, "jsonrpc", 250)
            .await
            .expect("Expected JSON-RPC message after session/load");
        if msg.payload.as_json()["id"] == "load_1" {
            load_response = Some(msg);
            break;
        }
    }

    let load_response = load_response.expect("Expected Tidewave session/load response");
    let response = load_response.payload.as_json();
    assert_eq!(response["id"], "load_1");
    assert_eq!(response["result"]["cancelled"], false);
}

// agentCapabilities exactly as advertised by claude-agent-acp (>= v0.44.0)
fn claude_agent_capabilities() -> Value {
    json!({
        "loadSession": true,
        "sessionCapabilities": {
            "additionalDirectories": {},
            "close": {},
            "delete": {},
            "fork": {},
            "list": {},
            "resume": {}
        }
    })
}

/// Joins a channel and drives a v1 initialize with the given agentCapabilities.
/// Returns the process state and the socket handles.
async fn setup_initialized_channel(
    state: &AcpChannelState,
    test_stdin: &mut DuplexStream,
    test_stdout: &mut DuplexStream,
    process_started: tokio::sync::oneshot::Receiver<()>,
    agent_capabilities: Value,
) -> (Arc<ProcessState>, TestSocketIn, TestSocketOut) {
    setup_initialized_channel_with(
        state,
        test_stdin,
        test_stdout,
        process_started,
        spawn_opts(),
        "test_acp:.:v1",
        json!({
            "protocolVersion": 1,
            "agentCapabilities": agent_capabilities
        }),
    )
    .await
}

/// Joins a channel with `join_opts` and drives initialize, which the agent
/// answers with `init_result`. The initialize request asks for the
/// `protocolVersion` of `init_result`. Returns the process state and the
/// socket handles.
async fn setup_initialized_channel_with(
    state: &AcpChannelState,
    test_stdin: &mut DuplexStream,
    test_stdout: &mut DuplexStream,
    process_started: tokio::sync::oneshot::Receiver<()>,
    join_opts: Value,
    process_key: &str,
    init_result: Value,
) -> (Arc<ProcessState>, TestSocketIn, TestSocketOut) {
    let ws_state = WsState::new().with_acp_state(state.clone());
    let (out_tx, mut out_rx, in_tx, in_rx) = create_fake_phoenix_socket();

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx, in_rx, ws_state, uuid::Uuid::new_v4()).await;
    });

    let join_msg = PhxMessage::new("acp:test", "phx_join", join_opts)
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &join_msg);
    let reply = recv_phoenix_msg(&mut out_rx)
        .await
        .expect("Expected join reply");
    assert_eq!(reply.payload.as_json()["status"], "ok");

    process_started.await.expect("Process failed to start");

    let process_state = state
        .processes
        .get(process_key)
        .expect("Expected process to exist")
        .clone();

    let init_request = json!({
        "jsonrpc": "2.0",
        "id": 0,
        "method": "initialize",
        "params": { "protocolVersion": init_result["protocolVersion"] }
    });
    let push_msg = PhxMessage::new("acp:test", "jsonrpc", init_request)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &push_msg);

    let init_req = read_json_line(test_stdout).await;
    write_json_line(
        test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": init_req["id"],
            "result": init_result
        }),
    )
    .await;
    let _ = recv_phoenix_msg(&mut out_rx).await;

    (process_state, in_tx, out_rx)
}

/// Sends session/new on an initialized channel and completes it with the
/// given session_id. Leaves the session mapped to the channel.
async fn create_session_on_channel(
    process_state: &ProcessState,
    test_stdin: &mut DuplexStream,
    test_stdout: &mut DuplexStream,
    in_tx: &futures::channel::mpsc::UnboundedSender<
        Result<axum::extract::ws::Message, axum::Error>,
    >,
    out_rx: &mut futures::channel::mpsc::UnboundedReceiver<axum::extract::ws::Message>,
    session_id: &str,
) {
    let session_new = json!({
        "jsonrpc": "2.0",
        "id": "new_1",
        "method": "session/new",
        "params": { "cwd": "/tmp", "mcpServers": [] }
    });
    let push_msg = PhxMessage::new("acp:test", "jsonrpc", session_new)
        .with_ref("3")
        .with_join_ref("j1");
    send_phoenix_msg(in_tx, &push_msg);

    let new_req = read_json_line(test_stdout).await;
    write_json_line(
        test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": new_req["id"],
            "result": { "sessionId": session_id }
        }),
    )
    .await;
    let _ = recv_phoenix_msg(out_rx).await;

    assert!(
        process_state.session_channel(session_id).await.is_some(),
        "Session should be mapped to the channel after session/new"
    );
}

#[tokio::test(start_paused = true)]
async fn test_disconnect_reaps_session_with_close_for_session_capabilities_agent() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let (process_state, in_tx, mut out_rx) = setup_initialized_channel(
        &state,
        &mut test_stdin,
        &mut test_stdout,
        process_started,
        claude_agent_capabilities(),
    )
    .await;
    create_session_on_channel(
        &process_state,
        &mut test_stdin,
        &mut test_stdout,
        &in_tx,
        &mut out_rx,
        "sess_reap_me",
    )
    .await;

    // Disconnect the channel; the 10s grace reaper should send session/close
    // (NOT session/cancel) because claude-agent-acp advertises
    // sessionCapabilities.close.
    drop(in_tx);

    let reap_request = tokio::time::timeout(
        tokio::time::Duration::from_secs(60),
        read_json_line(&mut test_stdout),
    )
    .await
    .expect("Expected the reaper to send a message to the process after the grace period");

    assert_eq!(
        reap_request["method"], "session/close",
        "Reaper must send session/close for agents that support it, got: {}",
        reap_request
    );
    assert_eq!(reap_request["params"]["sessionId"], "sess_reap_me");

    // Session must be removed from the books after the close.
    let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_millis(500);
    loop {
        if process_state.session_state("sess_reap_me").await.is_none() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "Session should be removed from the books after session/close"
        );
        tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
    }
}

#[tokio::test(start_paused = true)]
async fn test_late_session_new_response_reaps_abandoned_session_after_grace() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let (process_state, in_tx, mut out_rx) = setup_initialized_channel(
        &state,
        &mut test_stdin,
        &mut test_stdout,
        process_started,
        claude_agent_capabilities(),
    )
    .await;

    // Send session/new, then disconnect BEFORE the agent responds. The
    // channel's disconnect cleanup finds no session to unmap (it doesn't
    // exist yet), so only the late-response path can reap it.
    let session_new = json!({
        "jsonrpc": "2.0",
        "id": "new_1",
        "method": "session/new",
        "params": { "cwd": "/tmp", "mcpServers": [] }
    });
    let push_msg = PhxMessage::new("acp:test", "jsonrpc", session_new)
        .with_ref("3")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &push_msg);

    let new_req = read_json_line(&mut test_stdout).await;
    assert_eq!(new_req["method"], "session/new");

    drop(in_tx);
    assert!(
        wait_for_event(&mut out_rx, "jsonrpc", 100).await.is_none(),
        "Disconnected client should not receive the late session/new response"
    );

    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": new_req["id"],
            "result": { "sessionId": "sess_late_reap" }
        }),
    )
    .await;

    assert!(
        wait_for_inactive_session(&process_state, "sess_late_reap").await,
        "Late session/new response should register the session as inactive"
    );

    // Nobody reclaims the session, so after the grace period the proxy must
    // send session/close instead of leaking the agent-side session forever.
    let reap_request = tokio::time::timeout(
        tokio::time::Duration::from_secs(60),
        read_json_line(&mut test_stdout),
    )
    .await
    .expect("Expected the reaper to close the abandoned late-response session");

    assert_eq!(
        reap_request["method"], "session/close",
        "Reaper must close the abandoned session, got: {}",
        reap_request
    );
    assert_eq!(reap_request["params"]["sessionId"], "sess_late_reap");

    let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_millis(500);
    loop {
        if process_state
            .session_state("sess_late_reap")
            .await
            .is_none()
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "Session should be removed from the books after session/close"
        );
        tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn test_same_session_id_routes_within_each_process() {
    let (starter, mut processes_rx) = create_multi_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let ws_state1 = WsState::new().with_acp_state(state.clone());
    let ws_state2 = WsState::new().with_acp_state(state);

    let (out_tx1, mut out_rx1, in_tx1, in_rx1) = create_fake_phoenix_socket();
    let (out_tx2, mut out_rx2, in_tx2, in_rx2) = create_fake_phoenix_socket();

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx1, in_rx1, ws_state1, uuid::Uuid::new_v4()).await;
    });
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx2, in_rx2, ws_state2, uuid::Uuid::new_v4()).await;
    });

    let join_msg1 = PhxMessage::new("acp:test1", "phx_join", spawn_opts_with_command("agent_a"))
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &join_msg1);
    let reply1 = recv_phoenix_msg(&mut out_rx1)
        .await
        .expect("Expected join reply for client 1");
    assert_eq!(reply1.payload.as_json()["status"], "ok");
    let mut process_a = processes_rx.recv().await.expect("Expected agent_a process");
    assert_eq!(process_a.command, "agent_a");

    let join_msg2 = PhxMessage::new("acp:test2", "phx_join", spawn_opts_with_command("agent_b"))
        .with_ref("1")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &join_msg2);
    let reply2 = recv_phoenix_msg(&mut out_rx2)
        .await
        .expect("Expected join reply for client 2");
    assert_eq!(reply2.payload.as_json()["status"], "ok");
    let mut process_b = processes_rx.recv().await.expect("Expected agent_b process");
    assert_eq!(process_b.command, "agent_b");

    let session_new = json!({
        "jsonrpc": "2.0",
        "id": "new_a",
        "method": "session/new",
        "params": {
            "cwd": "/tmp",
            "mcpServers": []
        }
    });
    let push_msg = PhxMessage::new("acp:test1", "jsonrpc", session_new)
        .with_ref("2")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &push_msg);
    let new_req = read_json_line(&mut process_a.stdout).await;
    let new_proxy_id = new_req["id"].clone();
    write_json_line(
        &mut process_a.stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": new_proxy_id,
            "result": {
                "sessionId": "sess_shared"
            }
        }),
    )
    .await;
    let _ = recv_phoenix_msg(&mut out_rx1).await;

    let session_new = json!({
        "jsonrpc": "2.0",
        "id": "new_b",
        "method": "session/new",
        "params": {
            "cwd": "/tmp",
            "mcpServers": []
        }
    });
    let push_msg = PhxMessage::new("acp:test2", "jsonrpc", session_new)
        .with_ref("2")
        .with_join_ref("j2");
    send_phoenix_msg(&in_tx2, &push_msg);
    let new_req = read_json_line(&mut process_b.stdout).await;
    let new_proxy_id = new_req["id"].clone();
    write_json_line(
        &mut process_b.stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": new_proxy_id,
            "result": {
                "sessionId": "sess_shared"
            }
        }),
    )
    .await;
    let _ = recv_phoenix_msg(&mut out_rx2).await;

    write_json_line(
        &mut process_a.stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "sess_shared",
                "update": "from_a"
            }
        }),
    )
    .await;

    let msg = wait_for_event(&mut out_rx1, "jsonrpc", 250)
        .await
        .expect("Expected client 1 to receive agent_a update");
    assert_eq!(msg.payload.as_json()["params"]["update"], "from_a");
    assert!(
        wait_for_event(&mut out_rx2, "jsonrpc", 100).await.is_none(),
        "client 2 should not receive agent_a update"
    );

    write_json_line(
        &mut process_b.stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "sess_shared",
                "update": "from_b"
            }
        }),
    )
    .await;

    let msg = wait_for_event(&mut out_rx2, "jsonrpc", 250)
        .await
        .expect("Expected client 2 to receive agent_b update");
    assert_eq!(msg.payload.as_json()["params"]["update"], "from_b");
}

// ============================================================================
// ACP v2
// ============================================================================

/// A process uses the version negotiated by its first initialize, so v1 and
/// v2 clients of the same agent get separate processes, and initialize must
/// request the version the channel joined with.
#[tokio::test]
async fn test_protocol_version_separates_processes() {
    let (starter, mut processes_rx) = create_multi_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let (out_tx1, mut out_rx1, in_tx1, in_rx1) = create_fake_phoenix_socket();
    let (out_tx2, mut out_rx2, in_tx2, in_rx2) = create_fake_phoenix_socket();
    let ws_state1 = WsState::new().with_acp_state(state.clone());
    let ws_state2 = WsState::new().with_acp_state(state.clone());

    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx1, in_rx1, ws_state1, uuid::Uuid::new_v4()).await;
    });
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx2, in_rx2, ws_state2, uuid::Uuid::new_v4()).await;
    });

    let join_v1 = PhxMessage::new("acp:test", "phx_join", spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx1, &join_v1);
    let reply = recv_phoenix_msg(&mut out_rx1)
        .await
        .expect("Expected join reply");
    assert_eq!(reply.payload.as_json()["status"], "ok");
    let mut process_v1 = processes_rx.recv().await.expect("Expected v1 process");

    let join_v2 = PhxMessage::new("acp:test", "phx_join", v2_spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx2, &join_v2);
    let reply = recv_phoenix_msg(&mut out_rx2)
        .await
        .expect("Expected join reply");
    assert_eq!(reply.payload.as_json()["status"], "ok");
    let mut process_v2 = processes_rx.recv().await.expect("Expected v2 process");

    assert!(state.processes.contains_key("test_acp:.:v1"));
    assert!(state.processes.contains_key("test_acp:.:v2"));

    // An initialize for another version than the channel's is rejected
    // without reaching the agent.
    send_jsonrpc(
        &in_tx2,
        json!({
            "jsonrpc": "2.0",
            "id": "init_wrong",
            "method": "initialize",
            "params": { "protocolVersion": 1 }
        }),
    );
    let response = recv_jsonrpc(&mut out_rx2).await;
    assert_eq!(response["id"], "init_wrong");
    assert_eq!(response["error"]["code"], -32602);
    assert!(
        tokio::time::timeout(
            tokio::time::Duration::from_millis(100),
            read_json_line(&mut process_v2.stdout)
        )
        .await
        .is_err(),
        "A mismatched initialize must not reach the agent"
    );

    send_jsonrpc(
        &in_tx2,
        json!({
            "jsonrpc": "2.0",
            "id": "init_v2",
            "method": "initialize",
            "params": { "protocolVersion": 2 }
        }),
    );
    let init_req = read_json_line(&mut process_v2.stdout).await;
    assert_eq!(init_req["params"]["protocolVersion"], 2);
    write_json_line(
        &mut process_v2.stdin,
        &json!({ "jsonrpc": "2.0", "id": init_req["id"], "result": v2_init_result() }),
    )
    .await;
    let response = recv_jsonrpc(&mut out_rx2).await;
    assert_eq!(response["id"], "init_v2");
    assert_eq!(response["result"]["protocolVersion"], 2);

    // The v1 client gets its own initialize, not the cached v2 response.
    send_jsonrpc(
        &in_tx1,
        json!({
            "jsonrpc": "2.0",
            "id": "init_v1",
            "method": "initialize",
            "params": { "protocolVersion": 1 }
        }),
    );
    let init_req = read_json_line(&mut process_v1.stdout).await;
    assert_eq!(init_req["params"]["protocolVersion"], 1);
}

#[tokio::test(start_paused = true)]
async fn test_disconnect_reaps_v2_session_with_close() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let (process_state, in_tx, mut out_rx) = setup_initialized_channel_with(
        &state,
        &mut test_stdin,
        &mut test_stdout,
        process_started,
        v2_spawn_opts(),
        "test_acp:.:v2",
        v2_init_result(),
    )
    .await;

    let capabilities = process_state
        .init_state
        .capabilities()
        .await
        .expect("Expected init to be complete");
    assert!(capabilities.supports_resuming);
    assert!(capabilities.supports_session_close);

    create_session_on_channel(
        &process_state,
        &mut test_stdin,
        &mut test_stdout,
        &in_tx,
        &mut out_rx,
        "sess_v2",
    )
    .await;

    drop(in_tx);

    let reap_request = tokio::time::timeout(
        tokio::time::Duration::from_secs(60),
        read_json_line(&mut test_stdout),
    )
    .await
    .expect("Expected the reaper to send a message to the process after the grace period");

    assert_eq!(
        reap_request["method"], "session/close",
        "v2 agents support session/close through capabilities.session, got: {}",
        reap_request
    );
    assert_eq!(reap_request["params"]["sessionId"], "sess_v2");
}

/// Child sessions carry their own sessionId. The proxy buffers and routes
/// their messages with the root session, also for nested children, and
/// replays them when a client reconnects.
#[tokio::test]
async fn test_subagent_messages_route_and_replay_with_root_session() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let (process_state, in_tx, mut out_rx) = setup_initialized_channel_with(
        &state,
        &mut test_stdin,
        &mut test_stdout,
        process_started,
        v2_spawn_opts(),
        "test_acp:.:v2",
        v2_init_result(),
    )
    .await;
    create_session_on_channel(
        &process_state,
        &mut test_stdin,
        &mut test_stdout,
        &in_tx,
        &mut out_rx,
        "sess_root",
    )
    .await;

    let agent_messages = [
        json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "sess_root",
                "update": { "sessionUpdate": "subagent_update", "sessionId": "sess_child" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "sess_child",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "messageId": "msg_1",
                    "content": { "type": "text", "text": "Exploring" }
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "sess_child",
                "update": { "sessionUpdate": "subagent_update", "sessionId": "sess_grandchild" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 41,
            "method": "session/request_permission",
            "params": { "sessionId": "sess_grandchild", "title": "Run tests" }
        }),
    ];

    for message in &agent_messages {
        write_json_line(&mut test_stdin, message).await;
        let received = recv_jsonrpc(&mut out_rx).await;
        assert_eq!(
            received["params"]["sessionId"],
            message["params"]["sessionId"]
        );
    }

    assert_eq!(
        process_state.root_session_id("sess_child").await,
        "sess_root"
    );
    assert_eq!(
        process_state.root_session_id("sess_grandchild").await,
        "sess_root"
    );

    // Reconnect: the new channel loads the root session and receives the
    // buffered child messages in order.
    drop(in_tx);
    assert!(wait_for_inactive_session(&process_state, "sess_root").await);

    let ws_state = WsState::new().with_acp_state(state.clone());
    let (out_tx, mut out_rx, in_tx, in_rx) = create_fake_phoenix_socket();
    tokio::spawn(async move {
        unit_testable_ws_handler(out_tx, in_rx, ws_state, uuid::Uuid::new_v4()).await;
    });
    let join_msg = PhxMessage::new("acp:test", "phx_join", v2_spawn_opts())
        .with_ref("1")
        .with_join_ref("j1");
    send_phoenix_msg(&in_tx, &join_msg);
    let reply = recv_phoenix_msg(&mut out_rx)
        .await
        .expect("Expected join reply");
    assert_eq!(reply.payload.as_json()["status"], "ok");

    send_jsonrpc(
        &in_tx,
        json!({
            "jsonrpc": "2.0",
            "id": "load_1",
            "method": "_tidewave.ai/session/load",
            "params": { "sessionId": "sess_root", "latestId": "" }
        }),
    );

    for message in &agent_messages {
        let replayed = recv_jsonrpc(&mut out_rx).await;
        assert_eq!(
            replayed["params"]["sessionId"],
            message["params"]["sessionId"]
        );
        assert_eq!(replayed["method"], message["method"]);
    }
    let load_response = recv_jsonrpc(&mut out_rx).await;
    assert_eq!(load_response["id"], "load_1");
    assert!(load_response["error"].is_null());

    // Closing the root session forgets its children.
    send_jsonrpc(
        &in_tx,
        json!({
            "jsonrpc": "2.0",
            "id": "close_1",
            "method": "session/close",
            "params": { "sessionId": "sess_root" }
        }),
    );
    let close_req = read_json_line(&mut test_stdout).await;
    assert_eq!(close_req["method"], "session/close");
    write_json_line(
        &mut test_stdin,
        &json!({ "jsonrpc": "2.0", "id": close_req["id"], "result": {} }),
    )
    .await;
    let close_response = recv_jsonrpc(&mut out_rx).await;
    assert_eq!(close_response["id"], "close_1");

    let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_millis(500);
    while process_state.root_session_id("sess_child").await != "sess_child" {
        assert!(
            tokio::time::Instant::now() < deadline,
            "Child sessions should be forgotten when the root session closes"
        );
        tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
    }
}

/// The agent withdraws a pending session-scoped request with
/// `$/cancel_request`, which has no sessionId. The proxy buffers and routes
/// it with the request's session. A cancel for an answered request falls
/// back to the previous behavior and goes to every client unbuffered.
#[tokio::test]
async fn test_agent_cancel_request_routes_with_request_session() {
    let (starter, mut test_stdin, mut test_stdout, process_started) = create_fake_process_starter();
    let state = AcpChannelState::with_process_starter(starter);

    let (process_state, in_tx, mut out_rx) = setup_initialized_channel_with(
        &state,
        &mut test_stdin,
        &mut test_stdout,
        process_started,
        v2_spawn_opts(),
        "test_acp:.:v2",
        v2_init_result(),
    )
    .await;
    create_session_on_channel(
        &process_state,
        &mut test_stdin,
        &mut test_stdout,
        &in_tx,
        &mut out_rx,
        "sess_1",
    )
    .await;

    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": "perm_1",
            "method": "session/request_permission",
            "params": { "sessionId": "sess_1", "title": "Edit file" }
        }),
    )
    .await;
    let request = recv_jsonrpc(&mut out_rx).await;
    assert_eq!(request["id"], "perm_1");

    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "$/cancel_request",
            "params": { "requestId": "perm_1" }
        }),
    )
    .await;
    let cancel = recv_jsonrpc(&mut out_rx).await;
    assert_eq!(cancel["method"], "$/cancel_request");
    assert_eq!(cancel["params"]["requestId"], "perm_1");
    assert!(
        cancel["params"]["_meta"]["tidewave.ai/notificationId"].is_string(),
        "A routed cancel is buffered with a notification ID, got: {}",
        cancel
    );

    let session_state = process_state.session_state("sess_1").await.unwrap();
    let buffered: Vec<Value> = session_state
        .message_buffer
        .read()
        .await
        .iter()
        .map(|buffered| serde_json::to_value(&buffered.message).unwrap())
        .collect();
    let methods: Vec<&Value> = buffered.iter().map(|message| &message["method"]).collect();
    assert_eq!(
        methods,
        vec!["session/request_permission", "$/cancel_request"],
        "The cancel must be buffered after the request it withdraws"
    );
    assert!(process_state.pending_agent_requests.is_empty());

    // A request the client answered is no longer pending.
    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": "perm_2",
            "method": "session/request_permission",
            "params": { "sessionId": "sess_1", "title": "Run command" }
        }),
    )
    .await;
    let request = recv_jsonrpc(&mut out_rx).await;
    assert_eq!(request["id"], "perm_2");

    send_jsonrpc(
        &in_tx,
        json!({
            "jsonrpc": "2.0",
            "id": "perm_2",
            "result": { "outcome": { "outcome": "cancelled" } }
        }),
    );
    let forwarded = read_json_line(&mut test_stdout).await;
    assert_eq!(forwarded["id"], "perm_2");
    assert!(process_state.pending_agent_requests.is_empty());

    write_json_line(
        &mut test_stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "$/cancel_request",
            "params": { "requestId": "perm_2" }
        }),
    )
    .await;
    let cancel = recv_jsonrpc(&mut out_rx).await;
    assert_eq!(cancel["params"]["requestId"], "perm_2");
    assert!(cancel["params"]["_meta"].is_null());
    assert_eq!(session_state.message_buffer.read().await.len(), 3);
}

// ============================================================================
// Helpers
// ============================================================================

struct FakeProcess {
    command: String,
    stdin: DuplexStream,
    stdout: DuplexStream,
}

/// Creates a fake process starter that returns duplex stream pairs
fn create_fake_process_starter() -> (
    ProcessStarterFn,
    DuplexStream,
    DuplexStream,
    tokio::sync::oneshot::Receiver<()>,
) {
    use tokio::sync::Mutex;

    // Create paired streams for stdin
    let (process_stdin, test_stdin) = tokio::io::duplex(8192);
    let process_stdin = Arc::new(Mutex::new(Some(process_stdin)));

    // Create paired streams for stdout
    let (test_stdout, process_stdout) = tokio::io::duplex(8192);
    let process_stdout = Arc::new(Mutex::new(Some(process_stdout)));

    // Channel to signal when process starts
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let started_tx = Arc::new(Mutex::new(Some(started_tx)));

    let starter: ProcessStarterFn = Arc::new(move |_spawn_opts: TidewaveSpawnOptions| {
        let process_stdin = process_stdin.clone();
        let process_stdout = process_stdout.clone();
        let started_tx = started_tx.clone();

        Box::pin(async move {
            let stdin = process_stdin
                .lock()
                .await
                .take()
                .expect("process already started");
            let stdout = process_stdout
                .lock()
                .await
                .take()
                .expect("process already started");

            // Signal that process has started
            if let Some(tx) = started_tx.lock().await.take() {
                let _ = tx.send(());
            }

            // Create stderr (unused)
            let (stderr_write, stderr_read) = tokio::io::duplex(1024);
            drop(stderr_write);

            Ok::<ProcessIo, anyhow::Error>((
                Box::new(stdout),
                Box::new(BufReader::new(stdin)),
                Box::new(BufReader::new(stderr_read)),
                None,
            ))
        })
    });

    (starter, test_stdin, test_stdout, started_rx)
}

fn create_multi_process_starter() -> (ProcessStarterFn, mpsc::UnboundedReceiver<FakeProcess>) {
    let (process_tx, process_rx) = mpsc::unbounded_channel();

    let starter: ProcessStarterFn = Arc::new(move |spawn_opts: TidewaveSpawnOptions| {
        let process_tx = process_tx.clone();

        Box::pin(async move {
            let (process_stdin, test_stdin) = tokio::io::duplex(8192);
            let (test_stdout, process_stdout) = tokio::io::duplex(8192);

            process_tx
                .send(FakeProcess {
                    command: spawn_opts.command,
                    stdin: test_stdin,
                    stdout: test_stdout,
                })
                .expect("Failed to send fake process handles");

            let (stderr_write, stderr_read) = tokio::io::duplex(1024);
            drop(stderr_write);

            Ok::<ProcessIo, anyhow::Error>((
                Box::new(process_stdout),
                Box::new(BufReader::new(process_stdin)),
                Box::new(BufReader::new(stderr_read)),
                None,
            ))
        })
    });

    (starter, process_rx)
}

/// Reads a JSON line from a stream (expects newline-terminated JSON)
async fn read_json_line(stream: &mut DuplexStream) -> Value {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .await
        .expect("Failed to read line");
    serde_json::from_str(&line).expect("Failed to parse JSON")
}

/// Writes a JSON value to a stream with a trailing newline and flushes
async fn write_json_line(stream: &mut DuplexStream, value: &Value) {
    stream
        .write_all(value.to_string().as_bytes())
        .await
        .expect("Failed to write JSON");
    stream
        .write_all(b"\n")
        .await
        .expect("Failed to write newline");
    stream.flush().await.expect("Failed to flush");
}

async fn wait_for_session_channel(
    process_state: &ProcessState,
    session_id: &str,
    expected: Option<ChannelId>,
) -> bool {
    let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_millis(500);

    loop {
        if process_state.session_channel(session_id).await == expected {
            return true;
        }

        if tokio::time::Instant::now() >= deadline {
            return false;
        }

        tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
    }
}

async fn wait_for_inactive_session(process_state: &ProcessState, session_id: &str) -> bool {
    let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_millis(500);

    loop {
        if process_state.session_state(session_id).await.is_some()
            && process_state.session_channel(session_id).await.is_none()
        {
            return true;
        }

        if tokio::time::Instant::now() >= deadline {
            return false;
        }

        tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
    }
}

type TestSocketIn =
    futures::channel::mpsc::UnboundedSender<Result<axum::extract::ws::Message, axum::Error>>;
type TestSocketOut = futures::channel::mpsc::UnboundedReceiver<axum::extract::ws::Message>;

/// Helper to create spawn options for channel join
fn spawn_opts() -> Value {
    spawn_opts_with_command("test_acp")
}

fn v2_spawn_opts() -> Value {
    json!({
        "command": "test_acp",
        "env": {},
        "cwd": ".",
        "protocol_version": 2
    })
}

/// A v2 initialize result with the session baseline.
fn v2_init_result() -> Value {
    json!({
        "protocolVersion": 2,
        "info": { "name": "test-agent", "version": "1.0.0" },
        "capabilities": { "session": {} }
    })
}

/// Sends a JSON-RPC message on a channel joined as `acp:test` with join ref `j1`.
fn send_jsonrpc(in_tx: &TestSocketIn, payload: Value) {
    let push_msg = PhxMessage::new("acp:test", "jsonrpc", payload)
        .with_ref("9")
        .with_join_ref("j1");
    send_phoenix_msg(in_tx, &push_msg);
}

/// Receives the next JSON-RPC message pushed to a channel.
async fn recv_jsonrpc(out_rx: &mut TestSocketOut) -> Value {
    wait_for_event(out_rx, "jsonrpc", 500)
        .await
        .expect("Expected a jsonrpc message")
        .payload
        .into_json()
}

fn spawn_opts_with_command(command: &str) -> Value {
    json!({
        "command": command,
        "env": {},
        "cwd": "."
    })
}
