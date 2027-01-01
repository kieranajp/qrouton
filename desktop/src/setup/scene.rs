use super::stack::Stack;
use crate::{theme::*, ui::crumb};
use gpui::{Div, FontWeight, SharedString, div, prelude::*, rgb};
use std::time::Instant;

pub(super) const PAGES: [(&str, &str); 6] = [
    (
        "Real work touches more than one repository",
        "A fix in the API often needs the web app and a shared library too. Your coding agent only sees the folder you started it in.",
    ),
    (
        "qrouton puts them in one session",
        "You pick the repositories a piece of work touches. The agent you already use gets all of them at once, some to change and some only to read.",
    ),
    (
        "Whose repositories do you work in?",
        "Pick them here once. Each session then takes only the ones it needs.",
    ),
    (
        "Work on several things at once",
        "Each session has its own Git worktree, so two agents can change the same repository without getting in each other’s way. There’s nothing to stash, and your own clones aren’t touched.",
    ),
    (
        "Research, plan, then implement",
        "Your agent finds out how things work, asks you what it can’t decide, and writes a plan before it changes any code. For a quick fix, just talk to it.",
    ),
    (
        "It remembers what it learned",
        "Research, specs and plans are saved as Markdown files. Agents in later sessions search them, so nobody has to work it out twice.",
    ),
];

fn at(t: f32, start: f32, len: f32) -> f32 {
    ((t - start) / len).clamp(0., 1.)
}
const CRUST: f32 = 5.;
const DARK: f32 = 0.4;
const CLONE_EDGE: u32 = 0x2e3246;
const REFUNDS: &str = "Prevent duplicate refunds";
const RETRIES: &str = "Provider retry rules";

/// How far a falling block is pressed onto its crust. It hits at `hit`, springs up until
/// `up`, then rests. Below zero, it stands higher than at rest.
fn press(x: f32, hit: f32, up: f32) -> f32 {
    let touch = hit - 0.1;
    if x < touch {
        0.
    } else if x < hit {
        CRUST * (x - touch) / 0.1
    } else if x < up {
        CRUST - 8. * (x - hit) / (up - hit)
    } else {
        -3. * (1. - x) / (1. - up)
    }
}

