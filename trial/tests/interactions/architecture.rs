use regex::Regex;
use std::{fs, path::Path, sync::LazyLock};

fn violation(file: &str, source: &str) -> Option<&'static str> {
    static LOCAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\.\s*(on_click|on_aux_click|cursor_pointer)\s*\(|\bRole\s*::\s*(Button|Tab|MenuItem|ListBoxOption|SearchInput)\b").unwrap()
    });
    static COLOR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(rgba?|hsla?)\s*\(\s*(0x|[0-9])").unwrap());
    static TYPE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\.\s*(text_size|line_height)\s*\(").unwrap());
    static DOMAIN: LazyLock<Regex> = LazyLock::new(|| {
        let modules = "session|terminal|overview|commands|tabs|switcher|document|field|grid|window";
        Regex::new(&format!(
            r"\b(Workbench|qrouton_rpc)\b|\b({modules})\s*::|\buse\s+[^;]*\b({modules})\b"
        ))
        .unwrap()
    });
    if file != "ui.rs" && LOCAL.is_match(source) {
        return Some("controls belong in ui");
    }
    if !matches!(file, "theme.rs" | "grid.rs")
        && (COLOR.is_match(source) || file != "ui.rs" && TYPE.is_match(source))
    {
        return Some("use theme tokens");
    }
    if matches!(file, "ui.rs" | "theme.rs") && DOMAIN.is_match(source) {
        return Some("shared controls cannot depend on the workbench");
    }
    None
}

#[test]
fn desktop_views_cannot_rebuild_controls_or_import_domain_state_into_shared_ui() {
    fn scan(dir: &Path) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                scan(&path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let source = fs::read_to_string(&path).unwrap();
                if let Some(reason) =
                    violation(path.file_name().unwrap().to_str().unwrap(), &source)
                {
                    panic!("{} — {reason}", path.display());
                }
            }
        }
    }
    scan(Path::new("src"));
    scan(Path::new("examples"));
}

#[test]
fn control_rules_catch_inline_roles_handlers_and_styles_but_admit_layout_and_canvas_paint() {
    for source in [
        "div().role(Role :: Button)",
        "let role=Role::Tab;",
        "el.on_click (callback)",
        "row().bg(rgb(0x0000aa))",
        "div().text_size(px(13.))",
    ] {
        assert!(violation("extra.rs", source).is_some(), "{source}");
    }
    for source in [
        "use crate::{session::View,window::Workbench};",
        "use qrouton_rpc::v1::Tab;",
        "use crate::commands::Address;",
        "use crate::session;",
        "row().bg(rgb(0x0000aa))",
    ] {
        assert!(violation("ui.rs", source).is_some(), "{source}");
    }
    assert!(
        violation(
            "tabs.rs",
            "row().role(Role::TabList).w(px(70.)).bg(rgb(PANEL))"
        )
        .is_none()
    );
    assert!(violation("grid.rs", "window.paint_quad(fill(bounds,rgb(0xffffff)));").is_none());
    assert!(violation("ui.rs", "el.role(Role::Button).on_click(callback)").is_none());
}
