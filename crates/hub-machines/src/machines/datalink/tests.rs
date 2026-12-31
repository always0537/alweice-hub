use std::time::Duration;

use hub_base::API_VERSION;
use hub_ssh::SshError;
use serde_json::json;

use super::super::tests::{
    Call, Harness, fake_forward, harness, harness_with_data_links, m1, row, status_json,
};
use super::*;
use crate::machines::Reason;
use crate::testing::remote::{Answer, FakeRemote, serve};

const LOCAL_VERSION: &str = "9.9.9";

fn links(h: &Harness) -> DataLinks {
    DataLinks::new(h.machines.clone(), LOCAL_VERSION.to_string())
}

async fn connected_with_api(h: &mut Harness, api: u32) {
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&m1()).await });
    let _forward = h.up_to_forward(4100).await;
    h.after_forward(&status_json(Some("hub-m1"), json!(true), false), "t", api)
        .await;
    task.await.unwrap();
}

async fn until_no_data_link(h: &Harness) {
    while h.machines.data_port(&m1()).is_some() {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)]
async fn an_updating_machine_is_updating_though_its_route_is_up() {
    let mut h = harness(vec![row("m1", 1)]);
    let _forward = h.updating().await;
    assert!(matches!(h.machines.route(&m1()), Route::Up { .. }));
    assert_eq!(
        links(&h).client(&m1()).await.unwrap_err(),
        LinkError::Updating
    );
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn an_offline_or_unknown_machine_is_offline() {
    let mut h = harness(vec![row("m1", 1)]);
    let links = links(&h);
    assert_eq!(
        links.client(&m1()).await.unwrap_err(),
        LinkError::MachineOffline
    );
    assert_eq!(
        links.client(&"nope".to_string()).await.unwrap_err(),
        LinkError::MachineOffline
    );
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn an_older_remote_needs_this_version() {
    let mut h = harness(vec![row("m1", 1)]);
    connected_with_api(&mut h, API_VERSION - 1).await;
    assert_eq!(
        links(&h).client(&m1()).await.unwrap_err(),
        LinkError::Incompatible {
            need: LOCAL_VERSION.to_string(),
            older: m1(),
        }
    );
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn a_newer_remote_needs_this_machine_updated_to_its_version() {
    let mut h = harness(vec![row("m1", 1)]);
    connected_with_api(&mut h, API_VERSION + 1).await;
    assert_eq!(
        links(&h).client(&m1()).await.unwrap_err(),
        LinkError::Incompatible {
            need: "0.8.0".to_string(),
            older: LOCAL.to_string(),
        }
    );
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn the_client_goes_through_the_open_data_link() {
    let mut h = harness_with_data_links(vec![row("m1", 1)]);
    let (_forward, _data) = h.connected_with_data("m1", "hub-m1").await;
    let client = links(&h).client(&m1()).await.unwrap();
    assert_eq!(client.local_port(), 5100);
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn a_data_link_that_ended_is_opened_again_by_the_next_client() {
    let mut h = harness_with_data_links(vec![row("m1", 1)]);
    let (_forward, data) = h.connected_with_data("m1", "hub-m1").await;
    data.end.send(SshError::Timeout).unwrap();
    until_no_data_link(&h).await;
    assert_eq!(h.view("m1").state, MachineState::Connected);
    assert!(
        h.log_text()
            .contains("The data link of machine box-m1 ended: "),
        "{}",
        h.log_text()
    );
    tokio::time::sleep(Duration::from_secs(3600)).await;
    h.no_more_calls();

    let links = links(&h);
    let task = tokio::spawn(async move { links.client(&m1()).await });
    match h.next().await {
        Call::Forward { port, cmd, reply } => {
            assert_eq!(port, 7800);
            assert_eq!(cmd, RemoteKind::Linux.data_hold().to_ssh_arg());
            let (forward, _control) = fake_forward(5200);
            let _ = reply.send(Ok(forward));
            let client = task.await.unwrap().unwrap();
            assert_eq!(client.local_port(), 5200);
        }
        other => panic!("expected the data link, got {other:?}"),
    }
    assert_eq!(h.machines.data_port(&m1()), Some(5200));
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn a_data_link_that_does_not_open_again_is_a_tunnel_error() {
    let mut h = harness_with_data_links(vec![row("m1", 1)]);
    let (_forward, data) = h.connected_with_data("m1", "hub-m1").await;
    data.end.send(SshError::Timeout).unwrap();
    until_no_data_link(&h).await;
    let links = links(&h);
    let task = tokio::spawn(async move { links.client(&m1()).await });
    match h.next().await {
        Call::Forward { reply, .. } => {
            let _ = reply.send(Err(SshError::Timeout));
        }
        other => panic!("expected the data link, got {other:?}"),
    }
    assert_eq!(
        task.await.unwrap().unwrap_err(),
        LinkError::Tunnel(SshError::Timeout.to_string())
    );
    assert_eq!(h.view("m1").state, MachineState::Connected);
    assert_eq!(h.machines.data_port(&m1()), None);
}

#[tokio::test(start_paused = true)]
async fn a_data_link_not_opened_when_connecting_is_opened_by_the_client() {
    let mut h = harness_with_data_links(vec![row("m1", 1)]);
    let machines = h.machines.clone();
    let task = tokio::spawn(async move { machines.connect(&m1()).await });
    let _forward = h.up_to_forward(4100).await;
    h.after_forward(
        &status_json(Some("hub-m1"), json!(true), false),
        "t",
        API_VERSION,
    )
    .await;
    match h.next().await {
        Call::Forward { reply, .. } => {
            let _ = reply.send(Err(SshError::Timeout));
        }
        other => panic!("expected the data link, got {other:?}"),
    }
    task.await.unwrap();
    let links = links(&h);
    let task = tokio::spawn(async move { links.client(&m1()).await });
    let mut data = h.data_forward(5300).await;
    assert_eq!(task.await.unwrap().unwrap().local_port(), 5300);
    h.machines
        .disconnect(&m1(), crate::machines::Reason::Disconnected)
        .await;
    data.wait_closed().await;
}

#[tokio::test(start_paused = true)]
async fn two_clients_at_once_open_one_data_link() {
    let mut h = harness_with_data_links(vec![row("m1", 1)]);
    let (_forward, data) = h.connected_with_data("m1", "hub-m1").await;
    data.end.send(SshError::Timeout).unwrap();
    until_no_data_link(&h).await;
    let links = links(&h);
    let (a, b) = (links.clone(), links.clone());
    let first = tokio::spawn(async move { a.client(&m1()).await });
    let second = tokio::spawn(async move { b.client(&m1()).await });
    let _control = h.data_forward(5400).await;
    let (first, second) = (first.await.unwrap(), second.await.unwrap());
    assert_eq!(first.unwrap().local_port(), 5400);
    assert_eq!(second.unwrap().local_port(), 5400);
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn a_data_link_opened_for_an_old_connection_is_closed() {
    let mut h = harness_with_data_links(vec![row("m1", 1)]);
    let (_forward, data) = h.connected_with_data("m1", "hub-m1").await;
    data.end.send(SshError::Timeout).unwrap();
    until_no_data_link(&h).await;
    let links = links(&h);
    let task = tokio::spawn(async move { links.client(&m1()).await });
    let reply = match h.next().await {
        Call::Forward { reply, .. } => reply,
        other => panic!("expected the data link, got {other:?}"),
    };
    h.machines
        .disconnect(&m1(), crate::machines::Reason::Disconnected)
        .await;
    let (_again, _again_data) = h.connected_with_data("m1", "hub-m1").await;
    let (late, mut late_control) = fake_forward(5500);
    let _ = reply.send(Ok(late));
    assert_eq!(
        task.await.unwrap().unwrap_err(),
        LinkError::Tunnel("the machine reconnected".to_string())
    );
    late_control.wait_closed().await;
    assert_eq!(h.machines.data_port(&m1()), Some(5100));
}

const HASH: &str = "/api/files/transfer/hash";
const WRITE: &str = "/api/files/transfer/write";

async fn answering(first: u16) -> (Harness, FakeRemote) {
    let remote = serve(move |_, before| {
        if before == 0 && first != 200 {
            Answer::json(first, r#"{"error":{"code":"UNAUTHORIZED","message":"no"}}"#)
        } else {
            Answer::json(200, r#"{"hash":"abc"}"#)
        }
    })
    .await;
    let h = harness(vec![row("m1", 1)]);
    h.connect_to("m1", &remote).await;
    (h, remote)
}

fn hashed(remote: &FakeRemote) -> (u16, Vec<u8>, u16) {
    (200, br#"{"hash":"abc"}"#.to_vec(), remote.port)
}

#[tokio::test]
async fn the_client_sends_the_machines_token_and_nothing_of_this_core() {
    let (h, remote) = answering(200).await;
    let asked = json!({"path": "~/a.txt"});
    let links = links(&h);
    let answer = links.request_for_test("m1", "POST", HASH, Some(asked.clone()));
    assert_eq!(answer.await, Ok(hashed(&remote)));
    let seen = remote.seen_at(HASH);
    assert_eq!(seen.len(), 1, "{seen:?}");
    let seen = &seen[0];
    assert_eq!(seen.method, "POST");
    let bearer = format!("Bearer {}", remote.token);
    assert_eq!(seen.header("authorization"), Some(bearer.as_str()));
    assert_eq!(seen.header("x-alweice-via"), Some("browser"));
    let host = format!("127.0.0.1:{}", remote.port);
    assert_eq!(seen.header("host"), Some(host.as_str()));
    assert_eq!(seen.header("content-type"), Some("application/json"));
    assert_eq!(seen.header("cookie"), None);
    assert_eq!(seen.header("origin"), None);
    assert_eq!(serde_json::from_str::<Value>(&seen.body).unwrap(), asked);
}

#[tokio::test]
async fn a_new_remote_token_is_read_and_the_request_sent_again() {
    let (h, remote) = answering(401).await;
    h.machines.set_token_for_test(&m1(), "new");
    let body = Some(json!({"path": "~/a.txt"}));
    let links = links(&h);
    let answer = links.request_for_test("m1", "POST", HASH, body);
    assert_eq!(answer.await, Ok(hashed(&remote)));
    let seen = remote.seen_at(HASH);
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[1].header("authorization"), Some("Bearer new"));
    assert_eq!(seen[1].body, seen[0].body);
    assert_eq!(h.view("m1").state, MachineState::Connected);
}

#[tokio::test]
async fn a_token_that_cannot_be_read_again_takes_the_machine_offline() {
    let (h, remote) = answering(401).await;
    let answer = links(&h).request_for_test("m1", "GET", HASH, None).await;
    assert_eq!(answer, Err("Offline".to_string()));
    assert_eq!(remote.seen_at(HASH).len(), 1);
    let view = h.view("m1");
    let offline = (MachineState::Offline, Some(Reason::HubMissing));
    assert_eq!((view.state, view.reason), offline);
}

fn content() -> Vec<u8> {
    (0..200 * 1024).map(|i| b'a' + (i % 26) as u8).collect()
}

#[tokio::test]
async fn a_streamed_body_goes_out_whole_with_its_length() {
    let (h, remote) = answering(200).await;
    let path = format!("{WRITE}?path=%7E%2Fa.txt");
    let links = links(&h);
    let answer = links.stream_for_test("m1", "PUT", &path, content()).await;
    assert_eq!(answer, Ok(hashed(&remote)));
    let seen = remote.seen_at(WRITE);
    assert_eq!(seen.len(), 1);
    let seen = &seen[0];
    assert_eq!(seen.method, "PUT");
    assert_eq!(seen.query.as_deref(), Some("path=%7E%2Fa.txt"));
    assert_eq!(seen.header("content-length"), Some("204800"));
    assert!(seen.body.as_bytes() == content());
    assert_eq!(seen.header("x-alweice-upload"), Some("1"));
    let octets = Some("application/octet-stream");
    assert_eq!(seen.header("content-type"), octets);
    assert_eq!(seen.header("x-alweice-via"), Some("browser"));
    let bearer = format!("Bearer {}", remote.token);
    assert_eq!(seen.header("authorization"), Some(bearer.as_str()));
}

#[tokio::test]
async fn a_streamed_body_turned_away_is_not_sent_again() {
    let (h, remote) = answering(401).await;
    h.machines.set_token_for_test(&m1(), "new");
    let links = links(&h);
    let answer = links.stream_for_test("m1", "PUT", WRITE, content()).await;
    assert_eq!(answer, Err("Retry".to_string()));
    assert_eq!(remote.seen_at(WRITE).len(), 1);
    assert_eq!(h.view("m1").state, MachineState::Connected);
}
