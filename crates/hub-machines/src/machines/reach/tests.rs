use std::time::Duration;

use hub_base::API_VERSION;
use hub_ssh::SshError;
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};
use tokio::task::{JoinHandle, yield_now};

use super::super::tests::{
    Call, ForwardControl, Harness, ScriptRun, harness, ok, row, state, status_json,
};
use super::super::{MachineState, Machines, Reason, ScriptState};
use super::{ERROR_CHARS, Needs, RECONNECT_EVERY, SCRIPT_RESTS_FOR};

const SCRIPT: &str = "powershell -File vpn.ps1";

fn m1() -> String {
    "m1".to_string()
}

fn with_script() -> Harness {
    let h = harness(vec![row("m1", 1)]);
    h.machines
        .set_connect_script(&m1(), Some(SCRIPT.to_string()));
    h.events.lock().unwrap().clear();
    h
}

fn reaching(machines: &Machines, by: Needs) -> JoinHandle<bool> {
    let machines = machines.clone();
    tokio::spawn(async move { machines.reach(&m1(), by).await })
}

async fn a_minute_passes() {
    tokio::time::sleep(RECONNECT_EVERY).await;
}

async fn settle() {
    for _ in 0..50 {
        yield_now().await;
    }
}

impl Harness {
    async fn is_not_reached(&mut self, e: SshError) {
        self.answer_exec("status --json", Err(e)).await;
    }

    async fn comes_up(&mut self) -> ForwardControl {
        let control = self.up_to_forward(4100).await;
        let status = status_json(Some("hub-m1"), json!(true), false);
        self.after_forward(&status, "tok-1", API_VERSION).await;
        control
    }

    async fn script_runs(&mut self) -> oneshot::Sender<Result<(), String>> {
        let run = tokio::time::timeout(Duration::from_secs(5), self.scripts.recv());
        let ScriptRun { script, reply } = run.await.expect("the script runs").unwrap();
        assert_eq!(script, SCRIPT);
        reply
    }

    fn no_script_ran(&mut self) {
        assert!(self.scripts.try_recv().is_err(), "the script ran");
    }

    fn is_offline_for(&self, reason: Reason) {
        let view = self.view("m1");
        assert_eq!(
            (view.state, view.reason),
            (MachineState::Offline, Some(reason))
        );
    }

    fn script_error(&self) -> Option<String> {
        let table = self.machines.inner.table();
        table.entries["m1"].script_error.clone()
    }

    fn script_has_failed_at(&self) -> bool {
        let table = self.machines.inner.table();
        table.entries["m1"].script_failed_at.is_some()
    }

    fn events_of(&self, kind: &str) -> Vec<Value> {
        let events = self.events.lock().unwrap();
        let of_kind = events.iter().filter(|(k, _)| k == kind);
        of_kind.map(|(_, data)| data.clone()).collect()
    }

    fn told_states(&self) -> Vec<(String, Option<String>)> {
        let text = |v: &Value| v.as_str().map(str::to_string);
        let states = self.events_of("machine.state");
        let of = |data: &Value| (text(&data["state"]).unwrap(), text(&data["reason"]));
        states.iter().map(of).collect()
    }

    async fn goes_offline_for(&mut self, e: SshError) {
        let machines = self.machines.clone();
        let task = tokio::spawn(async move { machines.connect(&m1()).await });
        self.is_not_reached(e).await;
        task.await.unwrap();
        self.events.lock().unwrap().clear();
    }

    async fn script_fails_for(&mut self, by: Needs, why: &str) {
        let task = reaching(&self.machines, by);
        self.is_not_reached(SshError::Unreachable).await;
        let script = self.script_runs().await;
        script.send(Err(why.to_string())).unwrap();
        assert!(!task.await.unwrap());
    }

    fn reconnects_in_the_background(&self) -> watch::Sender<bool> {
        let (closing, closed) = watch::channel(false);
        self.machines.keep_reconnecting(RECONNECT_EVERY, closed);
        closing
    }
}