/// How a block looks part of the way through its movement.
#[derive(Clone, Copy, Debug)]
struct Pose {
    y: f32,
    crust: f32,
    seen: f32,
}
impl Pose {
    const REST: Self = Self {
        y: 0.,
        crust: CRUST,
        seen: 1.,
    };
    fn pressed(self, by: f32) -> Self {
        Self {
            y: self.y + by,
            crust: (self.crust - by).max(0.),
            ..self
        }
    }
    /// Dips under something that lands on it.
    fn bump(self, t: f32, start: f32, by: f32) -> Self {
        let k = at(t, start, 220.);
        self.pressed(by * (k / 0.3).min((1. - k) / 0.7))
    }
    fn set(self, block: Div, y: f32) -> Div {
        block
            .top(units(y + self.y))
            .border_b(units(self.crust))
            .opacity(self.seen)
    }
}
fn land(t: f32, start: f32, len: f32, from: f32) -> Pose {
    let x = at(t, start, len);
    let fall = (x / 0.54).min(1.);
    Pose {
        y: from * (1. - fall * fall),
        seen: at(x, 0., 0.25),
        ..Pose::REST
    }
    .pressed(press(x, 0.64, 0.82))
}
fn card(x: f32, y: f32, width: f32) -> Div {
    column()
        .absolute()
        .left(units(x))
        .top(units(y))
        .w(units(width))
        .gap(units(6.))
        .bg(rgb(RAISED))
        .rounded(units(RADIUS))
        .border_b(units(CRUST))
        .border_color(rgb(SHELL))
        .py(units(10.))
        .px(units(12.))
}
/// A card with rows of its own, which stands for a session, a stage or a folder.
fn sheet(x: f32, y: f32, width: f32) -> Div {
    card(x, y, width)
        .gap_0()
        .bg(rgb(SESSION_SELECTED))
        .pt(units(11.))
        .px(units(13.))
        .pb(units(13.))
}
fn line() -> Div {
    row().flex_none().min_h(units(27.)).gap(units(9.))
}
fn name(name: &'static str) -> Div {
    div().flex_1().min_w_0().truncate().child(name)
}
/// A session's crumb, its name and its branch.
fn session(tile: Div, gap: f32, title: &'static str, branch: &'static str) -> Div {
    row().flex_1().min_w_0().gap(units(gap)).child(tile).child(
        column()
            .flex_1()
            .min_w_0()
            .gap_0()
            .child(
                name(title)
                    .flex_none()
                    .text_color(rgb(BRIGHT))
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(
                ROW_DETAIL
                    .apply(mono(div()))
                    .truncate()
                    .text_color(rgb(QUIET))
                    .child(branch),
            ),
    )
}
type Hops<'a> = &'a [(f32, f32, f32, f32, f32)];
fn agent(t: f32, x: f32, y: f32, hops: Hops, waiting: bool) -> Div {
    let (mut dx, mut dy, mut squash) = (x, y, 0.);
    for &(nx, ny, start, len, height) in hops {
        if t < start {
            break;
        }
        let k = at(t, start, len);
        dx += (nx - dx) * k;
        dy += (ny - dy) * k - 4. * height * k * (1. - k);
        squash = if k == 1. {
            1. - at(t, start + len, 110.)
        } else {
            0.
        };
    }
    div()
        .absolute()
        .left(units(dx))
        .top(units(dy + 4. * squash))
        .w(units(16. + 3. * squash))
        .h(units(19. - 4. * squash))
        .rounded(units(2.))
        .bg(rgb(if waiting { GOLD } else { PEACH }))
        .border_b(units(4.))
        .border_color(rgb(if waiting { 0xa8946c } else { 0xb8764f }))
}
/// The document the agent brings back, and how it comes and goes above it.
fn carried(t: f32) -> Option<Div> {
    let x = at(t, 3080., 1000.);
    (x > 0. && x < 1.).then(|| {
        let (come, leave) = ((x / 0.12).min(1.), at(x, 0.85, 0.15));
        div()
            .absolute()
            .left(units(-3.))
            .top(units(-19. + 8. * (1. - come) + 14. * leave))
            .opacity(come - leave)
            .child(tag("R1").whitespace_nowrap())
    })
}
/// Something that lands like a rubber stamp, large and then to size. It holds its final
/// size in the row throughout.
fn stamped(t: f32, start: f32, mark: impl Fn(f32) -> Div) -> Div {
    let x = at(t, start, 210.);
    let size = if x < 0.6 {
        1.7 - 0.78 * x / 0.6
    } else {
        0.92 + 0.08 * (x - 0.6) / 0.4
    };
    let over = row()
        .absolute()
        .top(units(-20.))
        .bottom(units(-20.))
        .left(units(-50.))
        .right(units(-50.))
        .justify_center()
        .opacity(at(x, 0., 0.6))
        .child(mark(size));
    div()
        .relative()
        .flex_none()
        .child(mark(1.).when(x < 1., |d| d.opacity(0.)))
        .when(x < 1., |d| d.child(over))
}
fn word(word: &'static str, color: u32, size: f32) -> Div {
    Metrics(CAPTION.0 * size, CAPTION.1 * size)
        .apply(div())
        .flex_none()
        .whitespace_nowrap()
        .text_color(rgb(color))
        .child(word)
}
/// Whether a session may change a repository.
fn role(edit: bool, t: f32, start: f32) -> Div {
    let (name, color, face) = if edit {
        ("Edit", GREEN, 0x22301f)
    } else {
        ("Read only", ON_KEY, RAISED)
    };
    stamped(t, start, |size| {
        word(name, color, size)
            .pt(units(size))
            .px(units(7. * size))
            .pb(units(2. * size))
            .rounded(units(2.))
            .bg(rgb(face))
    })
}
fn terminal(mut block: Div, t: f32, lines: &[(f32, &str)]) -> Div {
    block = mono(block).gap_0().bg(rgb(SHELL)).border_color(rgb(RAISED));
    for &(start, line) in lines {
        let shown = line
            .chars()
            .take(((t - start) / 15.) as usize)
            .collect::<String>();
        block = block.child(
            CODE.apply(div())
                .h(units(21.))
                .text_color(rgb(if line.starts_with('>') { DIM } else { BRIGHT }))
                .child(shown),
        );
    }
    block
}
pub(super) const REPOS: [&str; 6] = [
    "payments-api",
    "merchant-web",
    "provider-sdk",
    "infra",
    "dotfiles",
    "qrouton",
];
fn repository(name: impl Into<SharedString>) -> Div {
    row()
        .min_w_0()
        .gap(units(9.))
        .child(icon(Icon::Folder, ON_KEY))
        .child(div().min_w_0().truncate().child(name.into()))
}
/// `tight` goes from 0 to 1 as the window narrows, and draws the blocks closer together.
fn story(mut d: Div, t: f32, together: bool, tight: f32) -> Div {
    let pictures = [(452., 46.), (668., 30.), (640., 118.), (494., 182.)]
        .map(|(x, y)| (x - tight * (52. + (x - 452.) / 9.), y));
    let terminal_width = 340. - 50. * tight;
    let session_x = 416. - 70. * tight;
    let arrive = |i: usize| 620. + i as f32 * 260.;
    if together {
        let x = at(t, 0., 460.);
        let rise = if x < 0.72 {
            307. * (1. - x / 0.72).powi(2) - 7.
        } else {
            -7. * (1. - x) / 0.28
        };
        let session = (0..3).fold(
            Pose {
                y: rise,
                ..Pose::REST
            },
            |pose, i| pose.bump(t, arrive(i) + 270., 3.),
        );
        d = d
            .child(
                session
                    .set(card(session_x, 0., 308.), 34.)
                    .bg(rgb(SESSION_SELECTED))
                    .border_color(rgb(BLUE))
                    .h(units(233. + session.crust))
                    .py(units(12.))
                    .px(units(14.))
                    .child(
                        self::session(
                            crumb(REFUNDS, (30., 28.), 20., STRONG.hover, (4., 0x3b3f55)),
                            11.,
                            REFUNDS,
                            "fix/duplicate-refunds",
                        )
                        .flex_none(),
                    ),
            )
            .child(terminal(
                card(36., 34., terminal_width).h(units(233. + CRUST)),
                t,
                &[
                    (0., "> Stop customers getting two refunds"),
                    (0., ""),
                    (1110., "Read payments-api"),
                    (1370., "Read merchant-web"),
                    (1630., "Read provider-sdk"),
                    (0., ""),
                    (1980., "The fix needs both the API and"),
                    (2350., "the web app. I’ll change them"),
                    (2720., "together."),
                ],
            ));
    } else {
        d = d.child(terminal(
            land(t, 0., 460., -230.).set(card(36., 0., terminal_width), 54.),
            t,
            &[
                (800., "> Stop customers getting two refunds"),
                (0., ""),
                (2180., "I’ve fixed payments-api."),
                (3450., "I can’t see merchant-web or"),
                (3950., "provider-sdk from here."),
            ],
        ))
    }
    for (i, (mut x, mut y)) in pictures.into_iter().enumerate() {
        let mut width = 178.;
        let mut pose;
        let mut joined = 0.;
        let mut tag = None;
        if !together {
            pose = land(t, [230., 410., 320., 140.][i], 480., -260.);
            if i == 0 {
                pose = pose.bump(t, 2000., 4.);
            } else {
                pose.seen *= 1. - (1. - DARK) * (1. - (1. - at(t, 1500., 320.)).powi(2));
            }
            if i == 1 {
                let k = at(t, 3090., 260.);
                x += 5. * (k / 0.3).min((1. - k) / 0.7);
            }
        } else if i == 3 {
            let k = at(t, 0., 420.);
            x += (758. - 90. * tight - x) * k;
            y += (154. - y) * k;
            width -= (62. + 24. * tight) * k;
            pose = Pose {
                seen: DARK,
                ..Pose::REST
            };
        } else {
            let start = arrive(i);
            let k = at(t, start, 0.58 * 420.);
            x += (session_x + 16. - x) * k;
            y += (104. + 50. * i as f32 - y) * k - 46. * 4. * k * (1. - k);
            width += 98. * k;
            pose = Pose::REST.pressed(press(at(t, start, 420.), 0.68, 0.84));
            if i > 0 {
                pose.seen = DARK + (1. - DARK) * at(t, start, 168.);
            }
            joined = k;
            // A block in the air is too narrow for its name and its role.
            tag = (k == 1.).then(|| role(i < 2, t, start + 400.));
        }
        let fade = |from, to| rgb(from).blend(rgb(to).opacity(joined));
        d = d.child(
            pose.set(card(x, 0., width), y)
                .h(units(38. + pose.crust))
                .py_0()
                .bg(fade(RAISED, EDGE))
                .border_color(fade(SHELL, CLONE_EDGE))
                .flex_row()
                .items_center()
                .justify_between()
                .child(repository(REPOS[i]))
                .children(tag),
        )
    }
    let top = 600. - 52. * tight;
    if together {
        let to = session_x + 274.;
        d.child(agent(t, top, 27., &[(to, 15., 330., 460., 10.)], false))
    } else {
        d.when(t >= 1450., |d| {
            d.child(agent(
                t,
                348.,
                35.,
                &[
                    (top, 27., 1600., 420., 22.),
                    (pictures[1].0 - 14., 39., 2850., 260., 14.),
                    (top, 27., 3130., 280., 14.),
                ],
                false,
            ))
        })
    }
}
/// Below this height, the first two scenes make room for the words under them.
pub(super) const SHORT: f32 = 530.;
/// When each scene has come to rest, in milliseconds.
pub(super) const ENDS: [f32; 6] = [4300., 3100., 1600., 3500., 4450., 5000.];

/// One scene, `t` milliseconds in, in a window of a size in units. The third shows `stack`.
pub(super) fn stage(
    page: usize,
    t: f32,
    (width, height): (f32, f32),
    stack: &Stack,
    now: Instant,
) -> Div {
    let mut d = div()
        .relative()
        .flex_none()
        .overflow_hidden()
        .bg(rgb(STRIP));
    if page < 2 {
        let tall = match (page, height < SHORT) {
            (0, false) => 258.,
            (0, true) => 230.,
            (_, false) => 316.,
            (_, true) => 282.,
        };
        let tight = at(920. - width, 0., 120.);
        return story(d.w_full().h(units(tall)), t, page == 1, tight);
    }
    d = d.w(units(397.)).h_full();
    match page {
        2 => stack.draw(d, t, now),
        3 => {
            let rest = |i: usize| 169. + 87. * i as f32;
            let wire = || div().absolute().bg(rgb(SWITCH_FACE));
            for i in 0..3 {
                let arm = rest(i) + 29.;
                let top = if i == 0 { 142. } else { arm - 85. };
                let grown = at(t, 620. + 300. * i as f32, 260.);
                d = d
                    .child(
                        wire()
                            .left(units(47.))
                            .top(units(top))
                            .w(units(2.))
                            .h(units((arm + 2. - top) * grown)),
                    )
                    .when(grown == 1., |d| {
                        d.child(
                            wire()
                                .left(units(47.))
                                .top(units(arm))
                                .w(units(17.))
                                .h(units(2.)),
                        )
                    });
            }
            // Each one slides out from under the clone and the worktrees above it.
            for (i, (name, branch)) in [
                (REFUNDS, "fix/duplicate-refunds"),
                ("Invoice PDF layout", "feat/invoice-pdf-layout"),
                ("Rotate staging keys", "4f2a9c1"),
            ]
            .into_iter()
            .enumerate()
            .rev()
            {
                let x = at(t, 560. + 300. * i as f32, 420.);
                let mut pose = Pose {
                    seen: at(x, 0., 0.15),
                    ..Pose::REST
                }
                .pressed(press(x, 0.72, 0.86));
                if i < 2 {
                    pose = pose.bump(t, 1760. + 120. * i as f32, 3.);
                }
                let slid = (x / 0.62).min(1.);
                let tile = crumb(name, (26., 25.), 17., EDGE, (KEY_DEPTH, CLONE_EDGE));
                d = d.child(
                    pose.set(sheet(64., 0., 297.), 98. + (rest(i) - 98.) * slid * slid)
                        .h(units(60. + pose.crust))
                        .py_0()
                        .flex_row()
                        .items_center()
                        .gap(units(9.))
                        .child(session(tile, 12., name, branch))
                        .child(role(i < 2, t, 980. + 300. * i as f32)),
                )
            }
            let clone = (0..3).fold(land(t, 0., 460., -260.), |pose, i| {
                pose.bump(t, 520. + 300. * i as f32, 4.)
            });
            d = d.child(
                clone
                    .set(card(36., 0., 325.), 98.)
                    .h(units(44. + clone.crust))
                    .py_0()
                    .px(units(13.))
                    .bg(rgb(EDGE))
                    .border_color(rgb(CLONE_EDGE))
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(repository("payments-api"))
                    .child(word("Cloned once", DIM, 1.)),
            );
            for i in [0., 1.] {
                let y = 150. + 87. * i;
                d = d.child(agent(
                    t - i * 120.,
                    414.,
                    y,
                    &[
                        (322., y, 1460., 300., 14.),
                        (262., y, 2020., 230., 11.),
                        (192., y, 2300., 230., 11.),
                        (262., y, 2660., 230., 11.),
                        (322., y, 2940., 230., 11.),
                    ],
                    false,
                ));
            }
            d.child(
                small()
                    .absolute()
                    .left(units(36.))
                    .top(units(429.))
                    .opacity(at(t, 1650., 250.))
                    .child("One clone, three worktrees."),
            )
        }
        4 => {
            let stage = |i: usize, title: &'static str, color, y, face| {
                let start = [0., 1250., 3050.][i];
                let pose = land(t, start, 460., if i == 0 { -260. } else { 64. }).bump(
                    t,
                    [650., 1800., 3600.][i],
                    3.,
                );
                pose.set(sheet(36., 0., 325.), y)
                    .h(units(face + pose.crust))
                    .pl(units(15.))
                    .child(
                        row()
                            .flex_none()
                            .gap(units(10.))
                            .mb(units(5.))
                            .child(div().flex_none().size(units(11.)).bg(rgb(color)))
                            .child(heading(Metrics(16., 21.)).child(title)),
                    )
            };
            let shown = |start| line().opacity(at(t, start, 230.));
            let d = d
                .child(
                    stage(0, "Research", RESEARCH, 109., 77.)
                        .child(shown(800.).child(tag("R1")).child(name(RETRIES))),
                )
                .child(
                    stage(1, "Plan", PLAN, 212., 104.)
                        .child(
                            shown(1950.)
                                .child(tag("S1"))
                                .child(name("Which key should retries use?"))
                                .child(stamped(t, 2130., |size| word("Asks you", GOLD, size))),
                        )
                        .child(
                            shown(2820.)
                                .child(tag("P1"))
                                .child(name("Reuse the refund key"))
                                .child(word("2 phases", DIM, 1.)),
                        ),
                )
                .child(
                    stage(2, "Implement", GREEN, 342., 104.)
                        .child(
                            shown(3700.)
                                .child(icon(Icon::Done, GREEN))
                                .child(name("Phase 1"))
                                .child(stamped(t, 4050., |size| word("Tests pass", DIM, size))),
                        )
                        .child(
                            shown(4200.)
                                .child(
                                    div()
                                        .flex_none()
                                        .mx(units(3.))
                                        .size(units(10.))
                                        .border(units(1.5))
                                        .border_color(rgb(GREEN)),
                                )
                                .child(name("Phase 2"))
                                .child(word("Working", DIM, 1.)),
                        ),
                );
            d.child(agent(
                t,
                320.,
                -170.,
                &[
                    (320., 90., 330., 320., 0.),
                    (280., 90., 850., 220., 18.),
                    (320., 90., 1080., 220., 18.),
                    (320., 193., 1480., 320., 26.),
                    (320., 323., 3270., 330., 26.),
                    (280., 323., 3880., 220., 18.),
                    (320., 323., 4110., 220., 18.),
                ],
                (2130.0..2830.0).contains(&t),
            ))
        }
        _ => {
            let mut docs = (0..4)
                .fold(land(t, 0., 460., -300.), |pose, i| {
                    pose.bump(t, 730. + 170. * i as f32, 2.)
                })
                .set(sheet(36., 0., 325.), 121.)
                .border_color(rgb(BLUE))
                .child(
                    CODE.apply(mono(row()))
                        .flex_none()
                        .h(units(20.))
                        .gap(units(10.))
                        .mb(units(7.))
                        .text_color(rgb(TEXT))
                        .child(icon(Icon::Folder, DIM))
                        .child("~/qrouton/thoughts"),
                );
            for (i, (id, title, month)) in [
                ("R1", RETRIES, "Oct"),
                ("S1", REFUNDS, "Oct"),
                ("P1", REFUNDS, "Oct"),
                ("R1", "How invoices are printed", "Nov"),
            ]
            .into_iter()
            .enumerate()
            {
                let x = at(t, 430. + 170. * i as f32, 380.);
                let drop = if x < 0.8 {
                    193. * (x / 0.8).powi(2) - 190.
                } else {
                    3. * (1. - x) / 0.2
                };
                docs = docs.child(
                    line()
                        .mx(units(-6.))
                        .px(units(6.))
                        .relative()
                        .top(units(drop))
                        .opacity(at(x, 0., 0.3))
                        .when(i == 0 && (2980.0..3880.0).contains(&t), |d| {
                            d.bg(rgb(SELECTION))
                        })
                        .child(tag(id))
                        .child(name(title))
                        .child(word(month, DIM, 1.)),
                )
            }
            d.child(docs)
                .child(terminal(
                    land(t, 1450., 460., 240.)
                        .bump(t, 3780., 3.)
                        .set(card(36., 0., 325.), 314.),
                    t,
                    &[
                        (1950., "> Refunds are timing out"),
                        (0., ""),
                        (3980., "We looked into this in October."),
                        (4540., "Read R1   Provider retry rules"),
                    ],
                ))
                .when(t >= 1890., |d| {
                    d.child(
                        agent(
                            t,
                            320.,
                            205.,
                            &[
                                (320., 295., 1900., 260., 0.),
                                (294., 163., 2560., 460., 34.),
                                (320., 295., 3300., 480., 40.),
                            ],
                            false,
                        )
                        .children(carried(t)),
                    )
                })
        }
    }
}

