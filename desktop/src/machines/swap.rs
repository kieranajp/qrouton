use super::{Attempt, News, Order, Restart, Step, Swap, headline};
use crate::{machine::Machine, strings, tabs::Decision, window::Workbench};
use gpui::{Context, Window};

/// How long the old window says that it is closing.
pub(super) const FAREWELL: std::time::Duration = std::time::Duration::from_millis(800);

/// Why the window is about to go.
#[derive(Clone, PartialEq)]
pub(crate) enum Leave {
    Close,
    Quit,
    /// For the swap with this number.
    Swap(u64),
}

#[derive(Default)]
pub(crate) struct Swapping {
    pub news: News,
    pending: Option<Pending>,
    /// The number of the last swap.
    last: u64,
}

/// The swap under way, from the press that asked for it until it ends. Questions about
/// unsaved work, and what the user agreed to lose, belong to it and end with it.
struct Pending {
    swap: Swap,
    /// The worker has it. Until then there is no attempt.
    sent: bool,
    /// The new window was asked for, so this one may be about to go.
    opening: bool,
    /// Drafts the user has agreed to lose. Later ones need asking about again.
    forgone: crate::answers::Sheets,
    /// The same, of a new session whose form the lost card covers.
    forgone_session: bool,
}

impl Swapping {
    /// How far the swap under way has come, once the worker has said.
    fn step(&self) -> Option<&Step> {
        let id = self.pending.as_ref()?.swap.id;
        let attempt = self.news.attempt.as_ref();
        attempt.filter(|a| a.swap.id == id).map(|a| &a.step)
    }

    #[cfg(test)]
    pub fn last_for_test(&self) -> u64 {
        self.last
    }

    fn going(&mut self, id: u64) -> Option<&mut Pending> {
        self.pending.as_mut().filter(|p| p.swap.id == id)
    }

    /// The host is back, so a new session can be finished again and is not to be lost.
    pub fn found(&mut self) {
        if let Some(pending) = &mut self.pending {
            pending.forgone_session = false;
        }
    }

    /// A swap to another machine that Settings does not show.
    pub fn unseen(&self) -> Option<&Attempt> {
        let attempt = self.news.attempt.as_ref();
        attempt.filter(|a| !a.swap.picked && a.swap.restart.is_none())
    }

    /// Whether the daemon is on its way out for an update, or the new window on its way in.
    fn restarting(&self) -> bool {
        let pending = self.pending.as_ref();
        pending.is_some_and(|p| p.sent && p.swap.restart.is_some())
    }
}

impl Workbench {
    /// Whether the card for a restart covers this window.
    pub(crate) fn restarting(&self) -> bool {
        self.swapping.restarting()
    }

    /// Whether the swap with this number restarts the daemon.
    pub(crate) fn swap_restarts(&self, id: u64) -> bool {
        let pending = self.swapping.pending.as_ref();
        pending.is_some_and(|p| p.swap.id == id && p.swap.restart.is_some())
    }

