use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{Config, TermMode},
    vte::ansi::{Handler, NamedPrivateMode, PrivateMode, Processor, Rgb},
};
use qrouton_rpc::v1;
use std::sync::{Arc, Mutex, mpsc};

const ACK_STEP: u64 = 64 * 1024;

/// What ends a word, as in xterm.js, and a tab, which xterm.js keeps as spaces. There is no
/// colon, because one is part of every web address.
const WORD_ENDS: &str = " \t()[]{}',\"`";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: usize,
    pub rows: usize,
}

impl Default for Size {
    fn default() -> Self {
        Self { cols: 80, rows: 24 }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

impl Size {
    pub fn from_pty(size: &v1::TerminalSize) -> Option<Self> {
        (size.cols > 0 && size.rows > 0).then(|| Self {
            cols: size.cols.max(2) as usize,
            rows: size.rows as usize,
        })
    }
}

impl From<Size> for v1::TerminalSize {
    fn from(size: Size) -> Self {
        Self {
            cols: size.cols as i32,
            rows: size.rows as i32,
        }
    }
}

pub struct Listener(mpsc::Sender<Event>);
impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if matches!(
            event,
            Event::PtyWrite(_) | Event::TextAreaSizeRequest(_) | Event::ColorRequest(..)
        ) {
            let _ = self.0.send(event);
        }
    }
}

pub struct Screen {
    pub term: Term<Listener>,
    parser: Processor,
    replies: mpsc::Receiver<Event>,
    pub size: Size,
    announced: bool,
    pub(crate) mouse_epoch: u64,
}

impl Screen {
    fn new(size: Size) -> Self {
        let (send, replies) = mpsc::channel();
        Self {
            term: Term::new(
                Config {
                    semantic_escape_chars: WORD_ENDS.into(),
                    ..Default::default()
                },
                &size,
                Listener(send),
            ),
            parser: Processor::new(),
            replies,
            size,
            announced: false,
            mouse_epoch: 0,
        }
    }

    pub fn fit(&mut self, size: Size) {
        if !self.announced {
            self.resize(size)
        }
    }

    fn resize(&mut self, size: Size) {
        if self.size != size {
            self.size = size;
            self.term.resize(size);
        }
    }

    fn mouse_modes(&self) -> TermMode {
        *self.term.mode()
            & (TermMode::MOUSE_MODE
                | TermMode::SGR_MOUSE
                | TermMode::UTF8_MOUSE
                | TermMode::ALT_SCREEN
                | TermMode::ALTERNATE_SCROLL
                | TermMode::APP_CURSOR)
    }