pub(super) fn owned(name: &str, y: f32) -> Div {
    card(36., y, 325.).child(repository(name.to_owned()))
}
/// A block of the stack that lands at `start`, and dips when the agent lands on it.
pub(super) fn stacked(name: &str, y: f32, t: f32, start: f32, hit: Option<f32>) -> Div {
    let mut pose = land(t, start, 480., -480.);
    if let Some(hit) = hit {
        pose = pose.bump(t, hit, 4.);
    }
    pose.set(owned(name, 0.), y)
}
/// The agent on top of a stack of `count`.
pub(super) fn rider(t: f32, count: f32, y: f32) -> Div {
    agent(
        t,
        320.,
        y - 326.,
        &[
            (320., y, count * 95. + 160., 330., 0.),
            (320., y, count * 95. + 640., 240., 16.),
        ],
        false,
    )
}

/// Four empty places, for when no repositories can be shown.
pub(super) fn wells(d: Div) -> Div {
    d.children((0..4).map(|i| {
        div()
            .absolute()
            .left(units(36.))
            .top(units(174. + 54. * i as f32))
            .w(units(325.))
            .h(units(36.))
            .rounded(units(RADIUS))
            .bg(rgb(WELL_DEEP))
            .border_t(units(3.))
            .border_color(rgb(0x070910))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    // Catches a block that lands without its crust closing, springs back wrong, or lifts off the
    // floor as it does either.
    #[test]
    fn a_landing_block_closes_its_crust_springs_back_and_rests() {
        for (x, crust) in [(0.64, 0.), (0.82, 8.), (1., CRUST)] {
            let pose = land(480. * x, 0., 480., -260.);
            assert!((pose.crust - crust).abs() < 0.01, "{x} {pose:?}");
            assert!((pose.y + pose.crust - CRUST).abs() < 0.01, "{x} {pose:?}");
        }
        let dipped = Pose::REST.bump(66., 0., 4.);
        assert!((dipped.y - 4.).abs() < 0.01 && (dipped.crust - 1.).abs() < 0.01);
        assert_eq!(Pose::REST.bump(220., 0., 4.).y, 0.);
        assert!(carried(3079.).is_none() && carried(3600.).is_some() && carried(4080.).is_none());
    }
}
