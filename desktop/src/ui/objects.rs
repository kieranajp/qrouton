use crate::theme::OBJECT_INKS;
use gpui::{Bounds, Pixels, Window, fill, point, px, rgb, size};
use qrouton_rpc::v1::{SessionInk, SessionObject, SessionRow};

/// The most cells an object has on a side.
const SIDE: f32 = 12.;
// Hashed picks draw from the first release's values alone, so these counts stay
// fixed when values are added.
const HASHED_OBJECTS: u32 = 32;
const HASHED_INKS: u32 = 8;

/// A colour and its darker shade.
pub(crate) type Ink = (u32, u32);

/// `#` is the ink, `+` its shade and `.` empty.
fn grid(object: SessionObject) -> Option<&'static str> {
    use SessionObject::*;
    Some(match object {
        Unspecified => return None,
        Croissant => include_str!("../../assets/objects/croissant.txt"),
        Toaster => include_str!("../../assets/objects/toaster.txt"),
        Teapot => include_str!("../../assets/objects/teapot.txt"),
        Mug => include_str!("../../assets/objects/mug.txt"),
        Potion => include_str!("../../assets/objects/potion.txt"),
        CocktailGlass => include_str!("../../assets/objects/cocktail_glass.txt"),
        WineBottle => include_str!("../../assets/objects/wine_bottle.txt"),
        Jacket => include_str!("../../assets/objects/jacket.txt"),
        TopHat => include_str!("../../assets/objects/top_hat.txt"),
        Boot => include_str!("../../assets/objects/boot.txt"),
        Glasses => include_str!("../../assets/objects/glasses.txt"),
        Lamp => include_str!("../../assets/objects/lamp.txt"),
        Key => include_str!("../../assets/objects/key.txt"),
        Umbrella => include_str!("../../assets/objects/umbrella.txt"),
        Scissors => include_str!("../../assets/objects/scissors.txt"),
        AlarmClock => include_str!("../../assets/objects/alarm_clock.txt"),
        Cactus => include_str!("../../assets/objects/cactus.txt"),
        Armchair => include_str!("../../assets/objects/armchair.txt"),
        Magnet => include_str!("../../assets/objects/magnet.txt"),
        FloppyDisk => include_str!("../../assets/objects/floppy_disk.txt"),
        Dumbbell => include_str!("../../assets/objects/dumbbell.txt"),
        Spade => include_str!("../../assets/objects/spade.txt"),
        Book => include_str!("../../assets/objects/book.txt"),
        Gamepad => include_str!("../../assets/objects/gamepad.txt"),
        D6 => include_str!("../../assets/objects/d6.txt"),
        Cat => include_str!("../../assets/objects/cat.txt"),
        Guitar => include_str!("../../assets/objects/guitar.txt"),
        Microphone => include_str!("../../assets/objects/microphone.txt"),
        Rocket => include_str!("../../assets/objects/rocket.txt"),
        SailingBoat => include_str!("../../assets/objects/sailing_boat.txt"),
        Anchor => include_str!("../../assets/objects/anchor.txt"),
        LightBulb => include_str!("../../assets/objects/light_bulb.txt"),
    })
}

fn ink(ink: SessionInk) -> Option<Ink> {
    use SessionInk::*;
    Some(match ink {
        Unspecified => return None,
        Peach => OBJECT_INKS[0],
        Lime => OBJECT_INKS[1],
        Green => OBJECT_INKS[2],
        Teal => OBJECT_INKS[3],
        Blue => OBJECT_INKS[4],
        Lavender => OBJECT_INKS[5],
        Mauve => OBJECT_INKS[6],
        Pink => OBJECT_INKS[7],
    })
}

fn hash(text: &str) -> u32 {
    let hash = text.bytes().fold(2166136261u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16777619)
    });
    let hash = (hash ^ (hash >> 13)).wrapping_mul(1540483477);
    hash ^ (hash >> 15)
}

fn hashed_grid(name: &str) -> &'static str {
    let pick = hash(&format!("{name}object")) % HASHED_OBJECTS + 1;
    SessionObject::try_from(pick as i32)
        .ok()
        .and_then(grid)
        .unwrap_or_default()
}

