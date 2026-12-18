use super::*;
use crate::console::{
    Action, COLUMNS, Console, ERROR, FOLDER as FOLDER_STYLE, HISTORY, Key, LINE, LINES, PLAIN,
    cell_code, cell_style,
};

const KEYS: [Key; 18] = [
    Key::Backspace,
    Key::Delete,
    Key::Left,
    Key::Right,
    Key::Up,
    Key::Down,
    Key::Home,
    Key::End,
    Key::PageUp,
    Key::PageDown,
    Key::Escape,
    Key::WordLeft,
    Key::WordRight,
    Key::DeleteWord,
    Key::DeleteToStart,
    Key::DeleteToEnd,
    Key::SelectAll,
    Key::ClearScreen,
];

/// The line editor written with plain strings.
#[derive(Default)]
struct Editor {
    line: Vec<char>,
    at: usize,
    anchor: usize,
    history: Vec<String>,
    browsing: usize,
    draft: Vec<char>,
}

impl Editor {
    fn selected(&self) -> std::ops::Range<usize> {
        self.at.min(self.anchor)..self.at.max(self.anchor)
    }

    fn replace(&mut self, range: std::ops::Range<usize>, text: &str) {
        let mut changed = self.line.clone();
        changed.splice(range.clone(), text.chars());
        if changed.iter().collect::<String>().len() <= LINE {
            self.line = changed;
            self.at = range.start + text.chars().count();
            self.anchor = self.at;
        }
    }

    fn gap(&self, at: usize) -> bool {
        matches!(self.line[at], ' ' | '/' | '\\')
    }

    fn word_left(&self) -> usize {
        let gaps = (0..self.at).rev().take_while(|&i| self.gap(i)).count();
        let word = (0..self.at - gaps).rev().take_while(|&i| !self.gap(i)).count();
        self.at - gaps - word
    }

    fn word_right(&self) -> usize {
        let word = (self.at..self.line.len()).take_while(|&i| !self.gap(i)).count();
        let gaps = (self.at + word..self.line.len()).take_while(|&i| self.gap(i)).count();
        self.at + word + gaps
    }

    fn go(&mut self, at: usize, shift: bool) {
        self.at = at;
        if !shift {
            self.anchor = at;
        }
    }

    fn browse(&mut self, to: usize) {
        if self.browsing == self.history.len() {
            self.draft = self.line.clone();
        }
        self.browsing = to;
        self.line = match self.history.get(to) {
            Some(line) => line.chars().collect(),
            None => self.draft.clone(),
        };
        self.go(self.line.len(), false);
    }

    fn press(&mut self, key: Key, shift: bool) {
        let selected = self.selected();
        let end = self.line.len();
        // Deleting takes what is selected, or else this part.
        let part = match key {
            Key::Backspace => self.at.saturating_sub(1)..self.at,
            Key::Delete => self.at..end.min(self.at + 1),
            Key::DeleteWord => self.word_left()..self.at,
            Key::DeleteToStart => 0..self.at,
            _ => self.at..end,
        };
        match key {
            Key::Backspace
            | Key::Delete
            | Key::DeleteWord
            | Key::DeleteToStart
            | Key::DeleteToEnd => {
                self.replace(if selected.is_empty() { part } else { selected }, "")
            }
            Key::Escape => self.replace(0..end, ""),
            Key::Left if !shift && !selected.is_empty() => self.go(selected.start, false),
            Key::Right if !shift && !selected.is_empty() => self.go(selected.end, false),
            Key::Left => self.go(self.at.saturating_sub(1), shift),
            Key::Right => self.go(end.min(self.at + 1), shift),
            Key::WordLeft => self.go(self.word_left(), shift),
            Key::WordRight => self.go(self.word_right(), shift),
            Key::Home => self.go(0, shift),
            Key::End => self.go(end, shift),
            Key::SelectAll => (self.at, self.anchor) = (end, 0),
            Key::Up if self.browsing > self.history.len().saturating_sub(HISTORY) => {
                self.browse(self.browsing - 1)
            }
            Key::Down if self.browsing < self.history.len() => self.browse(self.browsing + 1),
            _ => {}
        }
    }

    fn enter(&mut self) {
        let line: String = self.line.iter().collect();
        if !line.is_empty() && self.history.last() != Some(&line) {
            self.history.push(line);
        }
        self.line.clear();
        self.go(0, false);
        self.browsing = self.history.len();
    }
}

