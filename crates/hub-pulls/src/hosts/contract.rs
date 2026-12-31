use std::sync::Arc;

use hub_base::clock::ManualClock;
use hub_base::testing::START;

use super::{ALL, GitHost, HostError, MergeHow, Merged, bitbucket, github};
use crate::ctx::{HostCtx, Memo};
use crate::pull::{PersonStatus, PullId};
use crate::testing::FakeCalls;

pub(crate) trait Stage {
    fn calls(&self) -> FakeCalls;
    fn pull(&self) -> PullId;
    fn push_a_commit(&self);
    fn close(&self);
    fn refuse_reading(&self, said: &str);
    fn stop_answering_reads(&self);
    fn keep_branches(&self);
    fn refuse_changes(&self, said: &str);
    fn lose_answers_to_changes(&self);
}

fn stage_of(host: &dyn GitHost) -> Box<dyn Stage> {
    match host.id() {
        "bitbucket" => bitbucket::fake::stage(),
        "github" => github::fake::stage(),
        id => panic!("{id} has no stage: every host has to pass this"),
    }
}

fn ctx(host: &dyn GitHost, stage: &dyn Stage) -> HostCtx {
    let clock = Arc::new(ManualClock::new(START));
    let calls = Arc::new(stage.calls());
    HostCtx::new(host.id(), calls, clock, Memo::default(), false)
}

async fn reads(host: &'static dyn GitHost) {
    let stage = stage_of(host);
    let at = ctx(host, &*stage);
    let id = stage.pull();
    let listed = host.list_to_show(&at, &[]).await.unwrap();
    let [pull] = &listed[..] else {
        panic!("one is listed: {listed:?}");
    };
    assert_eq!((&pull.id, pull.host), (&id, host.id()));
    assert!(pull.can_approve && !pull.mine);
    let me = pull.people.iter().find(|person| person.me).unwrap();
    assert_eq!(me.status, PersonStatus::Waiting);
    let domain = format!("https://{}/", host.list_url_domain());
    assert!(pull.url.as_ref().unwrap().starts_with(&domain));
    let alone = host.one(&at, &id).await.unwrap().unwrap();
    assert_eq!(alone.head, pull.head);
    assert!(alone.head.is_some());

    stage.push_a_commit();
    let pushed = host.one(&at, &id).await.unwrap().unwrap();
    assert_ne!(pushed.head, pull.head);
    let again = host.list_to_show(&at, &listed).await.unwrap();
    assert_eq!(again[0].head, pushed.head);

    stage.close();
    assert_eq!(host.one(&at, &id).await, Ok(None));
}

async fn fails_to_read(host: &'static dyn GitHost) {
    let stage = stage_of(host);
    let at = ctx(host, &*stage);
    stage.refuse_reading("You may not.");
    let refused = Err(HostError::Refused("You may not.".to_string()));
    assert_eq!(host.list(&at, &[]).await, refused);
    stage.stop_answering_reads();
    let unclear = host.list(&at, &[]).await;
    assert!(
        matches!(unclear, Err(HostError::Unreachable(_))),
        "{unclear:?}"
    );
}

async fn changes(host: &'static dyn GitHost) {
    let stage = stage_of(host);
    let at = ctx(host, &*stage);
    let id = stage.pull();
    let pull = host.one(&at, &id).await.unwrap().unwrap();
    let how = MergeHow {
        method: pull.methods[0],
        delete_branch: true,
    };

    stage.refuse_changes("Two approvals are missing.");
    let said = "Two approvals are missing.".to_string();
    let refused = HostError::Refused(said);
    assert_eq!(host.approve(&at, &pull).await, Err(refused.clone()));
    assert_eq!(host.merge(&at, &pull, how).await, Err(refused));
    stage.lose_answers_to_changes();
    assert_eq!(host.approve(&at, &pull).await, Err(HostError::Unknown));
    assert_eq!(host.merge(&at, &pull, how).await, Err(HostError::Unknown));
    assert!(!host.one(&at, &id).await.unwrap().unwrap().has_my_approval());

    let stage = stage_of(host);
    let at = ctx(host, &*stage);
    assert_eq!(host.approve(&at, &pull).await, Ok(()));
    let approved = host.one(&at, &id).await.unwrap().unwrap();
    assert!(approved.has_my_approval() && !approved.can_approve);
    stage.keep_branches();
    let branch_problem = Some(format!("{} kept it.", host.name()));
    let merged = Ok(Merged { branch_problem });
    assert_eq!(host.merge(&at, &pull, how).await, merged);
    assert_eq!(host.one(&at, &id).await, Ok(None));
}

#[tokio::test]
async fn every_host() {
    for host in ALL.iter().copied() {
        reads(host).await;
        fails_to_read(host).await;
        if host.id() != "github" {
            changes(host).await;
        }
    }
}
