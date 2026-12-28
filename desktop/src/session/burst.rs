use super::*;
use crate::window::Workbench;
use gpui::{AppContext, px, size};
use std::{cell::Cell, time::Instant};

#[derive(Default, Debug, Clone, Copy)]
pub(crate) struct Counts {
    pub snapshots: usize,
    pub copies: usize,
    pub reconciliations: usize,
    pub notifications: usize,
}

thread_local! { static COUNTS:Cell<Counts>=Cell::default(); }

pub(crate) fn count(update: impl FnOnce(&mut Counts)) {
    COUNTS.update(|mut c| {
        update(&mut c);
        c
    });
}

#[derive(Default)]
pub(crate) struct ViewCopy;

impl Clone for ViewCopy {
    fn clone(&self) -> Self {
        count(|c| c.copies += 1);
        Self
    }
}

fn packet(i: usize) -> v1::Event {
    let line = format!("burst line {i:04}");
    let data = format!("{line:<62}\r\n").into_bytes();
    assert_eq!(data.len(), 64);
    v1::Event {
        seq: i as u64 + 1,
        payload: Some(Payload::TerminalOutput(v1::TerminalOutput {
            terminal_id: "provider".into(),
            lifetime: "original".into(),
            offset: i as u64 * 64,
            data,
            ..Default::default()
        })),
    }
}

#[gpui::test]
fn terminal_burst_many_documents_preserves_output_without_copying_the_workbench(
    cx: &mut gpui::TestAppContext,
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut rpc = terminals::tests::Listing::default();
    let mut session = Session::default();
    session.view.status = State::Connected;
    session.view.chrome.slug = "first".into();
    session.view.chrome.terminal = "provider".into();
    session.view.chrome.sessions = (0..200)
        .map(|i| v1::SessionRow {
            slug: format!("session-{i}"),
            ..Default::default()
        })
        .collect();
    session.view.tree.nodes = (0..100)
        .map(|i| v1::AgentNode {
            id: format!("agent-{i}"),
            ..Default::default()
        })
        .collect();
    for i in 0..50 {
        let id = format!("doc-{i}");
        session.view.surfaces.tabs.push(v1::Tab {
            id: id.clone(),
            kind: "document".into(),
            ..Default::default()
        });
        session.view.documents.insert(
            id,
            v1::Document {
                text: format!("# Document {i}"),
                format: "markdown".into(),
                ..Default::default()
            }
            .into(),
        );
    }
    runtime
        .block_on(
            session
                .terminals
                .sync(&mut rpc, &mut session.view, Sync::Reconnect, None),
        )
        .unwrap();
    runtime
        .block_on(session.terminals.event(
            &mut rpc,
            &mut session.view,
            &Payload::TerminalOutput(v1::TerminalOutput {
                terminal_id: "provider".into(),
                lifetime: "original".into(),
                replay: true,
                ..Default::default()
            }),
        ))
        .unwrap();
    let (commands, _, _task) = channels(std::path::PathBuf::new().into(), Mode::Fixture);
    let (views, updates) = watch::channel(Arc::new(View::default()));
    // Keep GPUI receiving updates without including layout and paint in the timer.
    let (_, cx) = cx.add_window_view(|_, _| gpui::Empty);
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.run_until_parked();
    let root = cx.update(|window, cx| {
        cx.new(|cx| {
            let mut workbench = Workbench::new(commands, updates, window, cx);
            workbench.width = window.viewport_size().width.into();
            workbench.height = window.viewport_size().height.into();
            workbench
        })
    });
    for i in 0..50 {
        session.view.surfaces.selected = format!("doc-{i}");
        assert!(session.publish(&views, Change::Structural));
        cx.run_until_parked();
    }
    assert_eq!(
        root.read_with(cx, |w, cx| w.reader.read(cx).workspace.reader_count()),
        50
    );
    let events = (0..4096).map(packet).collect::<Vec<_>>();
    let grid = root.read_with(cx, |w, cx| w.grids.get("provider", cx).unwrap());
    let _observe = cx.update(|_, cx| cx.observe(&grid, |_, _| count(|c| c.notifications += 1)));
    COUNTS.set(Counts::default());
    let start = Instant::now();
    for group in events.chunks(16) {
        runtime.block_on(async {
            for event in group {
                let change = session.terminal_event(&mut rpc, event).await.unwrap();
                assert!(session.publish(&views, change));
            }
        });
        cx.run_until_parked();
    }
    cx.run_until_parked();
    let elapsed = start.elapsed();
    let c = COUNTS.get();
    let text = root.read_with(cx, |w, _| {
        w.view.current().unwrap().screen.lock().unwrap().text()
    });
    let final_line = text.trim_end().lines().last().unwrap();
    println!(
        "{elapsed:?}, {c:?}, receiver copies {}, credits {:?}, last {final_line}",
        c.copies - c.snapshots,
        rpc.credits
    );
    assert_eq!(session.after, 4096);
    assert_eq!(final_line, "burst line 4095");
    assert_eq!(rpc.credits, [0, 65536, 131072, 196608, 262144]);
    assert_eq!(c.notifications, 256);
    assert_eq!((c.snapshots, c.copies, c.reconciliations), (0, 0, 0));
}
