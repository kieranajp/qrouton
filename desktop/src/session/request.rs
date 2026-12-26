use super::{ConnectionToken, Rpc};
use crate::strings;
use gpui::Context;
use tokio::{runtime::Handle, task::AbortHandle};
use tonic::Status;

pub(crate) enum Failure {
    Service(Status),
    Interrupted,
}

impl Failure {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Service(status) => status.message(),
            Self::Interrupted => strings::INTERRUPTED,
        }
    }
}

impl Rpc {
    pub(crate) fn dispatch<
        T: 'static,
        R: Send + 'static,
        F: Future<Output = Result<R, Status>> + Send + 'static,
    >(
        &self,
        cx: &mut Context<T>,
        run: impl FnOnce(Self) -> F,
        finish: impl FnOnce(&mut T, Result<R, Failure>, &mut Context<T>) + 'static,
    ) -> AbortHandle {
        dispatch(
            cx,
            &self.runtime,
            self.live.clone(),
            run(self.clone()),
            finish,
        )
    }
}

fn dispatch<T: 'static, R: Send + 'static>(
    cx: &mut Context<T>,
    runtime: &Handle,
    live: ConnectionToken,
    future: impl Future<Output = Result<R, Status>> + Send + 'static,
    finish: impl FnOnce(&mut T, Result<R, Failure>, &mut Context<T>) + 'static,
) -> AbortHandle {
    let source = live.clone();
    let task = runtime.spawn(async move {
        if !source.active() {
            return Err(Status::unavailable(strings::CLOSED));
        }
        future.await
    });
    let abort = task.abort_handle();
    cx.spawn(async move |owner, cx| {
        let result = task
            .await
            .map_err(|_| Failure::Interrupted)
            .and_then(|res| res.map_err(Failure::Service));
        live.deliver(result, |result| {
            _ = owner.update(cx, |this, cx| {
                finish(this, result, cx);
                cx.notify()
            });
        });
    })
    .detach();
    abort
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext};
    use std::{cell::Cell, rc::Rc};

    #[gpui::test]
    fn request_preserves_status_and_cleans_up_after_abort_and_join_failure(
        cx: &mut TestAppContext,
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let receiver = cx.new(|_| Vec::<tonic::Code>::new());
        for case in 0..4 {
            receiver.update(cx, |_, cx| {
                let job = dispatch(
                    cx,
                    runtime.handle(),
                    ConnectionToken::new(),
                    async move {
                        match case {
                            0 => Ok(()),
                            1 => Err(Status::aborted("conflict")),
                            2 => std::future::pending().await,
                            _ => panic!("task failure"),
                        }
                    },
                    |results, r, _| {
                        results.push(match r {
                            Ok(()) => tonic::Code::Ok,
                            Err(Failure::Service(e)) => e.code(),
                            Err(Failure::Interrupted) => tonic::Code::Cancelled,
                        })
                    },
                );
                if case == 2 {
                    job.abort()
                }
            });
            runtime.block_on(tokio::task::yield_now());
            cx.run_until_parked();
        }
        use tonic::Code;
        assert_eq!(
            receiver.read_with(cx, |v, _| v.clone()),
            [Code::Ok, Code::Aborted, Code::Cancelled, Code::Cancelled]
        );
    }

    #[gpui::test]
    fn request_never_delivers_to_dropped_or_disconnected_owner(cx: &mut TestAppContext) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let calls = Rc::new(Cell::new(0));
        for drop_owner in [true, false] {
            let mut receiver = Some(cx.new(|_| ()));
            let token = ConnectionToken::new();
            let out = calls.clone();
            receiver.as_ref().unwrap().update(cx, |_, cx| {
                dispatch(
                    cx,
                    runtime.handle(),
                    token.clone(),
                    async { Ok(()) },
                    move |_, _, _| out.set(out.get() + 1),
                );
            });
            runtime.block_on(tokio::task::yield_now());
            if drop_owner {
                receiver.take();
            } else {
                token.expire()
            }
            cx.run_until_parked();
            assert_eq!(calls.get(), 0);
        }
    }
}