#[tokio::test(start_paused = true)]
async fn a_machine_that_answers_needs_no_script() {
    let mut h = with_script();
    let task = reaching(&h.machines, Needs::User);
    let _forward = h.comes_up().await;
    assert!(task.await.unwrap());
    h.no_script_ran();
    assert!(h.machines.reach(&m1(), Needs::Hub).await);
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn without_a_script_a_machine_is_tried_once() {
    let mut h = harness(vec![row("m1", 1)]);
    let task = reaching(&h.machines, Needs::User);
    h.is_not_reached(SshError::Timeout).await;
    assert!(!task.await.unwrap());
    h.is_offline_for(Reason::Timeout);
    h.no_more_calls();
    h.no_script_ran();
}

#[tokio::test(start_paused = true)]
async fn a_script_runs_once_and_then_the_machine_is_tried_again() {
    for (by, first) in [
        (Needs::User, SshError::Unreachable),
        (Needs::Hub, SshError::Timeout),
    ] {
        let mut h = with_script();
        let task = reaching(&h.machines, by);
        h.is_not_reached(first).await;
        let script = h.script_runs().await;
        let view = h.view("m1");
        assert_eq!(
            (view.state, view.script),
            (MachineState::Connecting, Some(ScriptState::Running))
        );
        script.send(Ok(())).unwrap();
        let _forward = h.comes_up().await;
        assert!(task.await.unwrap());
        assert_eq!(
            h.told_states(),
            [state("connecting", None), state("connected", None)]
        );
        assert_eq!(
            h.events_of("machine.script"),
            [
                json!({"id": "m1", "script": "running"}),
                json!({"id": "m1", "script": "set"})
            ]
        );
        h.no_script_ran();
        let log = h.log_text();
        assert!(log.contains("The connection script of machine box-m1 succeeded"));
        assert!(!log.contains("vpn.ps1"), "{log}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_machine_the_script_did_not_help_has_the_reason_of_the_second_try() {
    let mut h = with_script();
    let task = reaching(&h.machines, Needs::User);
    h.is_not_reached(SshError::Unreachable).await;
    h.script_runs().await.send(Ok(())).unwrap();
    h.is_not_reached(SshError::Timeout).await;
    assert!(!task.await.unwrap());
    h.is_offline_for(Reason::Timeout);
    assert_eq!(h.view("m1").script, Some(ScriptState::Set));
    assert!(h.script_has_failed_at());
    h.no_script_ran();
}

#[tokio::test(start_paused = true)]
async fn a_script_that_fails_leaves_the_first_reason_and_says_why() {
    let mut h = with_script();
    let long = format!("no menu for alice@example.com {}", "a ".repeat(400));
    h.script_fails_for(Needs::User, &long).await;
    h.is_offline_for(Reason::Unreachable);
    assert_eq!(h.view("m1").script, Some(ScriptState::Failed));
    let why = h.script_error().unwrap();
    assert!(why.starts_with("no menu for [email]"), "{why}");
    assert!(why.chars().count() <= ERROR_CHARS, "{why}");
    assert!(!h.log_text().contains("no menu"));
    let told = json!(h.events.lock().unwrap().clone()).to_string();
    assert!(!told.contains("no menu") && !told.contains("vpn.ps1"));
    h.no_more_calls();

    let task = reaching(&h.machines, Needs::User);
    let _forward = h.comes_up().await;
    assert!(task.await.unwrap());
    assert_eq!((h.script_error(), h.script_has_failed_at()), (None, false));
}

#[tokio::test(start_paused = true)]
async fn many_who_need_a_machine_at_once_share_one_script() {
    let mut h = with_script();
    let first = reaching(&h.machines, Needs::User);
    h.is_not_reached(SshError::Unreachable).await;
    let script = h.script_runs().await;
    let more = [Needs::User, Needs::Hub, Needs::User].map(|by| reaching(&h.machines, by));
    settle().await;
    script.send(Ok(())).unwrap();
    h.is_not_reached(SshError::Unreachable).await;
    assert!(!first.await.unwrap());
    for task in more {
        assert!(!task.await.unwrap());
    }
    h.no_script_ran();
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn who_joins_a_try_in_the_background_shows_it_and_may_run_the_script() {
    let mut h = with_script();
    h.goes_offline_for(SshError::Unreachable).await;
    let _closing = h.reconnects_in_the_background();
    a_minute_passes().await;
    let Call::Exec { reply, .. } = h.next().await else {
        panic!("expected the first status");
    };
    h.is_offline_for(Reason::Unreachable);
    assert!(h.told_states().is_empty());
    let task = reaching(&h.machines, Needs::Hub);
    settle().await;
    assert_eq!(h.told_states(), [state("connecting", None)]);
    reply.send(Err(SshError::Unreachable)).unwrap();
    h.script_runs().await.send(Ok(())).unwrap();
    let _forward = h.comes_up().await;
    assert!(task.await.unwrap());
    h.no_script_ran();
}

#[tokio::test(start_paused = true)]
async fn connecting_shows_a_try_in_the_background_without_a_script() {
    let mut h = with_script();
    h.goes_offline_for(SshError::Unreachable).await;
    let _closing = h.reconnects_in_the_background();
    a_minute_passes().await;
    let Call::Exec { reply, .. } = h.next().await else {
        panic!("expected the first status");
    };
    h.machines.connect(&m1()).await;
    assert_eq!(h.view("m1").state, MachineState::Connecting);
    reply.send(Err(SshError::Unreachable)).unwrap();
    settle().await;
    h.is_offline_for(Reason::Unreachable);
    h.no_script_ran();
}

#[tokio::test(start_paused = true)]
async fn the_user_joining_a_try_of_the_hub_lets_it_run_the_script() {
    let mut h = with_script();
    h.script_fails_for(Needs::Hub, "no menu").await;
    let hub = reaching(&h.machines, Needs::Hub);
    let Call::Exec { reply, .. } = h.next().await else {
        panic!("expected the first status");
    };
    let user = reaching(&h.machines, Needs::User);
    settle().await;
    reply.send(Err(SshError::Unreachable)).unwrap();
    h.script_runs().await.send(Ok(())).unwrap();
    let _forward = h.comes_up().await;
    assert!(hub.await.unwrap() && user.await.unwrap());
}

#[tokio::test(start_paused = true)]
async fn after_a_failure_only_the_user_runs_the_script_for_ten_minutes() {
    let mut h = with_script();
    h.script_fails_for(Needs::Hub, "no menu").await;
    tokio::time::advance(SCRIPT_RESTS_FOR - Duration::from_secs(1)).await;
    let task = reaching(&h.machines, Needs::Hub);
    h.is_not_reached(SshError::Unreachable).await;
    assert!(!task.await.unwrap());
    h.no_script_ran();
    h.script_fails_for(Needs::User, "no menu").await;
    tokio::time::advance(SCRIPT_RESTS_FOR).await;
    h.script_fails_for(Needs::Hub, "no menu").await;
}

#[tokio::test(start_paused = true)]
async fn a_connection_ends_the_rest_of_the_script() {
    let mut h = with_script();
    h.script_fails_for(Needs::Hub, "no menu").await;
    let task = reaching(&h.machines, Needs::Hub);
    let _forward = h.comes_up().await;
    assert!(task.await.unwrap());
    h.machines.disconnect(&m1(), Reason::Disconnected).await;
    h.script_fails_for(Needs::Hub, "no menu").await;
}

#[tokio::test(start_paused = true)]
async fn what_only_the_user_can_solve_is_not_tried_for_the_hub() {
    for reason in [
        Reason::AuthFailed,
        Reason::HostKeyChanged,
        Reason::HostKeyUnknown,
        Reason::Unofficial,
        Reason::HubMissing,
    ] {
        let mut h = with_script();
        h.machines.disconnect(&m1(), reason).await;
        assert!(!h.machines.reach(&m1(), Needs::Hub).await);
        h.no_more_calls();
        let task = reaching(&h.machines, Needs::User);
        let _forward = h.comes_up().await;
        assert!(task.await.unwrap());
    }
}

#[tokio::test(start_paused = true)]
async fn only_a_machine_that_is_not_reached_at_all_runs_the_script() {
    let mut h = with_script();
    for e in [SshError::AuthFailed, SshError::HostKeyChanged] {
        let task = reaching(&h.machines, Needs::User);
        h.is_not_reached(e).await;
        assert!(!task.await.unwrap());
    }

    let task = reaching(&h.machines, Needs::User);
    let status = ok(&status_json(None, Value::Null, false));
    h.answer_exec("status --json", status).await;
    let Call::Forward { reply, .. } = h.next().await else {
        panic!("expected the forward");
    };
    let _ = reply.send(Err(SshError::ForwardFailed));
    assert!(!task.await.unwrap());
    h.is_offline_for(Reason::Unreachable);

    let task = reaching(&h.machines, Needs::User);
    let _forward = h.up_to_forward(4100).await;
    let Call::Get { reply, .. } = h.next().await else {
        panic!("expected auth/state");
    };
    reply.send(Ok((200, Default::default()))).unwrap();
    h.is_not_reached(SshError::Timeout).await;
    assert!(!task.await.unwrap());
    h.is_offline_for(Reason::Timeout);
    h.no_script_ran();
}

async fn running_script(
    h: &mut Harness,
) -> (JoinHandle<bool>, oneshot::Sender<Result<(), String>>) {
    let task = reaching(&h.machines, Needs::User);
    h.is_not_reached(SshError::Unreachable).await;
    let script = h.script_runs().await;
    (task, script)
}

#[tokio::test(start_paused = true)]
async fn disconnecting_ends_the_script() {
    let mut h = with_script();
    let (task, mut script) = running_script(&mut h).await;
    h.machines.disconnect(&m1(), Reason::Disconnected).await;
    script.closed().await;
    assert!(!task.await.unwrap());
    h.is_offline_for(Reason::Disconnected);
    assert_eq!(h.view("m1").script, Some(ScriptState::Set));
    assert_eq!((h.script_error(), h.script_has_failed_at()), (None, false));
    let told = h.events_of("machine.script");
    assert_eq!(told.last().unwrap()["script"], "set");
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn removing_a_machine_ends_the_script() {
    let mut h = with_script();
    let (task, mut script) = running_script(&mut h).await;
    h.machines.remove(&m1());
    script.closed().await;
    assert!(!task.await.unwrap());
    assert!(!h.machines.reach(&m1(), Needs::User).await);
    h.no_more_calls();
}

#[tokio::test(start_paused = true)]
async fn the_hub_stops_after_the_script_has_ended() {
    let mut h = with_script();
    let (task, script) = running_script(&mut h).await;
    h.machines.shutdown().await;
    assert!(script.is_closed());
    assert!(!task.await.unwrap());
    assert!(!h.machines.reach(&m1(), Needs::User).await);
    h.no_more_calls();
    h.no_script_ran();
}

#[tokio::test(start_paused = true)]
async fn a_script_changed_while_it_runs_leaves_no_failure() {
    let mut h = with_script();
    let (task, script) = running_script(&mut h).await;
    h.machines
        .set_connect_script(&m1(), Some("new".to_string()));
    assert_eq!(h.view("m1").script, Some(ScriptState::Running));
    script.send(Err("no menu".to_string())).unwrap();
    assert!(!task.await.unwrap());
    assert_eq!(h.view("m1").script, Some(ScriptState::Set));
    assert_eq!((h.script_error(), h.script_has_failed_at()), (None, false));
    h.no_script_ran();
}

#[tokio::test(start_paused = true)]
async fn a_script_changed_after_a_failure_may_run_at_once() {
    let mut h = with_script();
    h.script_fails_for(Needs::Hub, "no menu").await;
    h.machines
        .set_connect_script(&m1(), Some(SCRIPT.to_string()));
    assert_eq!(h.view("m1").script, Some(ScriptState::Set));
    h.script_fails_for(Needs::Hub, "no menu").await;
}

#[tokio::test(start_paused = true)]
async fn an_offline_machine_is_tried_every_minute_and_told_only_when_that_changes() {
    let mut h = with_script();
    h.goes_offline_for(SshError::Unreachable).await;
    let _closing = h.reconnects_in_the_background();
    let log = h.log_text();
    for _ in 0..3 {
        a_minute_passes().await;
        h.is_not_reached(SshError::Unreachable).await;
        settle().await;
    }
    assert!(h.told_states().is_empty());
    assert_eq!(h.log_text(), log);

    a_minute_passes().await;
    h.is_not_reached(SshError::Timeout).await;
    settle().await;
    h.is_offline_for(Reason::Timeout);
    assert_eq!(h.told_states(), [state("offline", Some("timeout"))]);

    a_minute_passes().await;
    let _forward = h.comes_up().await;
    settle().await;
    assert_eq!(h.view("m1").state, MachineState::Connected);
    let last = h.told_states().pop();
    assert_eq!(last, Some(state("connected", None)));
    assert_eq!(h.told_states().len(), 2);
    h.no_script_ran();
}

#[tokio::test(start_paused = true)]
async fn what_waits_for_the_user_or_its_first_try_is_not_tried_in_the_background() {
    let mut h = harness(vec![row("m1", 1), row("m2", 2)]);
    h.machines.disconnect(&m1(), Reason::AuthFailed).await;
    h.machines
        .first_tries()
        .insert("m2".to_string(), tokio_util::sync::CancellationToken::new());
    let closing = h.reconnects_in_the_background();
    tokio::time::sleep(3 * RECONNECT_EVERY).await;
    h.no_more_calls();

    h.machines.disconnect(&m1(), Reason::Disconnected).await;
    a_minute_passes().await;
    h.is_not_reached(SshError::Unreachable).await;
    closing.send_replace(true);
    tokio::time::sleep(3 * RECONNECT_EVERY).await;
    h.no_more_calls();
}