fn bytes_of(line: &[char]) -> usize {
    line.iter().map(|c| c.len_utf8()).sum()
}

/// Random typing and keys, with the line, the cursor and the picture checked each time.
#[test]
fn the_line_editor_matches_a_simple_model() {
    in_parallel(20, |seed| {
        let mut random = Random(seed);
        let mut console: Box<Console> = zeroed();
        let mut columns = 20 + random.below(100);
        console.start(columns, 24);
        console.ask(b"C:\\> ");
        let mut model = Editor::default();
        let mut out = vec![0; 2000];
        for step in 0..50_000 {
            match random.below(20) {
                0..=8 => {
                    let letter =
                        *random.pick(&[&'a', &'b', &' ', &'/', &'\\', &'\u{e9}', &'\u{1f600}']);
                    console.type_letter(letter as u32);
                    model.replace(model.selected(), &letter.to_string());
                }
                9 => {
                    let most = [10, 10, 900][random.below(3)];
                    let text: String = (0..random.below(most))
                        .map(|_| random.pick::<str>(&["x", "yz ", "\u{e9}", "/"]))
                        .collect();
                    console.paste(format!("{text}\r\n").as_bytes());
                    let range = model.selected();
                    let room = LINE - bytes_of(&model.line) + bytes_of(&model.line[range.clone()]);
                    let mut fits = String::new();
                    for letter in text.chars() {
                        if fits.len() + letter.len_utf8() > room {
                            break;
                        }
                        fits.push(letter);
                    }
                    model.replace(range, &fits);
                }
                10 if random.below(4) == 0 => {
                    assert_eq!(console.press(Key::Enter, false), Action::Run);
                    console.remember_line();
                    console.end_line(false);
                    console.write(b"some output\n", PLAIN);
                    console.ask(b"C:\\> ");
                    model.enter();
                }
                11 => {
                    let range = model.selected();
                    let text: String = model.line[range.clone()].iter().collect();
                    let action = console.press(Key::Cut, false);
                    assert_eq!(action == Action::Cut, !range.is_empty());
                    if !range.is_empty() {
                        let length = console.cut(&mut out);
                        assert_eq!(&out[..length], text.as_bytes());
                        model.replace(range, "");
                    }
                }
                12 => {
                    let range = model.selected();
                    let text: String = model.line[range.clone()].iter().collect();
                    let action = console.press(Key::Interrupt, false);
                    assert_eq!(action == Action::Copy, !range.is_empty());
                    let length = console.copy(&mut out);
                    assert_eq!(&out[..length], text.as_bytes());
                    model.anchor = model.at;
                }
                13 if random.below(20) == 0 => {
                    columns = 20 + random.below(100);
                    console.set_size(columns, 24);
                }
                _ => {
                    let key = KEYS[random.below(KEYS.len())];
                    let shift = random.below(3) == 0;
                    assert_eq!(console.press(key, shift), Action::None);
                    model.press(key, shift);
                }
            }
            let context = format!("seed {seed} step {step}");
            let line: String = model.line.iter().collect();
            assert_eq!(console.line(), line.as_bytes(), "{context}");
            assert_eq!(console.position(), bytes_of(&model.line[..model.at]), "{context}");

            // The picture: the prompt and the line, with the cursor in the right place.
            if step % 7 == 0 {
                console.type_letter('x' as u32);
                model.replace(model.selected(), "x");
                let shift = random.below(2) == 0;
                let key = *random.pick(&[&Key::Left, &Key::Home, &Key::WordLeft]);
                console.press(key, shift);
                model.press(key, shift);
                let all: Vec<char> = "C:\\> ".chars().chain(model.line.iter().copied()).collect();
                let cursor = console.cursor();
                assert_ne!(cursor.row, u32::MAX, "the cursor is off the screen: {context}");
                let index = 5 + model.at;
                assert_eq!(cursor.column as usize, index % columns, "{context}");
                for (i, &letter) in all.iter().enumerate() {
                    let row = cursor.row as i64 + (i / columns) as i64 - (index / columns) as i64;
                    let (row, column) = (row as usize, i % columns);
                    if row < console.rows() {
                        let cell = console.row(row)[column];
                        assert_eq!(cell_code(cell), letter as u32, "{context}");
                        let selected = i >= 5 && model.selected().contains(&(i - 5));
                        assert_eq!(console.is_selected(row, column), selected, "{context}");
                    }
                }
            }
        }
        assert!(model.history.len() > HISTORY);
        let kept: Vec<_> = (console.history.start()..console.history.end())
            .map(|i| String::from_utf8(console.history.line(i).to_vec()).unwrap())
            .collect();
        assert_eq!(kept, model.history[model.history.len() - HISTORY..]);
    });
}

