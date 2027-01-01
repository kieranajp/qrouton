use super::scene::{self, REPOS};
use gpui::{Div, prelude::*};
use std::time::Instant;

/// How long a block takes to fall away, or to close the gap one left.
const MOVE: f32 = 360.;
const STEP: f32 = 54.;
const MOST: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    /// It moves only with the scene.
    Still,
    Slide(f32, Instant),
    Drop(f32, Instant),
}

/// An owner and one of its repositories.
type Name = (String, String);

#[derive(Clone, Debug)]
struct Block {
    name: Name,
    y: f32,
    motion: Motion,
}

/// The repositories in the third picture, and any still on their way in or out.
#[derive(Default)]
pub(super) struct Stack {
    blocks: Vec<Block>,
    falling: Vec<(Block, Instant)>,
    /// Whether to show empty places when there is nothing to stack.
    wells: bool,
    rider: Option<(f32, Instant)>,
}

fn since(now: Instant, start: Instant) -> f32 {
    now.saturating_duration_since(start).as_secs_f32() * 1000.
}
fn slide(from: f32, to: f32, start: Instant, now: Instant) -> f32 {
    let k = (since(now, start) / MOVE).min(1.);
    from + (to - from) * (1. + (k - 1.).powi(2) * (2. * k - 1.))
}

impl Block {
    fn top(&self, now: Instant) -> f32 {
        match self.motion {
            Motion::Slide(from, start) => slide(from, self.y, start, now),
            _ => self.y,
        }
    }
}

/// Takes names from each owner in turn until there are enough, and keeps each owner's together.
/// The samples stand in when GitHub gave none.
pub(super) fn share(owners: &[(&str, &[String])]) -> Vec<Name> {
    let mut taken = vec![0; owners.len()];
    for round in 0..MOST {
        for (i, (_, names)) in owners.iter().enumerate() {
            if taken.iter().sum::<usize>() < MOST && round < names.len() {
                taken[i] += 1;
            }
        }
    }
    let shared: Vec<_> = owners
        .iter()
        .zip(taken)
        .flat_map(|((owner, names), n)| {
            names[..n]
                .iter()
                .map(|name| (owner.to_string(), name.clone()))
        })
        .collect();
    if shared.is_empty() && !owners.is_empty() {
        samples()
    } else {
        shared
    }
}

pub(super) fn samples() -> Vec<Name> {
    REPOS.map(|name| (String::new(), name.to_owned())).into()
}

impl Stack {
    /// Changes the picture at once, for the scene to bring in.
    pub fn set(&mut self, names: Vec<Name>, now: Instant) {
        self.show(names, now);
        self.rest();
    }

    /// Ends every movement, so that the scene can play from the start.
    pub fn rest(&mut self) {
        self.falling.clear();
        self.rider = None;
        for block in &mut self.blocks {
            block.motion = Motion::Still;
        }
    }

    /// Moves from whatever is showing: lost names fall, new ones land and the rest close up.
    pub fn show(&mut self, names: Vec<Name>, now: Instant) {
        let before = self.first();
        let top = 120. + STEP / 2. * (MOST - names.len().min(MOST)) as f32;
        let mut old = std::mem::take(&mut self.blocks);
        let count = names.len();
        for (i, name) in names.into_iter().enumerate() {
            let y = top + STEP * i as f32;
            let motion = match old.iter().position(|b| b.name == name) {
                Some(at) => {
                    let was = old.remove(at);
                    if was.y == y {
                        was.motion
                    } else {
                        Motion::Slide(was.top(now), now)
                    }
                }
                None => Motion::Drop((count - 1 - i) as f32 * 95., now),
            };
            self.blocks.push(Block { name, y, motion });
        }
        self.falling.retain(|(_, start)| since(now, *start) < MOVE);
        self.falling.extend(old.into_iter().map(|mut block| {
            block.y = block.top(now);
            (block, now)
        }));
        self.rider = before
            .filter(|y| Some(*y) != self.first())
            .map(|y| (y, now));
        self.wells = true;
    }

    fn first(&self) -> Option<f32> {
        self.blocks.first().map(|b| b.y)
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.falling
            .iter()
            .any(|(_, start)| since(now, *start) < MOVE)
            || self.blocks.iter().any(|b| match b.motion {
                Motion::Still => false,
                Motion::Slide(_, start) => since(now, start) < MOVE,
                Motion::Drop(delay, start) => since(now, start) < delay + 480.,
            })
    }

    /// `t` is how far into the scene it is. Changes since then keep their own time.
    pub fn draw(&self, mut d: Div, t: f32, now: Instant) -> Div {
        if self.blocks.is_empty() && self.wells {
            d = scene::wells(d);
        }
        for (block, start) in &self.falling {
            let t = since(now, *start);
            let k = (t / MOVE).min(1.);
            if k < 1. {
                d = d.child(
                    scene::owned(&block.name.1, block.y + 330. * k * k)
                        .opacity((1. - t / 300.).max(0.)),
                );
            }
        }
        let last = self.blocks.len() as f32;
        for (i, block) in self.blocks.iter().enumerate() {
            let (t, start) = match block.motion {
                Motion::Drop(delay, start) => (since(now, start), delay),
                Motion::Slide(..) => (f32::MAX, 0.),
                Motion::Still => (t, (last - 1. - i as f32) * 95.),
            };
            d = d.child(scene::stacked(
                &block.name.1,
                block.top(now),
                t,
                start,
                (i == 0 && block.motion == Motion::Still).then_some(last * 95. + 490.),
            ));
        }
        d.children(self.first().map(|top| {
            let y = self
                .rider
                .map_or(top, |(from, start)| slide(from, top, start, now));
            scene::rider(t, last, y - 19.)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    // Catches an owner turned off leaving its repositories behind, or taking another's with it.
    #[test]
    fn only_the_owner_turned_off_loses_its_blocks() {
        let own = ["dotfiles", "qrouton"].map(String::from);
        let org = ["a", "b", "c", "d", "e", "f"].map(String::from);
        let both = share(&[("harbour", &org), ("octo", &own)]);
        assert_eq!(both.len(), MOST);
        assert_eq!(both.iter().filter(|(o, _)| o == "octo").count(), 2);
        assert_eq!(share(&[("octo", &[])]), samples());
        assert!(share(&[]).is_empty());

        let start = Instant::now();
        let mut stack = Stack::default();
        stack.set(both, start);
        assert!(!stack.moving(start));
        let now = start + Duration::from_secs(2);
        stack.show(share(&[("octo", &own)]), now);
        assert_eq!(stack.falling.len(), 4);
        assert!(stack.falling.iter().all(|(b, _)| b.name.0 == "harbour"));
        assert!(stack.blocks.iter().all(|b| b.name.0 == "octo"));
        assert!(stack.moving(now + Duration::from_millis(359)));
        assert!(!stack.moving(now + Duration::from_millis(361)));
    }
}