    pub(crate) fn scrolled_back(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn scroll(&mut self, scroll: Scroll) {
        self.term.scroll_display(scroll);
    }

    pub fn select_all(&mut self) {
        use alacritty_terminal::grid::Dimensions;
        let mut selection = Selection::new(
            SelectionType::Simple,
            Point::new(self.term.topmost_line(), Column(0)),
            Side::Left,
        );
        selection.update(
            Point::new(self.term.bottommost_line(), self.term.last_column()),
            Side::Right,
        );
        self.term.selection = Some(selection);
    }

    fn point(&self, col: usize, row: usize) -> Point {
        Point::new(
            Line(row.min(self.size.rows - 1) as i32 - self.scrolled_back() as i32),
            Column(col.min(self.size.cols - 1)),
        )
    }

    /// Two clicks select a word and three or more a line.
    pub fn select(&mut self, col: usize, row: usize, clicks: usize) {
        let kind = match clicks {
            0 | 1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        self.term.selection = Some(Selection::new(kind, self.point(col, row), Side::Left));
    }

    /// Extends the selection by whatever `select` chose.
    pub fn drag_to(&mut self, col: usize, row: usize) {
        let point = self.point(col, row);
        if let Some(selection) = &mut self.term.selection {
            selection.update(point, Side::Right);
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let mut text = self.term.selection_to_string()?;
        // Pasting the newline that ends a line selection would run it as a command.
        if self.term.selection.as_ref()?.ty == SelectionType::Lines {
            text.truncate(text.trim_end_matches('\n').len());
        }
        (!text.is_empty()).then_some(text)
    }

    fn parse(&mut self, data: &[u8], reply: bool, ground: u32) -> Vec<u8> {
        self.parser.advance(&mut self.term, data);
        // Flush synchronized output before crediting this packet or changing replay permissions.
        if self.parser.sync_timeout().sync_timeout().is_some() {
            self.parser.stop_sync(&mut self.term);
        }
        let mut bytes = Vec::new();
        for event in self.replies.try_iter() {
            if !reply {
                continue;
            }
            let text = match event {
                Event::PtyWrite(s) => s,
                Event::TextAreaSizeRequest(format) => format(WindowSize {
                    num_lines: self.size.rows as u16,
                    num_cols: self.size.cols as u16,
                    cell_width: 0,
                    cell_height: 0,
                }),
                Event::ColorRequest(i, format) => {
                    format(self.term.colors()[i].unwrap_or_else(|| palette(i, ground)))
                }
                _ => continue,
            };
            bytes.extend_from_slice(text.as_bytes());
        }
        bytes
    }

    pub fn text(&self) -> String {
        self.term.bounds_to_string(
            Point::new(self.term.topmost_line(), Column(0)),
            Point::new(self.term.bottommost_line(), self.term.last_column()),
        )
    }
}

pub fn palette(i: usize, ground: u32) -> Rgb {
    const ANSI: [u32; 16] = [
        0x181b22, 0xf07178, 0x92d6a8, 0xf0cd91, 0x78a9ed, 0xc79af2, 0x6ddbd1, 0xc9d1dc, 0x667182,
        0xff999b, 0xb0f2c0, 0xffe6ae, 0xa5c6fd, 0xe3bbff, 0x91f6e5, 0xf8fafc,
    ];
    let color = match i {
        0..16 => ANSI[i],
        16..232 => {
            let n = i - 16;
            let scale = |v: usize| [0, 95, 135, 175, 215, 255][v % 6];
            return Rgb {
                r: scale(n / 36),
                g: scale(n / 6),
                b: scale(n),
            };
        }
        232..=255 => (8 + 10 * (i - 232) as u32) * 0x010101,
        257 => ground,
        258 => crate::theme::BLUE,
        259..267 => ANSI[i - 259],
        _ => crate::theme::TEXT,
    };
    Rgb {
        r: (color >> 16) as u8,
        g: (color >> 8) as u8,
        b: color as u8,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub lifetime: String,
    pub generation: u64,
    pub revision: u64,
}

#[derive(Clone)]
pub struct Pane {
    pub target: Target,
    pub screen: Arc<Mutex<Screen>>,
    pub exit: Option<i32>,
    pub started: bool,
    pub(crate) ground: u32,
    waiting: bool,
    acquired_from: Option<u64>,
}

impl Pane {
    // A burst can outpace publication of the grant that its first key acquired.
    pub fn accepts_source(&self, source: &Target) -> bool {
        let current = &self.target;
        source == current
            || (self.writable()
                && source.generation == 0
                && source.id == current.id
                && source.lifetime == current.lifetime
                && self.acquired_from == Some(source.revision))
    }

    pub fn ready(&self) -> bool {
        !self.waiting && self.started && self.exit.is_none()
    }

    pub fn accepts_input(&self) -> bool {
        self.writable() || self.ready()
    }

    pub fn writable(&self) -> bool {
        self.target.generation != 0 && self.exit.is_none()
    }
}

pub struct Terminal {
    pub pane: Pane,
    pub next: Option<u64>,
    released: u64,
    stream_generation: u64,
    acked: u64,
}

#[derive(Debug)]
pub enum Output {
    Skip,
    Gap,
    Parsed {
        ack: Option<u64>,
        replies: Vec<u8>,
        structural: bool,
    },
}

impl Terminal {
    pub fn new(id: String, lifetime: String, size: Size) -> Self {
        Self {
            pane: Pane {
                target: Target {
                    id,
                    lifetime,
                    generation: 0,
                    revision: 0,
                },
                screen: Arc::new(Mutex::new(Screen::new(size))),
                exit: None,
                started: false,
                ground: crate::theme::CHROME,
                waiting: true,
                acquired_from: None,
            },
            next: None,
            released: 0,
            stream_generation: 0,
            acked: 0,
        }
    }

    pub fn attach_request(&self) -> v1::AttachRequest {
        let target = &self.pane.target;
        v1::AttachRequest {
            terminal_id: target.id.clone(),
            lifetime: target.lifetime.clone(),
            from_offset: self.next,
            acks: true,
        }
    }

    pub fn attached(&mut self, reply: v1::AttachResponse) {
        self.pane.waiting = true;
        self.acked = self.next.unwrap_or_default();
        if reply.lifetime == self.pane.target.lifetime
            && reply.revision >= self.pane.target.revision
        {
            self.update_control(reply.generation, reply.revision);
        }
    }

    fn update_control(&mut self, generation: u64, revision: u64) {
        if generation != self.pane.target.generation {
            self.pane.acquired_from = None;
        }
        self.pane.target.revision = revision;
        self.pane.target.generation = generation;
    }

    pub fn acquired(&mut self, grant: v1::AcquireControlResponse) {
        self.pane.acquired_from = Some(self.pane.target.revision);
        self.pane.target.revision = grant.revision;
        self.pane.target.generation = grant.generation;
    }

    pub fn release(&mut self) -> u64 {
        self.pane.acquired_from = None;
        self.released = self.pane.target.revision;
        std::mem::take(&mut self.pane.target.generation)
    }

    pub fn control(&mut self, change: &v1::TerminalControl) {
        if change.lifetime != self.pane.target.lifetime {
            return;
        }
        let mut screen = self.pane.screen.lock().unwrap();
        let size = change.size.as_ref().and_then(Size::from_pty);
        screen.announced = size.is_some();
        if let Some(size) = size {
            screen.resize(size)
        }
        drop(screen);
        // An acquire can return while earlier output is still in the stream.
        self.stream_generation = change.generation;
        if change.revision >= self.pane.target.revision && change.revision > self.released {
            self.update_control(change.generation, change.revision);
        }
    }

    pub fn output(&mut self, out: &v1::TerminalOutput) -> Output {
        let target = &self.pane.target;
        if out.terminal_id != target.id
            || out.lifetime != target.lifetime
            || (self.pane.waiting && !out.replay)
        {
            return Output::Skip;
        }
        if !out.reset && self.next.is_some_and(|next| next != out.offset) {
            return Output::Gap;
        }
        let structural = self.pane.waiting
            || (!self.pane.started && !out.data.is_empty())
            || out.reset
            || out.exit_code.is_some();
        self.pane.waiting = false;
        self.pane.started |= !out.data.is_empty();
        let mut screen = self.pane.screen.lock().unwrap();
        let mouse_modes = screen.mouse_modes();
        if out.reset {
            let previous = *screen.term.mode();
            *screen = Screen {
                announced: screen.announced,
                mouse_epoch: screen.mouse_epoch,
                ..Screen::new(screen.size)
            };
            if !out.replay && out.modes.is_none() {
                for (flag, mode) in [
                    (TermMode::APP_CURSOR, NamedPrivateMode::CursorKeys),
                    (TermMode::BRACKETED_PASTE, NamedPrivateMode::BracketedPaste),
                ] {
                    if previous.contains(flag) {
                        screen.term.set_private_mode(PrivateMode::Named(mode));
                    }
                }
            }
            self.pane.exit = None;
            self.acked = out.offset;
        }
        // A contiguous replay can resume in the middle of an escape sequence.
        if (out.reset || (out.replay && self.next.is_none()))
            && let Some(modes) = &out.modes
        {
            screen.parse(modes.as_bytes(), false, self.pane.ground);
        }
        let reply = self.pane.writable()
            && self.stream_generation == target.generation
            && (!out.replay || out.first);
        let replies = screen.parse(&out.data, reply, self.pane.ground);
        if out.reset || screen.mouse_modes() != mouse_modes {
            screen.mouse_epoch += 1;
        }
        let next = out.offset + out.data.len() as u64;
        self.next = Some(next);
        if out.exit_code.is_some() {
            self.pane.exit = out.exit_code;
        }
        let ack =
            if out.data.is_empty() || next.saturating_sub(self.acked) >= ACK_STEP || out.replay {
                self.acked = next;
                Some(next)
            } else {
                None
            };
        Output::Parsed {
            ack,
            replies,
            structural,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::term::cell::Flags;

    fn terminal() -> Terminal {
        Terminal::new("tab".into(), "one".into(), Size::default())
    }

    fn chunk(offset: u64, data: &[u8]) -> v1::TerminalOutput {
        v1::TerminalOutput {
            terminal_id: "tab".into(),
            lifetime: "one".into(),
            data: data.to_vec(),
            offset,
            replay: offset == 0,
            ..Default::default()
        }
    }

    /// Catches a terminal library update that changes the codes keys send to a running program.
    #[test]
    fn a_request_for_the_kitty_keyboard_gets_no_reply() {
        let mut t = terminal();
        t.control(&control("one", 1, 1, 80));
        t.output(&chunk(0, b"$ "));
        let mut offset = 2;
        // The last asks what kind of terminal this is, so a reply shows that replies work.
        for (ask, answered) in [
            ("\x1b[?u", false),
            ("\x1b[>1u\x1b[?u", false),
            ("\x1b[c", true),
        ] {
            let Output::Parsed { replies, .. } = t.output(&chunk(offset, ask.as_bytes())) else {
                panic!("not parsed");
            };
            offset += ask.len() as u64;
            assert_eq!(!replies.is_empty(), answered, "{}", replies.escape_ascii());
        }
        let mode = *t.pane.screen.lock().unwrap().term.mode();
        assert!(!mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL));
    }

    #[test]
    fn split_utf8_and_escape_sequences_survive_until_a_gap_forces_a_reset() {
        let mut t = terminal();
        assert!(t.attach_request().acks);
        let data = "\x1b[1m界é".as_bytes();
        for (index, byte) in data.iter().enumerate() {
            t.output(&chunk(index as u64, &[*byte]));
        }
        let next = data.len() as u64;
        {
            let mut screen = t.pane.screen.lock().unwrap();
            let cell = &screen.term.grid()[Line(0)][Column(0)];
            assert!(cell.flags.contains(Flags::BOLD | Flags::WIDE_CHAR));
            screen.select(0, 0, 1);
            screen.drag_to(2, 0);
            assert_eq!(screen.term.selection_to_string().as_deref(), Some("界é"));
        }
        assert!(matches!(t.output(&chunk(next + 1, b"bad")), Output::Gap));
        assert_eq!(t.attach_request().from_offset, Some(next));
        t.output(&chunk(next, b"\x1b["));
        t.output(&v1::TerminalOutput {
            reset: true,
            replay: true,
            ..chunk(100, b"2J\x1b[?2026hfresh")
        });
        let screen = t.pane.screen.lock().unwrap();
        assert_eq!(screen.text().trim(), "2Jfresh");
    }

    // Catches an address cut at its colon or where it wraps, and a copied line that runs when
    // it is pasted.
    #[test]
    fn repeated_clicks_select_a_word_an_address_and_a_line() {
        let size = Size { cols: 20, rows: 6 };
        let mut t = Terminal::new("tab".into(), "one".into(), size);
        let command = "open (https://one.example/a?b=c:80) now";
        let text = format!("{command}\r\nab\tcd\r\n\r\n");
        t.output(&chunk(0, text.as_bytes()));
        let mut screen = t.pane.screen.lock().unwrap();
        let mut select = |(col, row), clicks, drag: Option<(usize, usize)>| {
            screen.select(col, row, clicks);
            if let Some((col, row)) = drag {
                screen.drag_to(col, row);
            }
            screen.selected_text().unwrap_or_default()
        };
        assert_eq!(select((1, 0), 1, None), "");
        assert_eq!(select((1, 0), 2, None), "open");
        for at in [(8, 0), (3, 1)] {
            assert_eq!(select(at, 2, None), "https://one.example/a?b=c:80");
            assert_eq!(select(at, 3, None), command);
            assert_eq!(select(at, 4, None), command);
        }
        assert_eq!(select((1, 0), 2, Some((8, 0))), &command[..34]);
        assert_eq!(select((0, 2), 2, None), "ab");
        assert_eq!(select((0, 2), 3, Some((0, 3))), "ab\tcd");
        assert_eq!(select((0, 3), 3, None), "");
    }

    fn control(lifetime: &str, revision: u64, generation: u64, cols: i32) -> v1::TerminalControl {
        v1::TerminalControl {
            lifetime: lifetime.into(),
            revision,
            generation,
            size: (cols > 0).then_some(v1::TerminalSize { cols, rows: 24 }),
            ..Default::default()
        }
    }

    #[test]
    fn replay_restores_lost_modes_without_replies_or_crediting_the_prefix() {
        let mut t = terminal();
        t.control(&control("one", 1, 1, 80));
        for (offset, reset) in [(100, false), (200, true)] {
            let out = v1::TerminalOutput {
                replay: true,
                first: true,
                reset,
                modes: Some("\x1b[?1h\x1b[?2004h\x1b[6n".into()),
                ..chunk(offset, b"x\x1b[")
            };
            let Output::Parsed { ack, replies, .. } = t.output(&out) else {
                panic!("replay rejected");
            };
            assert!(replies.is_empty());
            assert_eq!(ack, Some(offset + 3));
            assert_eq!(t.attach_request().from_offset, ack);
            let mode = *t.pane.screen.lock().unwrap().term.mode();
            assert!(mode.contains(TermMode::APP_CURSOR | TermMode::BRACKETED_PASTE));
            t.output(&v1::TerminalOutput {
                replay: true,
                modes: Some("\x1b[?2004h".into()),
                ..chunk(offset + 3, b"?2004l")
            });
            let mode = *t.pane.screen.lock().unwrap().term.mode();
            assert!(!mode.contains(TermMode::BRACKETED_PASTE));
        }
    }

    #[test]
    fn live_gaps_restore_paste_without_crediting_or_answering_the_prefix() {
        let mut t = terminal();
        t.control(&control("one", 1, 1, 80));
        t.output(&chunk(0, b"old\x1b["));
        let paste =
            |t: &Terminal| crate::input::paste("x\ny", *t.pane.screen.lock().unwrap().term.mode());
        for (i, modes) in [Some("\x1b[?1h\x1b[?2004h\x1b[6n"), None, Some("")]
            .into_iter()
            .enumerate()
        {
            let offset = ACK_STEP * (i as u64 + 1);
            let out = v1::TerminalOutput {
                reset: true,
                modes: modes.map(String::from),
                ..chunk(offset, b"2J\x1b[6n\x1b[")
            };
            let Output::Parsed { ack, replies, .. } = t.output(&out) else {
                panic!("reset rejected")
            };
            assert_eq!(ack, None);
            assert_eq!(replies, b"\x1b[1;3R");
            assert_eq!(t.next, Some(offset + out.data.len() as u64));
            assert_eq!(
                t.pane
                    .screen
                    .lock()
                    .unwrap()
                    .term
                    .mode()
                    .contains(TermMode::APP_CURSOR),
                i < 2
            );
            if i < 2 {
                assert_eq!(paste(&t), b"\x1b[200~x\ny\x1b[201~");
            } else {
                assert_eq!(paste(&t), b"x\ry");
            }
        }
        t.output(&chunk(t.next.unwrap(), b"?2004h"));
        assert_eq!(paste(&t), b"\x1b[200~x\ny\x1b[201~");
        t.output(&chunk(t.next.unwrap(), b"\x1b[?2004l"));
        assert_eq!(paste(&t), b"x\ry");
    }

    #[test]
    fn old_grants_and_ordinary_replay_cannot_answer_terminal_queries() {
        let mut t = terminal();
        t.control(&control("one", 4, 4, 80));
        let query = b"\x1b[6n";
        let reply = |out| match out {
            Output::Parsed { replies, .. } => replies,
            _ => panic!("missing parsed output"),
        };
        assert!(reply(t.output(&chunk(0, query))).is_empty());
        let first = v1::TerminalOutput {
            first: true,
            reset: true,
            ..chunk(0, query)
        };
        assert_eq!(reply(t.output(&first)), b"\x1b[1;1R");
        t.control(&control("one", 5, 0, 80));
        t.control(&control("one", 4, 4, 80));
        t.control(&control("other", 7, 7, 80));
        t.attached(v1::AttachResponse {
            lifetime: "one".into(),
            generation: 3,
            revision: 3,
        });
        assert!(!t.pane.writable());
        assert!(reply(t.output(&first)).is_empty());
        assert!(matches!(
            t.output(&v1::TerminalOutput {
                lifetime: "old".into(),
                ..first
            }),
            Output::Skip
        ));
    }

    #[test]
    fn failed_resize_restores_the_same_revision_without_reviving_a_released_grant() {
        let mut t = terminal();
        let size = |cols| Size { cols, rows: 24 };
        t.control(&control("one", 7, 7, 80));
        t.control(&control("one", 7, 0, 120));
        assert!(!t.pane.writable());
        {
            let mut observer = t.pane.screen.lock().unwrap();
            observer.fit(size(40));
            assert_eq!(observer.size, size(120));
        }
        t.control(&control("one", 7, 7, 80));
        assert!(t.pane.writable());
        assert_eq!(t.pane.screen.lock().unwrap().size, size(80));
        t.release();
        t.control(&control("one", 7, 7, 80));
        assert!(!t.pane.writable());
        t.control(&control("one", 8, 0, 0));
        let mut observer = t.pane.screen.lock().unwrap();
        observer.fit(size(40));
        assert_eq!(observer.size, size(40));
    }

    #[test]
    fn only_the_new_driver_answers_a_query_spanning_a_same_size_transfer() {
        let (mut old, mut new) = (terminal(), terminal());
        let reply =
            |term: &mut Terminal, offset, data: &[u8]| match term.output(&chunk(offset, data)) {
                Output::Parsed { replies, .. } => replies,
                _ => panic!("missing query"),
            };
        old.control(&control("one", 1, 1, 80));
        new.control(&control("one", 1, 0, 80));
        new.acquired(v1::AcquireControlResponse {
            generation: 2,
            revision: 2,
        });
        for t in [&mut old, &mut new] {
            reply(t, 0, b"x");
        }
        let query = b"\x1b[6n\x1b[6";
        assert_eq!(reply(&mut old, 1, query), b"\x1b[1;2R");
        assert!(reply(&mut new, 1, query).is_empty());
        old.control(&control("one", 2, 0, 80));
        new.control(&control("one", 2, 2, 80));
        assert!(reply(&mut old, 8, b"n").is_empty());
        assert_eq!(reply(&mut new, 8, b"n"), b"\x1b[1;2R");
    }

    #[test]
    fn acks_credit_only_parsed_bytes_at_the_step_and_on_empty_prompts() {
        let mut t = terminal();
        let ack = |out| match out {
            Output::Parsed { ack, .. } => ack,
            _ => panic!("missing parsed output"),
        };
        ack(t.output(&chunk(0, b"start")));
        assert_eq!(ack(t.output(&chunk(5, &vec![b'a'; 65535]))), None);
        assert_eq!(ack(t.output(&chunk(65540, b"b"))), Some(65541));
        assert_eq!(ack(t.output(&chunk(65541, b"c"))), None);
        assert_eq!(ack(t.output(&chunk(65542, b""))), Some(65542));
    }
}