/// Random output, cut into pieces at random, against a simple list of lines.
#[test]
fn the_screen_matches_a_simple_model() {
    in_parallel(10, |seed| {
        let mut random = Random(seed);
        let mut console: Box<Console> = zeroed();
        let columns = 20 + random.below(COLUMNS - 19);
        console.start(columns, 24);
        // Each line has its letters, and whether it goes on in the next.
        let mut lines: Vec<(Vec<char>, bool)> = vec![(vec![], false)];
        let mut column = 0;
        for _ in 0..3000 {
            let mut text = String::new();
            for _ in 0..random.below(40) {
                text += random.pick(&[
                    "word ",
                    "\u{e9}",
                    "\u{1f600}",
                    "\n",
                    "\t",
                    "\r",
                    "long long line ",
                ]);
            }
            let (a, b) = text.as_bytes().split_at(random.below(text.len() + 1));
            console.write(a, PLAIN);
            console.write(b, PLAIN);
            for letter in text.chars() {
                let (letter, count) = match letter {
                    '\n' => {
                        lines.push((vec![], false));
                        column = 0;
                        continue;
                    }
                    '\r' => {
                        column = 0;
                        continue;
                    }
                    '\t' => (' ', (8 - column % 8).min(columns - column)),
                    letter => (letter, 1),
                };
                for _ in 0..count {
                    if column == columns {
                        lines.last_mut().unwrap().1 = true;
                        lines.push((vec![], false));
                        column = 0;
                    }
                    let line = &mut lines.last_mut().unwrap().0;
                    if column == line.len() {
                        line.push(letter)
                    } else {
                        line[column] = letter
                    }
                    column += 1;
                }
            }
            lines.drain(..lines.len().saturating_sub(LINES));
            assert_eq!(console.lines_total(), lines.len());

            // Look at a random place, and copy a random part of it.
            console.scroll_by(-(LINES as i32));
            console.scroll_by(random.below(LINES) as i32);
            let above = console.lines_above();
            for row in 0..24 {
                let cells = console.row(row).iter();
                let shown: Vec<char> =
                    cells.map(|&cell| char::from_u32(cell_code(cell)).unwrap()).collect();
                assert_eq!(shown, lines.get(above + row).map_or(vec![], |line| line.0.clone()));
            }
            let mut spots = [0; 2].map(|_| (random.below(24), random.below(columns)));
            console.select_start(spots[0].0, spots[0].1);
            console.select_to(spots[1].0, spots[1].1);
            spots.sort();
            let mut right = String::new();
            for row in spots[0].0..=spots[1].0 {
                let Some((line, wrapped)) = lines.get(above + row) else { continue };
                let from = if row == spots[0].0 { spots[0].1 } else { 0 };
                let to = if row == spots[1].0 { spots[1].1 } else { columns };
                right.extend(line.iter().skip(from).take(to.saturating_sub(from)));
                let more = row < spots[1].0 && above + row + 1 < lines.len();
                right += if more && !wrapped { "\n" } else { "" };
            }
            let mut out = vec![0; 40_000];
            let length = console.copy(&mut out);
            assert_eq!(std::str::from_utf8(&out[..length]).unwrap(), right);
            assert_eq!(console.copy(&mut out), 0, "still selected after copying");
        }
        assert_eq!(lines.len(), LINES);
    });
}

