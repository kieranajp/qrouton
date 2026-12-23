use qrouton_gpui::session::{Session, TRIAL};
use qrouton_probe::{
    Caller, PROTOCOL,
    v1::{self, event::Payload},
};
use std::{env, path::PathBuf, time::Duration};
use tonic::Code;

fn socket() -> PathBuf {
    env::var_os("QROUTON_TRIAL_SOCKET")
        .expect("use make trial-check")
        .into()
}

#[tokio::test]
async fn incompatible_protocol_stops_before_registration() {
    let bad = Caller {
        protocol: PROTOCOL + 1,
        ..TRIAL
    };
    let err = bad
        .connect(&socket(), None, 0, "")
        .await
        .err()
        .expect("bad protocol accepted");
    assert_eq!(err.code(), Code::FailedPrecondition);
}

#[tokio::test]
async fn switching_sessions_leaves_other_clients_on_their_own_views() {
    let mut left = Session::default();
    let mut right = Session::default();
    let mut a = left.connect(&socket()).await.unwrap();
    let mut b = right.connect(&socket()).await.unwrap();
    assert!(left.view.chrome.slug.is_empty());
    let mut slugs: Vec<_> = left
        .view
        .chrome
        .sessions
        .iter()
        .map(|row| row.slug.as_str())
        .collect();
    slugs.sort_unstable();
    assert_eq!(slugs, ["harbour", "orchard"]);

    right.show(&mut b, "harbour".into()).await.unwrap();
    for slug in ["harbour", "orchard"] {
        left.show(&mut a, slug.into()).await.unwrap();
        assert_eq!(left.view.chrome.slug, slug);
        assert_eq!(left.view.surfaces.session, slug);
        let tab = left.view.surfaces.tabs.first().unwrap();
        assert!(tab.pinned);
        assert_eq!(tab.label, "Overview");
        assert_eq!(left.view.selected_tab(), Some(tab.id.as_str()));
    }
    assert_eq!(
        b.snapshot(None).await.unwrap().chrome.unwrap().slug,
        "harbour"
    );
    let id = a.identity.clone();
    drop(a);
    let resumed = left.connect(&socket()).await.unwrap();
    assert_eq!(resumed.identity.id(), id.id());
    assert_eq!(left.view.chrome.slug, "orchard");

    drop(resumed);
    let other: PathBuf = env::var_os("QROUTON_TRIAL_OTHER").unwrap().into();
    let mut existing = Session::default();
    let mut another = existing.connect(&other).await.unwrap();
    existing.show(&mut another, "orchard".into()).await.unwrap();
    let replacement = left.connect(&other).await.unwrap();
    assert_ne!(replacement.identity.instance, id.instance);
    assert!(left.view.chrome.slug.is_empty());
    assert!(left.view.chrome.terminal.is_empty());
    assert!(left.view.surfaces.tabs.is_empty());
    assert_eq!(
        b.snapshot(None).await.unwrap().chrome.unwrap().slug,
        "harbour"
    );
}

#[tokio::test]
async fn snapshot_discards_stale_view_updates_but_keeps_sequence_gaps_and_resync() {
    let mut left = Session::default();
    let mut resumed = left.connect(&socket()).await.unwrap();
    let before = resumed.snapshot(None).await.unwrap().seq;
    left.show(&mut resumed, "orchard".into()).await.unwrap();
    let covered = resumed.snapshot(None).await.unwrap().seq;
    let mut fields = left.view.chrome.clone();
    fields.activity = "fresh".into();
    let event = |seq, payload| v1::Event {
        seq,
        payload: Some(payload),
    };
    assert!(
        !left
            .apply(
                &mut resumed,
                event(before, Payload::Chrome(Default::default()))
            )
            .await
            .unwrap()
    );
    assert_eq!(left.view.chrome.slug, "orchard");
    let gap = covered + 1_000_000;
    assert!(
        left.apply(&mut resumed, event(gap, Payload::Chrome(fields)))
            .await
            .unwrap()
    );
    assert_eq!(left.view.chrome.activity, "fresh");
    assert!(
        left.apply(&mut resumed, event(0, Payload::Resync(v1::Resync {})))
            .await
            .unwrap()
    );
    assert_ne!(left.view.chrome.activity, "fresh");
    drop(resumed);
    let mut resumed = left.connect(&socket()).await.unwrap();
    assert_eq!(resumed.after_seq, gap);
    // A cursor ahead of the daemon forces Resync only if it reached Subscribe.
    let response = tokio::time::timeout(Duration::from_secs(3), resumed.stream.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(
        response.event.unwrap().payload,
        Some(Payload::Resync(_))
    ));
}

#[tokio::test]
async fn expired_client_gets_a_new_identity_and_keeps_its_session() {
    let mut session = Session::default();
    let mut conn = session.connect(&socket()).await.unwrap();
    session.show(&mut conn, "orchard".into()).await.unwrap();
    let old = conn.identity.clone();
    drop(conn);
    tokio::time::sleep(Duration::from_secs(u64::from(old.grace_seconds) + 1)).await;
    let resumed = session.connect(&socket()).await.unwrap();
    assert_ne!(resumed.identity.id(), old.id());
    assert_eq!(resumed.identity.instance, old.instance);
    assert_eq!(session.view.chrome.slug, "orchard");
}
