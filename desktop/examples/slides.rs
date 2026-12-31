//! Draws a deck to PNG files, one for each slide and width.

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
fn main() {
    if let Err(error) = linux::run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use gpui::{AppContext, HeadlessAppContext, px, size};
    use gpui_renderer_wgpu::CosmicTextSystem;
    use qrouton_window::{
        slides::{Deck, Source, Still},
        ui,
    };
    use std::{
        collections::HashMap,
        error::Error,
        fs,
        io::Write,
        path::{Path, PathBuf},
        process::{Command, Stdio},
        sync::Arc,
    };

    const WIDTHS: [f32; 4] = [172., 552., 1440., 2560.];

    /// The daemon's own drawings, by their source.
    fn diagrams(
        deck: &Deck,
        text: &str,
    ) -> Result<HashMap<String, Result<String, String>>, Box<dyn Error>> {
        let fences = deck.diagrams();
        if fences.is_empty() {
            return Ok(HashMap::new());
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut draw = Command::new("go")
            .args(["run", "./internal/diagram/testdata/draw"])
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        draw.stdin.take().unwrap().write_all(text.as_bytes())?;
        let output = draw.wait_with_output()?;
        if !output.status.success() {
            return Err("Couldn’t draw the diagrams.".into());
        }
        let drawn: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout)?;
        Ok(fences
            .into_iter()
            .map(|(line, source)| {
                let found = drawn.iter().find(|d| d["Line"] == line);
                let text = |name: &str| found.and_then(|d| d[name].as_str()).unwrap_or_default();
                let result = if text("SVG").is_empty() {
                    Err(text("Error").to_owned())
                } else {
                    Ok(text("SVG").to_owned())
                };
                (source.to_owned(), result)
            })
            .collect())
    }

    pub fn run() -> Result<(), Box<dyn Error>> {
        let mut args = std::env::args_os().skip(1).map(PathBuf::from);
        let (Some(path), Some(out)) = (args.next(), args.next()) else {
            return Err("Usage: slides DECK.md OUTPUT".into());
        };
        let text = fs::read_to_string(&path)?;
        let deck = Deck::parse(&text);
        fs::create_dir_all(&out)?;
        let folder = path.parent().unwrap_or(Path::new("."));
        let files: HashMap<_, _> = deck
            .slides
            .iter()
            .flat_map(|slide| slide.sources())
            .filter_map(|source| match source {
                Source::File(src) => {
                    let bytes = fs::read(folder.join(&src)).unwrap_or_default();
                    Some((src, bytes))
                }
                _ => None,
            })
            .collect();
        let diagrams = diagrams(&deck, &text)?;

        let system = Arc::new(CosmicTextSystem::new("Inter"));
        let mut cx = HeadlessAppContext::with_platform(system, Arc::new(()), || {
            gpui_platform::current_headless_renderer()
        });
        cx.update(|cx| ui::install_fonts(cx));
        let mut strays = Vec::new();
        for index in 0..deck.slides.len() {
            for width in WIDTHS {
                let bounds = size(px(width), px((width * 9. / 16.).ceil()));
                let mut still = None;
                let window = cx.open_window(bounds, |_, cx| {
                    let view =
                        cx.new(|cx| Still::new(&deck, index, px(width), &files, &diagrams, cx));
                    still = Some(view.clone());
                    view
                })?;
                // The first draw asks for each picture's bitmap.
                for _ in 0..3 {
                    cx.update_window(window.into(), |_, window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                    })?;
                    cx.run_until_parked();
                }
                let layout = cx.read_entity(&still.unwrap(), |still, _| still.layout.clone());
                if width == WIDTHS[0] {
                    let notes = [
                        (layout.scale < 1.).then(|| format!("at {:.0}%", layout.scale * 100.)),
                        layout.clipped.then(|| "cut off".into()),
                        layout.small_diagram.then(|| "small diagram text".into()),
                    ];
                    let notes: Vec<_> = notes.into_iter().flatten().collect();
                    println!(
                        "{} {} {}",
                        index + 1,
                        deck.slides[index].title,
                        notes.join(", ")
                    );
                    strays.extend(
                        layout
                            .strays()
                            .into_iter()
                            .map(|(text, over)| format!("{}: “{text}” by {over:.1}", index + 1)),
                    );
                }
                let name = format!("{:02}-{width}.png", index + 1);
                cx.capture_screenshot(window.into())?.save(out.join(name))?;
                cx.update_window(window.into(), |_, window, _| window.remove_window())?;
            }
        }
        if strays.is_empty() {
            Ok(())
        } else {
            Err(format!("These lines leave their boxes:\n{}", strays.join("\n")).into())
        }
    }
}