#[test]
fn reading_further_up_is_not_disturbed() {
    let mut console: Box<Console> = zeroed();
    console.start(40, 5);
    let first =
        |console: &Console| console.row(0).iter().map(|&c| c as u8 as char).collect::<String>();
    for i in 0..100 {
        console.write(format!("line {i}\n").as_bytes(), PLAIN);
    }
    assert_eq!(first(&console), "line 96");
    console.press(Key::PageUp, false);
    assert_eq!(first(&console), "line 91");
    console.write(b"more\nand more\n", PLAIN);
    assert_eq!(first(&console), "line 91");
    console.press(Key::PageDown, false);
    console.press(Key::PageDown, false);
    assert_eq!((console.lines_above(), console.lines_total()), (98, 103));
    // Typing goes back to the bottom.
    console.ask(b"> ");
    console.press(Key::PageUp, false);
    assert_eq!(console.cursor().row, u32::MAX);
    console.type_letter('a' as u32);
    assert_eq!((console.cursor().row, console.cursor().column), (4, 3));
}

#[test]
fn styles_and_bad_text() {
    let mut console: Box<Console> = zeroed();
    console.start(40, 5);
    console.write(b"a", ERROR);
    console.write(b"b\xff\xc3(\x1b[31m\x00\x07", FOLDER_STYLE);
    let row: Vec<_> = console.row(0).iter().map(|&c| (cell_code(c), cell_style(c))).collect();
    assert_eq!(row[0], ('a' as u32, ERROR));
    assert_eq!(row[1], ('b' as u32, FOLDER_STYLE));
    let text: String = row.iter().map(|c| char::from_u32(c.0).unwrap()).collect();
    assert_eq!(text, "ab\u{fffd}\u{fffd}([31m");
    let before = console.changes;
    console.write(b"x", PLAIN);
    assert_ne!(console.changes, before);
    // Codes that are not characters cannot be typed.
    console.ask(b"> ");
    for code in [0, 7, 10, 27, 127, 0x85, 0xd800, 0x11_0000, u32::MAX] {
        console.type_letter(code);
    }
    assert_eq!(console.line(), b"");
    console.paste(b"a\r\nb\tc\x1b\xffd\n\n");
    assert_eq!(console.line(), b"a b cd");
}

/// A window, with keys passed to it the way the desktop does.
struct Window(Pc);

impl Window {
    fn new() -> Window {
        let mut pc = Pc::new();
        pc.terminal.console.clear();
        pc.terminal.console.ask(b"> ");
        Window(pc)
    }

    fn types(&mut self, text: &str) {
        text.chars().for_each(|letter| self.0.terminal.type_letter(letter as u32));
    }

    fn press(&mut self, key: Key) -> Action {
        self.0.terminal.press(key, false, &mut self.0.files, &mut self.0.system)
    }

    fn line(&self) -> &str {
        std::str::from_utf8(self.0.terminal.console.line()).unwrap()
    }

    fn text(&self) -> String {
        self.0.terminal.console.text()
    }

    #[track_caller]
    fn completes(&mut self, typed: &str, line: &str) {
        self.press(Key::Escape);
        self.types(typed);
        self.press(Key::Tab);
        assert_eq!(self.line(), line, "{typed}");
    }
}

#[test]
fn tab_completes_commands_and_paths() {
    let mut w = Window::new();
    w.0.put("/home/me/Documents/a b.txt", b"");
    w.0.put("/home/me/Documents/report one.txt", b"");
    w.0.put("/home/me/Documents/report two.txt", b"");
    w.0.put("/home/me/Documents/.secret", b"");
    w.0.put("/home/me/caf\u{e9}", b"");
    w.0.put("/home/me/caf\u{ea}", b"");
    for (typed, line) in [
        ("whoa", "whoami "),
        ("ls; tou", "ls; touch "),
        ("ls | fin", "ls | find"),
        ("ls | finds", "ls | findstr "),
        ("ls pi", "ls pictures\\"),
        ("ls ./pi", "ls ./pictures/"),
        ("cat doc", "cat documents\\"),
        ("cat Documents/a", "cat \"Documents/a b.txt\" "),
        ("cat \"Documents/a", "cat \"Documents/a b.txt\" "),
        ("cat 'Documents/a", "cat 'Documents/a b.txt' "),
        ("cat ~/Documents/a", "cat ~/\"Documents/a b.txt\" "),
        ("cat Documents/rep", "cat \"Documents/report "),
        ("cat Documents/.s", "cat Documents/.secret "),
        ("cat C:\\Users\\me\\Docu", "cat C:\\Users\\me\\Documents\\"),
        ("cat /ho", "cat /home/"),
        ("cat <docu", "cat <documents\\"),
        ("cat caf", "cat caf"),
        ("cat nothing", "cat nothing"),
        ("cat no/such", "cat no/such"),
        ("nosuchcommand", "nosuchcommand"),
        ("", ""),
    ] {
        w.completes(typed, line);
    }
    // In the middle of a line, what follows stays.
    w.press(Key::Escape);
    w.types("cat mus x");
    w.press(Key::Left);
    w.press(Key::Left);
    w.press(Key::Tab);
    assert_eq!(w.line(), "cat music\\ x");

    // Completing a name and running the line finds the file.
    w.completes("cat Documents/report\\ ", "cat Documents/report\\ ");
    w.0.put("/home/me/Documents/a b.txt", b"found it\n");
    w.completes("cat Documents/a", "cat \"Documents/a b.txt\" ");
    let line = w.line().to_string();
    assert_eq!(w.0.run(&line), "found it\n");
}