fn hashed_ink(name: &str) -> Ink {
    OBJECT_INKS[(hash(&format!("{name}ink")) % HASHED_INKS) as usize]
}

/// The device pixels one cell takes in a box of this many device pixels.
/// Scaling can leave a whole pixel count a hair short, so it rounds first.
fn cell(width: f32, height: f32) -> f32 {
    (width.min(height).round() / SIDE).floor().max(1.)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Object {
    pub(crate) grid: &'static str,
    pub(crate) ink: Ink,
}

impl Object {
    /// The icon the row was sent, with a hashed pick for a half that is missing or unknown.
    pub(crate) fn of(row: &SessionRow) -> Self {
        let sent = row.icon.unwrap_or_default();
        Self {
            grid: SessionObject::try_from(sent.object)
                .ok()
                .and_then(grid)
                .unwrap_or_else(|| hashed_grid(&row.slug)),
            ink: SessionInk::try_from(sent.ink)
                .ok()
                .and_then(ink)
                .unwrap_or_else(|| hashed_ink(&row.slug)),
        }
    }

    /// A deck's object, always orange.
    pub(crate) fn titled(title: &str) -> Self {
        Self {
            grid: hashed_grid(title),
            ink: OBJECT_INKS[0],
        }
    }

    /// Paints the object in the middle of a box, on whole device pixels.
    pub(crate) fn paint(self, bounds: Bounds<Pixels>, window: &mut Window) {
        let scale = window.scale_factor();
        let cell = cell(
            f32::from(bounds.size.width) * scale,
            f32::from(bounds.size.height) * scale,
        );
        let rows = self.grid.lines().count() as f32;
        let columns = self.grid.lines().next().map_or(0, str::len) as f32;
        let centre = bounds.center();
        let left = (f32::from(centre.x) * scale - columns * cell / 2.).round();
        let top = (f32::from(centre.y) * scale - rows * cell / 2.).round();
        for (x, y, length, colour) in self.runs() {
            let at = point(
                px((left + x as f32 * cell) / scale),
                px((top + y as f32 * cell) / scale),
            );
            let run = size(px(length as f32 * cell / scale), px(cell / scale));
            window.paint_quad(fill(Bounds::new(at, run), rgb(colour)));
        }
    }

    /// Each stretch of one colour in a row: its column, row, length and colour.
    fn runs(self) -> impl Iterator<Item = (usize, usize, usize, u32)> {
        self.grid.lines().enumerate().flat_map(move |(y, line)| {
            let mut next = 0;
            line.as_bytes()
                .chunk_by(|a, b| a == b)
                .filter_map(move |run| {
                    let x = next;
                    next += run.len();
                    let colour = match run[0] {
                        b'#' => self.ink.0,
                        b'+' => self.ink.1,
                        _ => return None,
                    };
                    Some((x, y, run.len(), colour))
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::session::{DASHBOARD_TILE, RAIL_TILE};
    use qrouton_rpc::v1::SessionIcon;

    fn shipped() -> Vec<SessionObject> {
        (1..)
            .map_while(|n| SessionObject::try_from(n).ok())
            .collect()
    }

    // Catches art that would be clipped, drawn off centre, drawn with holes for
    // a stray character, or swapped with another object’s.
    #[test]
    fn every_grid_fits_is_trimmed_and_is_its_own() {
        let mut seen = std::collections::HashSet::new();
        for object in shipped() {
            let art = grid(object).unwrap();
            let name = object.as_str_name().trim_start_matches("SESSION_OBJECT_");
            let file = format!("assets/objects/{}.txt", name.to_lowercase());
            let own = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
            assert_eq!(
                art,
                std::fs::read_to_string(own).unwrap(),
                "{object:?} has other art"
            );
            let lines: Vec<_> = art.lines().collect();
            let width = lines[0].len();
            assert!(width <= 12 && lines.len() <= 12, "{object:?} is too big");
            assert!(
                lines.iter().all(|l| l.len() == width),
                "{object:?} is ragged"
            );
            assert!(
                lines.concat().chars().all(|c| "#+.".contains(c)),
                "{object:?} has a stray character"
            );
            let blank = |line: &str| line.chars().all(|c| c == '.');
            let edge = |x: usize| lines.iter().all(|l| l.as_bytes()[x] == b'.');
            assert!(
                !blank(lines[0]) && !blank(lines[lines.len() - 1]) && !edge(0) && !edge(width - 1),
                "{object:?} has a blank border"
            );
            assert!(seen.insert(art.trim_end()), "{object:?} repeats another");
        }
        assert!(seen.len() >= HASHED_OBJECTS as usize);
    }

    // Catches a tile or rounding change that shrinks the art or lets it cross the tile's edge.
    #[test]
    fn cells_keep_their_size_at_each_interface_scale() {
        for (scale, rail, dashboard) in [
            (0.8, 1., 1.),
            (0.9, 2., 1.),
            (1., 2., 2.),
            (1.2, 2., 2.),
            (1.3, 3., 2.),
            (1.5, 3., 3.),
            (2., 4., 4.),
        ] {
            for ((width, height), expected) in [(RAIL_TILE, rail), (DASHBOARD_TILE, dashboard)] {
                let found = cell(width * scale, height * scale);
                assert_eq!(found, expected, "{width} by {height} at {scale}");
                assert!(SIDE * found <= height * scale || found == 1.);
            }
        }
        assert_eq!(cell(51., 47.99999), 4.);
    }

    // Catches ink and shade swapped, or a stretch drawn in the wrong column.
    #[test]
    fn a_grid_is_drawn_cell_for_cell_in_its_two_tones() {
        let object = Object {
            grid: ".##+\n+..#\n",
            ink: (1, 2),
        };
        let runs: Vec<_> = object.runs().collect();
        assert_eq!(
            runs,
            [(1, 0, 2, 1), (3, 0, 1, 2), (0, 1, 1, 2), (3, 1, 1, 1)]
        );
    }

    fn row(slug: &str, object: i32, ink: i32) -> SessionRow {
        SessionRow {
            slug: slug.into(),
            icon: Some(SessionIcon { object, ink }),
            ..Default::default()
        }
    }

    // Catches a row drawn from its slug when the daemon sent it an icon.
    #[test]
    fn a_row_draws_the_icon_it_was_sent_whatever_its_slug() {
        for slug in ["otter", "eel", ""] {
            let sent = row(slug, SessionObject::TopHat.into(), SessionInk::Teal.into());
            let expected = Object {
                grid: include_str!("../../assets/objects/top_hat.txt"),
                ink: (0x84d6cf, 0x47908c),
            };
            assert_eq!(Object::of(&sent), expected, "{slug}");
        }
    }

    // Catches a blank tile, or a known half thrown away, when a daemon from
    // another build sends no icon or one this build does not know.
    #[test]
    fn a_missing_or_unknown_icon_gets_a_hashed_one() {
        let hashed = Object {
            grid: hashed_grid("otter"),
            ink: hashed_ink("otter"),
        };
        assert!(!hashed.grid.is_empty());
        assert_eq!(hashed.ink, (0x7dbfe6, 0x467fa3));
        let none = SessionRow {
            slug: "otter".into(),
            ..Default::default()
        };
        assert_eq!(Object::of(&none), hashed);
        assert_eq!(Object::of(&row("otter", 9999, 9999)), hashed);
        let half = Object::of(&row("otter", 9999, SessionInk::Pink.into()));
        assert_eq!(half.grid, hashed.grid);
        assert_eq!(half.ink, OBJECT_INKS[7]);
    }

    // Catches a changed hash or count, which would redraw every deck's title slide.
    #[test]
    fn pinned_deck_titles_keep_their_objects() {
        for (title, object) in [
            ("What came out of it", SessionObject::Cactus),
            ("Pixel objects", SessionObject::Spade),
            ("Pan 🍞", SessionObject::Mug),
        ] {
            assert_eq!(Object::titled(title).grid, grid(object).unwrap(), "{title}");
        }
    }
}
