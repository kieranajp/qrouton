use crate::theme::*;
use gpui::{App, Div, Window, div, prelude::*, rgb};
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
fn land(t: f32, start: f32) -> f32 {
    let x = at(t, start, 480.);
    if x < 0.64 {
        -260. * (1. - (x / 0.64).powi(2))
    } else if x < 0.82 {
        5. - 8. * (x - 0.64) / 0.18
    } else {
        -3. * (1. - x) / 0.18
    }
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
        .border_b(units(5.))
        .border_color(rgb(SHELL))
        .py(units(10.))
        .px(units(12.))
}
fn agent(t: f32, x: f32, y: f32, hops: &[(f32, f32, f32, f32, f32)], waiting: bool) -> Div {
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
const REPOS: [&str; 6] = [
    "payments-api",
    "merchant-web",
    "provider-sdk",
    "infra",
    "dotfiles",
    "qrouton",
];
fn repository(name: &'static str) -> Div {
    row()
        .gap(units(9.))
        .child(icon(Icon::Folder, ON_KEY))
        .child(name)
}
fn story(mut d: Div, t: f32, together: bool) -> Div {
    let pictures = [(452., 46.), (668., 30.), (640., 118.), (494., 182.)];
    if together {
        d = d
            .child(
                card(416., 34. - land(t, 0.), 308.)
                    .bg(rgb(SESSION_SELECTED))
                    .border_color(rgb(BLUE))
                    .h(units(238.))
                    .child(heading(SESSION).child("Prevent duplicate refunds"))
                    .child(small().child("fix/duplicate-refunds")),
            )
            .child(terminal(
                card(36., 34., 340.),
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
            card(36., 54. + land(t, 0.), 340.),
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
        let mut muted = i > 0 && t >= 1500.;
        let mut role = "";
        if together {
            let k = at(t, if i == 3 { 0. } else { 620. + i as f32 * 260. }, 420.);
            x += ((if i == 3 { 758. } else { 432. }) - x) * k;
            y += ((if i == 3 { 154. } else { 104. + 50. * i as f32 }) - y) * k
                - 46. * 4. * k * (1. - k);
            width += if i == 3 { -62. * k } else { 98. * k };
            muted = i == 3;
            if k == 1. && i < 3 {
                role = if i == 2 { "Read only" } else { "Edit" }
            }
        } else {
            y += land(t, [230., 410., 320., 140.][i])
        }
        d = d.child(
            card(x, y, width)
                .flex_row()
                .justify_between()
                .when(muted, |d| d.opacity(0.4))
                .child(repository(REPOS[i]))
                .child(
                    small()
                        .text_color(rgb(if i == 2 { ON_KEY } else { GREEN }))
                        .child(role),
                ),
        )
    }
    if together {
        d.child(agent(t, 600., 27., &[(690., 15., 330., 460., 10.)], false))
    } else {
        d.when(t >= 1450., |d| {
            d.child(agent(
                t,
                348.,
                35.,
                &[
                    (600., 27., 1600., 420., 22.),
                    (654., 39., 2850., 260., 14.),
                    (600., 27., 3130., 280., 14.),
                ],
                false,
            ))
        })
    }
}
pub(super) fn stage(page: usize, started: Option<Instant>, window: &mut Window, cx: &App) -> Div {
    let end = [4300., 3100., 1600., 3500., 4450., 5000.][page];
    let t = if cx.reduce_motion() {
        end
    } else {
        started.map_or(end, |time| time.elapsed().as_secs_f32() * 1000.)
    };
    if t < end {
        window.request_animation_frame()
    }
    let mut d = div()
        .relative()
        .flex_none()
        .overflow_hidden()
        .bg(rgb(0x11131d));
    if page < 2 {
        return story(
            d.w_full().h(units(if page == 0 { 258. } else { 316. })),
            t,
            page == 1,
        );
    }
    d = d.w(units(397.)).h_full();
    match page {
        2 => {
            for (i, name) in REPOS.into_iter().enumerate() {
                d = d.child(
                    card(
                        36.,
                        120. + 54. * i as f32 + land(t, (5 - i) as f32 * 95.),
                        325.,
                    )
                    .child(repository(name)),
                )
            }
            d.child(agent(
                t,
                320.,
                -225.,
                &[(320., 101., 730., 330., 0.), (320., 101., 1210., 240., 16.)],
                false,
            ))
        }
        3 => {
            d = d.child(
                card(36., 56. + land(t, 0.), 325.)
                    .child(repository("payments-api"))
                    .child(small().child("Cloned once")),
            );
            for (i, (name, branch)) in [
                ("Prevent duplicate refunds", "fix/duplicate-refunds · Edit"),
                ("Invoice PDF layout", "feat/invoice-pdf-layout · Edit"),
                ("Rotate staging keys", "4f2a9c1 · Read only"),
            ]
            .into_iter()
            .enumerate()
            {
                let k = at(t, 560. + 300. * i as f32, 420.);
                d = d.child(
                    card(65., 56. + (110. + 95. * i as f32) * k, 296.)
                        .opacity(k)
                        .child(name)
                        .child(small().child(branch)),
                )
            }
            for i in [0., 1.] {
                let y = 147. + 95. * i;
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
                    .left(units(85.))
                    .top(units(450.))
                    .opacity(at(t, 1650., 250.))
                    .child("One clone, three worktrees."),
            )
        }
        4 => {
            for (i, (name, detail, caption)) in [
                ("Research", "R1   Provider retry rules", ""),
                (
                    "Plan",
                    "S1   Which key should retries use?",
                    "P1   Reuse the refund key",
                ),
                ("Implement", "Phase 1   Tests pass", "Phase 2   Working"),
            ]
            .into_iter()
            .enumerate()
            {
                let start = [0., 1250., 3050.][i];
                d = d.child(
                    card(36., 86. + 128. * i as f32 + land(t, start), 325.)
                        .opacity(at(t, start, 150.))
                        .child(heading(SESSION).child(name))
                        .child(
                            div()
                                .opacity(at(t, [800., 1950., 3700.][i], 230.))
                                .child(detail),
                        )
                        .child(
                            small()
                                .opacity(at(t, [0., 2820., 4200.][i], 230.))
                                .child(caption),
                        ),
                )
            }
            d.child(agent(
                t,
                320.,
                -193.,
                &[
                    (320., 67., 330., 320., 0.),
                    (280., 67., 850., 220., 18.),
                    (320., 67., 1080., 220., 18.),
                    (320., 195., 1480., 320., 26.),
                    (320., 323., 3270., 330., 26.),
                    (280., 323., 3880., 220., 18.),
                    (320., 323., 4110., 220., 18.),
                ],
                (2130.0..2830.0).contains(&t),
            ))
        }
        _ => {
            let mut docs =
                card(36., 86. + land(t, 0.), 325.).child(mono(div()).child("~/qrouton/thoughts"));
            for (i, (id, name)) in [
                ("R1", "Provider retry rules"),
                ("S1", "Prevent duplicate refunds"),
                ("P1", "Prevent duplicate refunds"),
                ("R1", "How invoices are printed"),
            ]
            .into_iter()
            .enumerate()
            {
                let start = 430. + 170. * i as f32;
                docs = docs.child(
                    row()
                        .relative()
                        .top(units(land(t, start)))
                        .opacity(at(t, start, 110.))
                        .when(i == 0 && (2980.0..3880.0).contains(&t), |d| {
                            d.bg(rgb(SELECTION))
                        })
                        .child(tag(id))
                        .child(name),
                )
            }
            d.child(docs)
                .child(terminal(
                    card(36., 322. - land(t, 1450.), 325.),
                    t,
                    &[
                        (1950., "> Refunds are timing out"),
                        (0., ""),
                        (3980., "We looked into this in October."),
                        (4540., "Read R1   Provider retry rules"),
                    ],
                ))
                .when(t >= 1890., |d| {
                    d.child(agent(
                        t,
                        320.,
                        213.,
                        &[
                            (320., 303., 1900., 260., 0.),
                            (294., 120., 2560., 460., 34.),
                            (320., 303., 3300., 480., 40.),
                        ],
                        false,
                    ))
                })
        }
    }
}