#[test]
fn a_second_tab_lists_what_is_possible() {
    let mut w = Window::new();
    w.types("ls D");
    w.press(Key::Tab);
    assert_eq!(w.line(), "ls D");
    assert_eq!(w.text(), "> ls D");
    w.press(Key::Tab);
    assert_eq!(w.text(), "> ls D\nDesktop  Documents  Downloads  \nC:\\Users\\me> ls D");
    // Another key in between starts again.
    w.types("o");
    w.press(Key::Tab);
    assert!(w.text().ends_with("> ls Do"));
    w.press(Key::Escape);
    w.types("tr");
    w.press(Key::Tab);
    w.press(Key::Tab);
    assert!(w.text().contains("> tr\ntrash  true  \n"), "{}", w.text());
    // Very many names do not fill the whole screen.
    for i in 0..150 {
        w.0.put(&format!("/tmp/f{i}"), b"");
    }
    w.press(Key::Escape);
    w.types("ls /tmp/f");
    w.press(Key::Tab);
    w.press(Key::Tab);
    assert!(w.text().contains("and 50 more\n"));
}

#[test]
fn tab_does_not_tell_what_is_in_a_locked_folder() {
    let mut w = Window::new();
    w.0.put("/home/me/Documents/secret", b"");
    w.0.quiet("chmod 700 /home/me");
    w.0.terminal.shell.start(&w.0.files, STRANGER, b"stranger");
    w.0.terminal.console.ask(b"> ");
    w.completes("cat /home/me/Doc", "cat /home/me/Doc");
    w.completes("cat /home/me/Documents/se", "cat /home/me/Documents/se");
}

#[test]
fn a_whole_session() {
    let mut w = Window::new();
    w.types("echo hello");
    assert_eq!(w.press(Key::Enter), Action::None);
    assert!(w.0.terminal.is_busy());
    // What is typed while a command runs waits for the next prompt.
    w.types("pwd");
    while w.0.terminal.step(&mut w.0.files, &mut w.0.system, 1) == State::Busy {}
    assert_eq!(w.text(), "> echo hello\nhello\nC:\\Users\\me> pwd");
    w.press(Key::Interrupt);
    assert!(
        w.text().ends_with("> pwd^C\nC:\\Users\\me> ")
            || w.text().ends_with("> pwd\n^C\nC:\\Users\\me> "),
        "{}",
        w.text()
    );
    w.types("x");
    w.press(Key::ClearScreen);
    assert_eq!(w.text(), "C:\\Users\\me> x");
    assert_eq!(w.press(Key::Paste), Action::Paste);
    w.press(Key::Escape);
    w.press(Key::Up);
    assert_eq!(w.line(), "echo hello");
    // Selected text is copied, and only then does Ctrl+C stop things.
    w.press(Key::SelectAll);
    assert_eq!(w.press(Key::Interrupt), Action::Copy);
    let mut out = [0; 20];
    assert_eq!(w.0.terminal.console.copy(&mut out), 10);
    assert_eq!(w.press(Key::Interrupt), Action::None);
    assert_eq!(w.line(), "");
}

/// The longest line that can be typed also runs.
#[test]
fn the_longest_line() {
    let mut w = Window::new();
    w.types("echo ");
    w.types(&"x".repeat(2000));
    assert_eq!(w.line().len(), LINE);
    w.press(Key::Enter);
    while w.0.terminal.step(&mut w.0.files, &mut w.0.system, 50) == State::Busy {}
    assert!(w.text().contains(&format!("\n{}\n", "x".repeat(LINE - 5))));
}
