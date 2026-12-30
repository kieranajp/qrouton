use crate::{picker::check_picks, session::Rpc};
use qrouton_rpc::v1::{
    self, assembly_service_client::AssemblyServiceClient as Client,
    event_service_client::EventServiceClient,
};
use tonic::Status;

pub(super) struct Start {
    pub prefixes: Vec<String>,
    pub runners: Vec<v1::Runner>,
    pub seed: v1::AssemblySeed,
}

pub(super) async fn runners(rpc: Rpc) -> Result<Vec<v1::Runner>, Status> {
    Ok(Client::new(rpc.channel)
        .runners(rpc.identity.request(v1::AssemblyServiceRunnersRequest {}))
        .await?
        .into_inner()
        .runners)
}

pub(super) async fn begin(rpc: Rpc) -> Result<Start, Status> {
    let mut client = Client::new(rpc.channel.clone());
    let prefixes = client
        .prefixes(rpc.identity.request(v1::AssemblyServicePrefixesRequest {}))
        .await?
        .into_inner()
        .prefixes;
    let runners = runners(rpc.clone()).await?;
    if !rpc.active() {
        return Err(Status::unavailable("Reconnect to open a session."));
    }
    let seed = client
        .begin(rpc.identity.request(v1::AssemblyServiceBeginRequest {}))
        .await?
        .into_inner()
        .seed
        .filter(|s| s.generation > 0 && !s.entropy.is_empty())
        .ok_or_else(|| Status::data_loss("Missing session details"))?;
    Ok(Start {
        prefixes,
        runners,
        seed,
    })
}

pub(super) async fn end(rpc: Rpc, generation: u64) -> Result<(), Status> {
    Client::new(rpc.channel)
        .end(
            rpc.identity
                .request(v1::AssemblyServiceEndRequest { generation }),
        )
        .await?;
    Ok(())
}

pub(super) async fn preview(rpc: &Rpc, draft: v1::DraftInput) -> Result<String, Status> {
    Ok(Client::new(rpc.channel.clone())
        .preview(
            rpc.identity
                .request(v1::AssemblyServicePreviewRequest { draft: Some(draft) }),
        )
        .await?
        .into_inner()
        .branch)
}

pub(super) async fn check(rpc: &Rpc, draft: &v1::DraftInput) -> Result<String, Status> {
    let mut client = Client::new(rpc.channel.clone());
    check_picks(rpc, &draft.repos).await?;
    let problems = client
        .check(rpc.identity.request(v1::AssemblyServiceCheckRequest {
            draft: Some(draft.clone()),
        }))
        .await?
        .into_inner()
        .problems;
    if let Some(problem) = problems.first() {
        return Err(Status::invalid_argument(&problem.message));
    }
    let collisions = client
        .check_slug(rpc.identity.request(v1::AssemblyServiceCheckSlugRequest {
            draft: Some(draft.clone()),
        }))
        .await?
        .into_inner()
        .problems;
    if let Some(problem) = collisions.first() {
        return Err(Status::already_exists(&problem.message));
    }
    preview(rpc, draft.clone()).await
}

pub(super) fn slug(branch: &str) -> &str {
    branch.split_once('/').map_or(branch, |(_, folder)| folder)
}

fn outcome(chrome: Option<&v1::ChromeFields>, branch: &str, failure: Option<Status>) -> Status {
    if let Some(chrome) = chrome {
        if chrome.sessions.iter().any(|row| row.slug == slug(branch)) {
            return Status::already_exists(format!(
                "{} is saved. Close this dialog and open it from Sessions.",
                slug(branch)
            ));
        }
        if let Some(error) = failure
            && !matches!(
                error.code(),
                tonic::Code::Unavailable | tonic::Code::DeadlineExceeded | tonic::Code::Cancelled
            )
        {
            return error;
        }
    }
    Status::unavailable(
        "Creation may still be running. Check again before starting another session.",
    )
}

async fn after_failure(rpc: Rpc, branch: String, error: Option<Status>) -> Result<(), Status> {
    let chrome = EventServiceClient::new(rpc.channel)
        .snapshot(
            rpc.identity
                .request(v1::EventServiceSnapshotRequest { session: None }),
        )
        .await
        .ok()
        .and_then(|v| v.into_inner().chrome);
    Err(outcome(chrome.as_ref(), &branch, error))
}

pub(super) async fn reconcile(rpc: Rpc, branch: String) -> Result<(), Status> {
    after_failure(rpc, branch, None).await
}

pub(super) async fn create(rpc: Rpc, draft: v1::DraftInput, branch: String) -> Result<(), Status> {
    let result = Client::new(rpc.channel.clone())
        .create(
            rpc.identity
                .request(v1::AssemblyServiceCreateRequest { draft: Some(draft) }),
        )
        .await;
    match result {
        Ok(_) => Ok(()),
        Err(error) => after_failure(rpc, branch, Some(error)).await,
    }
}

#[test]
fn lost_create_reply_matches_the_saved_slug_even_if_another_session_is_showing() {
    let chrome = v1::ChromeFields {
        slug: "another".into(),
        sessions: vec![v1::SessionRow {
            slug: "work-1".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(
        outcome(Some(&chrome), "feat/work-1", None).code(),
        tonic::Code::AlreadyExists
    );
    assert_eq!(
        outcome(Some(&chrome), "feat/work-2", None).code(),
        tonic::Code::Unavailable
    );
}

#[test]
fn retry_requires_a_refusal_and_a_fresh_snapshot_without_the_created_session() {
    let chrome = v1::ChromeFields::default();
    let clone_failure = Status::unknown("clone failed");
    assert_eq!(
        outcome(Some(&chrome), "feat/new", Some(clone_failure.clone())).message(),
        "clone failed"
    );
    assert_eq!(
        outcome(None, "feat/new", Some(clone_failure)).code(),
        tonic::Code::Unavailable
    );
    assert_eq!(
        outcome(Some(&chrome), "feat/new", Some(Status::unavailable("lost"))).code(),
        tonic::Code::Unavailable
    );
}