    /// Follows the attempt, and carries it on when it needs this window's leave.
    pub(crate) fn watch_machines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut news = self.commands.machines.news.clone();
        self.swapping.news = news.borrow_and_update().clone();
        let main = window.window_handle();
        cx.spawn(async move |this, cx| {
            while news.changed().await.is_ok() {
                let next = news.borrow_and_update().clone();
                let told = main.update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| this.told(next, window, cx))
                });
                if !matches!(told, Ok(Ok(()))) {
                    break;
                }
            }
        })
        .detach();
    }

    fn told(&mut self, next: News, window: &mut Window, cx: &mut Context<Self>) {
        let previous = std::mem::replace(&mut self.swapping.news, next).attempt;
        cx.notify();
        let Some(attempt) = self.swapping.news.attempt.clone() else {
            return;
        };
        if previous.is_some_and(|previous| previous == attempt) {
            return;
        }
        let Swap { id, picked, .. } = attempt.swap;
        if self.swapping.going(id).is_none() {
            return;
        }
        match attempt.step {
            Step::Ready => self.swap(id, window, cx),
            Step::Opened => {
                let main = window.window_handle();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(FAREWELL).await;
                    let _ = main.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| this.swap(id, window, cx))
                    });
                })
                .detach();
            }
            Step::Failed(down) => {
                // The failure stays on show, where something shows it.
                self.finish(id, cx);
                if !picked && !self.lost_card() {
                    let headline = headline(attempt.swap.machine.host(), &down);
                    self.warning = Some(format!("{headline}. {}", down.text));
                    self.commands.machines.order(Order::Cancel(id));
                }
            }
            Step::Halted(halt) => {
                self.finish(id, cx);
                self.halted(id, halt, window, cx);
            }
            _ => (),
        }
    }

    /// Leaves for another machine because the user asked. This ends any earlier swap.
    pub(crate) fn change_machine(
        &mut self,
        machine: Machine,
        picked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_window(machine, picked, None, window, cx);
    }

    pub(crate) fn change_window(
        &mut self,
        machine: Machine,
        picked: bool,
        restart: Option<Restart>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(earlier) = &self.swapping.pending {
            if earlier.opening {
                self.warning = Some(strings::machines::ALREADY_OPENING.into());
                cx.notify();
                return;
            }
            self.end_swap(earlier.swap.id, cx);
        }
        self.swapping.last += 1;
        let id = self.swapping.last;
        self.swapping.pending = Some(Pending {
            swap: Swap {
                id,
                machine,
                picked,
                restart,
            },
            sent: false,
            opening: false,
            forgone: Default::default(),
            forgone_session: false,
        });
        self.warning = None;
        self.swap(id, window, cx);
    }

    /// Takes the next step of a swap, unless that would lose unsaved work. The step
    /// is taken once the user agrees to lose it.
    pub(crate) fn swap(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.swapping.going(id).is_none() || self.asks_to_discard(id, cx) {
            return;
        }
        if !self.may_leave(Leave::Swap(id), window, cx) {
            if !self.asks_to_discard(id, cx) {
                self.end_swap(id, cx);
            }
            cx.notify();
            return;
        }
        let step = self.swapping.step().cloned();
        let Some(pending) = self.swapping.going(id) else {
            return;
        };
        match step {
            Some(Step::Opened) => window.remove_window(),
            Some(Step::Ready) => {
                pending.opening = true;
                self.commands.machines.order(Order::Open);
            }
            _ if !pending.sent => {
                pending.sent = true;
                // Nobody signs in to this computer.
                pending.opening = pending.swap.machine.host().is_none();
                let swap = pending.swap.clone();
                self.commands.machines.order(Order::Connect(swap));
            }
            _ => (),
        }
    }

    fn asks_to_discard(&self, id: u64, cx: &mut Context<Self>) -> bool {
        matches!(&self.confirm, Some(c) if c.action.swap() == Some(id))
            || self
                .settings
                .and_then(|handle| handle.read(cx).ok())
                .is_some_and(|settings| settings.asks_to_discard(id))
    }

    /// Takes away a question that no longer applies, and ends a swap that waited for it.
    pub(crate) fn drop_confirm(&mut self, cx: &mut Context<Self>) {
        let dropped = self.confirm.take();
        if let Some(id) = dropped.and_then(|dropped| dropped.action.swap()) {
            self.end_swap(id, cx);
        }
    }

    /// Forgets a swap, with any question about it.
    fn finish(&mut self, id: u64, cx: &mut Context<Self>) -> Option<Pending> {
        let ended = self.swapping.pending.take_if(|p| p.swap.id == id)?;
        self.confirm.take_if(|c| c.action.swap() == Some(id));
        if let Some(settings) = self.settings {
            let _ = settings.update(cx, |settings, window, cx| {
                settings.drop_question(id, window, cx)
            });
        }
        cx.notify();
        Some(ended)
    }

    /// Ends a swap at any step, and this window stays. One that has failed only goes
    /// from view.
    pub(crate) fn end_swap(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.finish(id, cx).is_none_or(|ended| ended.sent) {
            self.commands.machines.order(Order::Cancel(id));
        }
    }

    /// Ends what only Settings shows, unless the new window is up.
    pub(crate) fn settings_closed(&mut self, cx: &mut Context<Self>) {
        let attempt = self.swapping.news.attempt.as_ref();
        let attempt = attempt.filter(|a| a.swap.picked && a.step != Step::Opened);
        let shown = attempt.map(|a| a.swap.id);
        let pending = self.swapping.pending.as_ref();
        let up = self.swapping.step() == Some(&Step::Opened);
        let asked_for = pending.filter(|p| p.swap.picked && !up).map(|p| p.swap.id);
        for id in shown.into_iter().chain(asked_for) {
            self.end_swap(id, cx);
        }
    }

    /// Whether the window can go without losing work. If not, it says what is in the way.
    pub(crate) fn may_leave(
        &mut self,
        leave: Leave,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.presenting() && self.form_open() {
            // The form behind the talk may have something to ask.
            self.stop_presenting(window, cx);
        }
        let swap = match &leave {
            Leave::Swap(id) => Some(*id),
            _ => None,
        };
        // The daemon finishes a clean up without this window.
        if self.confirm.is_some() && !(swap.is_none() && self.cleaning_up()) {
            if swap.is_some() {
                self.warning = Some(strings::machines::ANSWER_FIRST.into());
                window.activate_window();
            }
            return false;
        }
        let clear = match swap {
            Some(_) => self.settings_can_close(swap, cx),
            None => self.settings_let_go(leave == Leave::Quit, cx),
        };
        if !clear {
            return false;
        }
        if swap.is_some() && self.reports.creating(cx) {
            self.warning = Some(strings::bug_report::WAIT.into());
            window.activate_window();
            return false;
        }
        let drafting = swap.is_some() && self.assembly.drafting(cx);
        if drafting && !self.lost() {
            self.warning = Some(strings::machines::FINISH_SESSION.into());
            window.activate_window();
            return false;
        }
        if swap.is_none() && !self.assembly_can_close(leave == Leave::Quit, window, cx) {
            return false;
        }
        if swap.is_none() {
            // What was agreed to was a swap, which would have let them go.
            if let Some(pending) = &mut self.swapping.pending {
                pending.forgone.clear();
            }
        }
        let unsaved = self.unsaved_answers();
        let pending = self.swapping.pending.as_ref();
        if !unsaved && (!drafting || pending.is_some_and(|p| p.forgone_session)) {
            return true;
        }
        if swap.is_some() {
            window.activate_window();
        }
        self.confirm_action(Decision::Discard { leave }, cx);
        let dialog = self.confirm.as_mut().unwrap();
        dialog.origin = window.focused(cx).filter(|handle| handle != &self.focus);
        dialog.keep.focus(window, cx);
        false
    }

    /// Whether there are answers nobody has saved or agreed to lose.
    pub(crate) fn unsaved_answers(&self) -> bool {
        if self.restarting() {
            // The user was asked before it began, and the card has let nothing in since.
            return false;
        }
        let pending = self.swapping.pending.as_ref();
        self.answers.iter().any(|(key, answers)| {
            let agreed = pending.and_then(|p| p.forgone.get(key));
            (!answers.drafts.is_empty() || answers.pending())
                && !agreed.is_some_and(|agreed| std::sync::Arc::ptr_eq(agreed, answers))
        })
    }

    pub(crate) fn agree_to_lose(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        // The question names one of them, so the other is asked about next.
        let answers = self.unsaved_answers().then(|| self.answers.clone());
        let lost = self.lost();
        let Some(pending) = self.swapping.going(id) else {
            return;
        };
        match answers {
            Some(answers) => pending.forgone = answers,
            None => pending.forgone_session = lost,
        }
        self.swap(id, window, cx);
    }
}
