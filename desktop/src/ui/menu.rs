use super::*;
use gpui::{Keystroke, SharedString};

#[derive(Default, Clone)]
pub(crate) struct MenuFocus(Rc<RefCell<Vec<(SharedString, FocusHandle)>>>);

impl MenuFocus {
    pub(super) fn add(&self, name: SharedString, handle: FocusHandle) {
        self.0.borrow_mut().push((name, handle));
    }

    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    pub fn navigate(&self, stroke: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
        let items = self.0.borrow();
        if items.is_empty()
            || stroke.modifiers.control
            || stroke.modifiers.alt
            || stroke.modifiers.platform
        {
            return false;
        }
        let current = items.iter().position(|(_, focus)| focus.is_focused(window));
        let next = current.map_or(0, |i| (i + 1) % items.len());
        let index = match stroke.key.as_str() {
            "down" => next,
            "up" => (current.unwrap_or(0) + items.len() - 1) % items.len(),
            "home" => 0,
            "end" => items.len() - 1,
            key if key.chars().count() == 1 => {
                let key = key.to_lowercase();
                let Some(i) = (next..items.len())
                    .chain(0..next)
                    .find(|&i| items[i].0.to_lowercase().starts_with(&key))
                else {
                    return true;
                };
                i
            }
            _ => return false,
        };
        items[index].1.focus(window, cx);
        true
    }
}

impl Control {
    pub(crate) fn menu_focus(mut self, menu: &MenuFocus) -> Self {
        self.menu = Some(menu.clone());
        let link = self.role != Role::MenuItem;
        self.content(|el| el.when(link, menu_item))
    }
}
