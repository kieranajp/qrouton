use super::{Attempt, News, Order, Step, headline};
use crate::{machine::Machine, strings, tabs::Decision, window::Workbench};
use gpui::{Context, Window};

/// How long the old window says that it is closing.
pub(super) const FAREWELL: std::time::Duration = std::time::Duration::from_millis(800);

/// Why the window is about to go.
#[derive(Clone, PartialEq)]
pub(crate) enum Leave {
    Close,
    Quit,
    Swap(Machine),
}

#[derive(Default)]
pub(crate) struct Swapping {
    pub news: News,
    /// Settings asked for it, and shows how it goes.
    pub picked: bool,
    /// Drafts the user has agreed to lose. Later ones need asking about again.
    pub forgone: crate::answers::Sheets,
    /// The same, of a new session whose form the lost card covers.
    forgone_session: bool,
}

impl Swapping {
    fn attempt(&self, machine: &Machine) -> Option<&Attempt> {
        let attempt = self.news.attempt.as_ref();
        attempt.filter(|attempt| &attempt.machine == machine)
    }

    /// One that Settings does not show.
    pub fn unseen(&self) -> Option<&Attempt> {
        self.news.attempt.as_ref().filter(|_| !self.picked)
    }
}

impl Workbench {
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
        match attempt.step {
            Step::Ready => self.swap(attempt.machine, window, cx),
            Step::Opened => {
                let main = window.window_handle();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(FAREWELL).await;
                    let _ = main.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| {
                            let still = this.swapping.attempt(&attempt.machine);
                            if still.is_some_and(|still| still.step == Step::Opened) {
                                this.swap(attempt.machine, window, cx);
                            }
                        })
                    });
                })
                .detach();
            }
            Step::Failed(down) if !self.swapping.picked && !self.lost_card() => {
                let headline = headline(attempt.machine.host(), &down);
                self.warning = Some(format!("{headline}. {}", down.text));
                self.commands.machines.order(Order::Cancel);
            }
            _ => (),
        }
    }

    /// Leaves for another machine because the user asked.
    pub(crate) fn change_machine(
        &mut self,
        machine: Machine,
        picked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let step = self.swapping.news.attempt.as_ref().map(|a| &a.step);
        if step.is_some_and(|step| matches!(step, Step::Opening | Step::Opened)) {
            self.warning = Some(strings::machines::ALREADY_OPENING.into());
            cx.notify();
            return;
        }
        if let Some(settings) = self.settings {
            let _ = settings.update(cx, |settings, _, _| settings.withdraw_agreement());
        }
        self.swapping.picked = picked;
        self.swapping.forgone.clear();
        self.swapping.forgone_session = false;
        self.warning = None;
        self.swap(machine, window, cx);
    }

    /// Takes the next step of a swap, unless that would lose unsaved work. The step
    /// is taken once the user agrees to lose it.
    pub(crate) fn swap(&mut self, machine: Machine, window: &mut Window, cx: &mut Context<Self>) {
        let step = self.swapping.attempt(&machine).map(|a| a.step.clone());
        if !self.may_leave(Leave::Swap(machine.clone()), window, cx) {
            if !self.asks_to_discard(cx) {
                self.stay(cx);
            }
            cx.notify();
            return;
        }
        match step {
            Some(Step::Opened) => window.remove_window(),
            Some(Step::Ready) => self.commands.machines.order(Order::Open),
            _ => self.commands.machines.order(Order::Connect(machine)),
        }
    }

    fn asks_to_discard(&self, cx: &mut Context<Self>) -> bool {
        matches!(&self.confirm, Some(c) if matches!(c.action, Decision::Discard { leave: Leave::Swap(_) }))
            || self
                .settings
                .and_then(|handle| handle.read(cx).ok())
                .is_some_and(|settings| settings.asks_to_discard())
    }

    /// Takes away a question that no longer applies, and ends a swap that waited for it.
    pub(crate) fn drop_confirm(&mut self, cx: &mut Context<Self>) {
        let dropped = self.confirm.take();
        if matches!(dropped, Some(c) if matches!(c.action, Decision::Discard { leave: Leave::Swap(_) }))
        {
            self.stay(cx);
        }
    }

    /// Stays because the user would rather keep what is unsaved.
    pub(crate) fn stay(&mut self, cx: &mut Context<Self>) {
        let attempt = self.swapping.news.attempt.as_ref();
        if attempt.is_some_and(|a| matches!(a.step, Step::Ready | Step::Opened)) {
            self.commands.machines.order(Order::Cancel);
        }
        cx.notify();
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
            Leave::Swap(machine) => Some(machine.clone()),
            _ => None,
        };
        if self.confirm.is_some() {
            if swap.is_some() {
                self.warning = Some(strings::machines::ANSWER_FIRST.into());
                window.activate_window();
            }
            return false;
        }
        if !self.settings_can_close(swap.clone(), cx) {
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
            self.swapping.forgone.clear();
        }
        let unsaved = self.unsaved_answers();
        if !unsaved && (!drafting || self.swapping.forgone_session) {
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
        self.answers.iter().any(|(key, answers)| {
            let agreed = self.swapping.forgone.get(key);
            (!answers.drafts.is_empty() || answers.pending())
                && !agreed.is_some_and(|agreed| std::sync::Arc::ptr_eq(agreed, answers))
        })
    }

    pub(crate) fn agree_to_lose(
        &mut self,
        machine: Machine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The question names one of them, so the other is asked about next.
        if self.unsaved_answers() {
            self.swapping.forgone = self.answers.clone();
        } else {
            self.swapping.forgone_session = self.lost();
        }
        self.swap(machine, window, cx);
    }
}
