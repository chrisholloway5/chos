//! Sticky Notes: small coloured pages that stay on top of the other windows.
//!
//! Each note is a text file in the folder `Notes`, which any other program can read and
//! change. The first line says its colour, such as `Colour: Blue`. A note is written to its
//! file a moment after the last change, so there is nothing to save by hand.

use chos_shell::files::{ENTRIES, Error, FILE, FOLDER, Files, Id};
use chos_shell::text::{Text, decode, encode, same_word, starts_with};

use crate::apps::{Act, App, Group, Input, ME, Program, Title, part, view};
use crate::control::{CHOSEN, Label, OFF, OWN, PASS, Part, Ui, Widget};
use crate::draw::Painter;
use crate::geom::{Rect, Scale, max};
use crate::icon::{Icon, WEIGHT};
use crate::page::{Did, LINE, LONGEST, Page, Paper};
use crate::place::Action;
use crate::state::{NONE, SHIFT, Spot, State as Desktop, Target, WINDOWS};
use crate::theme::{Role, fade};
use crate::words;
use crate::words::Words;

#[repr(C)]
pub struct State {
    /// The file, or [`Id::NONE`] while nothing was written yet.
    file: Id,
    /// [`chos_shell::files::Info::version`] when it was last read or written.
    version: u64,
    colour: u32,
    /// 1 if the file does not have the last changes yet.
    dirty: u32,
    /// 1 if saving failed and the owner was told. Closing again then loses the note.
    warned: u32,
    page: Page,
}

pub type Memory = [State; WINDOWS];

// The numbers of the parts.
const TEXT: u32 = 1;
const ADD: u32 = 2;
const LIST: u32 = 3;
const REMOVE: u32 = 4;
const COLOUR: u32 = 0x10;

const COLOURS: u32 = 6;
const LAST_COLOUR: u32 = COLOUR + COLOURS - 1;

/// How long after a change a note is written to its file.
const SAVE_MS: u32 = 600;

const START: [u8; 8] = *b"Colour: ";
/// The longest first line, with its end.
const HEAD: usize = 24;

const MENU: [Action; 5] =
    [Action::Undo, Action::Cut, Action::Copy, Action::Paste, Action::SelectAll];

pub struct This;

impl Program for This {
    const APP: App = App::Notes;
    const NAME: Words = words!("Sticky Notes");
    const WORDS: Words = words!("post-it reminder yellow paper memo");
    const GROUP: Group = Group::Everyday;
    const ICON: Icon = Icon::StickyNote;
    const SIZE: [i32; 2] = [290, 280];
    const SMALLEST: [i32; 2] = [270, 160];
    const MEMORY: usize = size_of::<State>();
    const ON_TOP: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = TEXT;

    /// Shows a note that is not open yet. If there is none, it starts a new one.
    fn start(state: &mut Desktop, slot: u32) {
        blank(state, slot, 0);
        let mut number = 0;
        loop {
            let id = note(state, number);
            if !id.exists() {
                return;
            }
            if is_open(state, id) == NONE {
                return load(state, slot, id);
            }
            number += 1;
        }
    }

    /// The first words of the note.
    fn title(state: &Desktop, slot: u32, out: &mut Title) {
        let mut words = Label::new();
        first_words(state.apps.notes[slot as usize].page.bytes(), &mut words);
        out.add(if words.is_empty() { b"New note" } else { words.bytes() });
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        parts(state, slot, body, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        match id {
            ADD => {
                let colour = state.apps.notes[slot as usize].colour;
                let new = state.open_window(App::Notes);
                if new != NONE {
                    blank(state, new, colour);
                }
            }
            LIST => {
                let from = Target { spot: Spot::Part, index: slot, edges: LIST };
                let area = part(state, slot, LIST).area;
                state.open_list(from, area, -1);
            }
            REMOVE => remove(state, slot),
            COLOUR..=LAST_COLOUR => {
                state.apps.notes[slot as usize].colour = id - COLOUR;
                changed(state, slot);
            }
            _ => {}
        }
    }

    fn set(state: &mut Desktop, slot: u32, id: u32, value: i32) {
        if id == LIST {
            show(state, slot, value as u32);
        }
    }

    fn options(state: &Desktop, _slot: u32, id: u32) -> u32 {
        let mut count = 0;
        while id == LIST && note(state, count).exists() {
            count += 1;
        }
        count
    }

    fn option(state: &Desktop, _slot: u32, _id: u32, number: u32, out: &mut Label) {
        let (files, id) = (&state.apps.files, note(state, number));
        let mut start = [0u8; HEAD + 64];
        if id.exists()
            && let Ok(len) = files.read(ME, id, 0, &mut start)
        {
            let (_, head) = read_head(&start[..len]);
            first_words(&start[head..len], out);
        }
        if out.is_empty() {
            out.add(b"An empty note");
        }
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        sheet(state.scale(), body)
    }

    fn height(state: &Desktop, slot: u32) -> i32 {
        let lines = state.apps.notes[slot as usize].page.line_count(&paper(state, slot));
        lines * state.px(LINE) + 2 * state.px(PAD)
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        sheet(state.scale(), state.body(slot)).contains(x, y)
    }

    fn menu(_state: &Desktop, _slot: u32) -> &'static [Action] {
        &MENU
    }

    fn can(state: &Desktop, slot: u32, action: Action) -> bool {
        state.apps.notes[slot as usize].page.can(action, &state.apps.clipboard)
    }

    fn perform(state: &mut Desktop, slot: u32, action: Action) {
        let apps = &mut state.apps;
        let did = apps.notes[slot as usize].page.perform(action, &mut apps.clipboard);
        after(state, slot, did);
    }

    fn wake(state: &mut Desktop, slot: u32) {
        save(state, slot);
    }

    fn may_close(state: &mut Desktop, slot: u32) -> bool {
        if save(state, slot) || state.apps.notes[slot as usize].warned != 0 {
            return true;
        }
        state.apps.notes[slot as usize].warned = 1;
        false
    }

    /// A note without text is not worth keeping.
    fn closed(state: &mut Desktop, slot: u32) {
        save(state, slot);
        let apps = &mut state.apps;
        let me = &mut apps.notes[slot as usize];
        if me.file.exists() && me.page.bytes().is_empty() {
            let _ = apps.files.recycle(ME, me.file);
        }
        me.file = Id::NONE;
    }

    fn refresh(state: &mut Desktop, slot: u32) {
        refresh(state, slot);
    }

    fn check(state: &Desktop, slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.notes[slot as usize];
        if me.colour >= COLOURS {
            return Err("a note has no colour");
        }
        me.page.check()
    }
}

const fn colour_name(colour: u32) -> Words {
    match colour {
        0 => words!("Yellow"),
        1 => words!("Green"),
        2 => words!("Blue"),
        3 => words!("Purple"),
        4 => words!("Pink"),
        _ => words!("Grey"),
    }
}

/// The colour of the paper with the light and the dark theme. The text can be read on all.
const fn paper_colour(colour: u32, dark: bool) -> u32 {
    let [light, deep] = match colour {
        0 => [0xfffff3b8, 0xff4d4419],
        1 => [0xffdcf5d0, 0xff2b4524],
        2 => [0xffd5ebfc, 0xff203f58],
        3 => [0xffe8defa, 0xff3f3260],
        4 => [0xffffdde8, 0xff5a2c40],
        _ => [0xffe9ebee, 0xff3a3d44],
    };
    if dark { deep } else { light }
}

// ---- Files ----

/// The colour that the first line names, and how many bytes that line takes. Without such a
/// line the note is yellow.
fn read_head(text: &[u8]) -> (u32, usize) {
    if !starts_with(text, &START) {
        return (0, 0);
    }
    let mut end = START.len();
    while end < text.len() && end < HEAD && text[end] != b'\n' {
        end += 1;
    }
    if end == text.len() || text[end] != b'\n' {
        return (0, 0);
    }
    let windows_end = text[end - 1] == b'\r';
    let name = &text[START.len()..end - windows_end as usize];
    let mut colour = 0;
    while colour < COLOURS {
        if same_word(name, colour_name(colour).bytes()) {
            return (colour, end + 1);
        }
        colour += 1;
    }
    (0, 0)
}

/// The folder that the notes are in, or [`Id::NONE`].
fn folder(state: &Desktop) -> Id {
    let files = &state.apps.files;
    match files.find(ME, state.apps.home, b"Notes") {
        Ok(id) if files.is_folder(id) => id,
        _ => Id::NONE,
    }
}

/// A text file that is short enough to show all of it. Longer ones are for the Text Editor.
fn is_note(files: &Files, id: Id) -> bool {
    let name = files.name(id);
    let ends = name.len() > 4 && same_word(&name[name.len() - 4..], b".txt");
    ends && matches!(files.info(id), Ok(info) if info.kind == FILE && info.size as usize <= LONGEST)
}

/// One of the notes in the folder, in the order of their names.
fn note(state: &Desktop, number: u32) -> Id {
    let (files, folder) = (&state.apps.files, folder(state));
    if !folder.exists() {
        return Id::NONE;
    }
    let mut id = files.first(ME, folder).unwrap_or(Id::NONE);
    let mut left = number;
    while id.exists() {
        if is_note(files, id) {
            if left == 0 {
                return id;
            }
            left -= 1;
        }
        id = files.next(id).unwrap_or(Id::NONE);
    }
    Id::NONE
}

/// The window that shows a note, or [`NONE`].
fn is_open(state: &Desktop, id: Id) -> u32 {
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        let window = state.window(slot);
        let shown = state.apps.notes[slot as usize].file;
        if window.open != 0 && window.app.same(App::Notes) && shown == id {
            return slot;
        }
        slot += 1;
    }
    NONE
}

fn blank(state: &mut Desktop, slot: u32, colour: u32) {
    let me = &mut state.apps.notes[slot as usize];
    me.file = Id::NONE;
    me.version = 0;
    me.colour = colour;
    me.dirty = 0;
    me.warned = 0;
    me.page.set(&[]);
}

fn load(state: &mut Desktop, slot: u32, id: Id) {
    let apps = &mut state.apps;
    let me = &mut apps.notes[slot as usize];
    let mut start = [0u8; HEAD + 1];
    let Ok(len) = apps.files.read(ME, id, 0, &mut start) else { return };
    let (colour, head) = read_head(&start[..len]);
    if me.page.load(&apps.files, ME, id, head).is_err() {
        return;
    }
    me.file = id;
    me.colour = colour;
    me.dirty = 0;
    me.warned = 0;
    me.version = version(&apps.files, id);
}

fn version(files: &Files, id: Id) -> u64 {
    files.info(id).map_or(0, |info| info.version)
}

/// Writes the note to its file if something changed. Returns false if that was not possible.
fn save(state: &mut Desktop, slot: u32) -> bool {
    let apps = &mut state.apps;
    let me = &mut apps.notes[slot as usize];
    // No file is made for a note without text.
    if me.dirty == 0 || !me.file.exists() && me.page.bytes().is_empty() {
        return true;
    }
    match write(&mut apps.files, apps.home, me) {
        Ok(()) => {
            me.dirty = 0;
            me.warned = 0;
            me.version = version(&apps.files, me.file);
            true
        }
        Err(error) => {
            state.notice(error.text());
            false
        }
    }
}

fn write(files: &mut Files, home: Id, me: &mut State) -> Result<(), Error> {
    let mut head = Text::<HEAD>::new();
    head.add(&START);
    head.add(colour_name(me.colour).bytes());
    head.push(b'\n');
    let size = head.len() + me.page.bytes().len();
    let old = if me.file.exists() { files.info(me.file)?.size as usize } else { 0 };
    // Nothing of the old text may get lost if there is no room for the new one.
    if !files.fits(size, old) {
        return Err(Error::DiskFull);
    }
    if !me.file.exists() {
        me.file = new_file(files, home)?;
    }
    files.write(ME, me.file, 0, head.bytes())?;
    files.write(ME, me.file, head.len(), me.page.bytes())?;
    files.cut_to(ME, me.file, size)
}

/// Makes `Note 1.txt`, or the first other number that is free.
fn new_file(files: &mut Files, home: Id) -> Result<Id, Error> {
    let folder = match files.find(ME, home, b"Notes") {
        Ok(id) => id,
        Err(Error::NotFound) => files.create(ME, home, b"Notes", FOLDER)?,
        Err(error) => return Err(error),
    };
    let mut number = 1;
    while number <= ENTRIES as u64 {
        let mut name = Text::<24>::new();
        name.add(b"Note ");
        name.number(number);
        name.add(b".txt");
        match files.find(ME, folder, name.bytes()) {
            Err(Error::NotFound) => return files.create(ME, folder, name.bytes(), FILE),
            Err(error) => return Err(error),
            Ok(_) => number += 1,
        }
    }
    Err(Error::TooManyFiles)
}

/// Some files changed, perhaps this one, perhaps by another program.
fn refresh(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.notes[slot as usize];
    let id = me.file;
    if !id.exists() {
        return;
    }
    if !state.apps.files.is_there(id) {
        // Its file was deleted. What was typed since then goes to a new one.
        me.file = Id::NONE;
        if me.dirty == 0 {
            state.close(slot);
        }
    } else if me.dirty == 0 && version(&state.apps.files, id) != me.version {
        if is_note(&state.apps.files, id) {
            load(state, slot, id);
        } else {
            // It is too long for a note now, and must not be cut off.
            state.close(slot);
        }
    }
}

// ---- What happens ----

/// Opens the note with this number, or goes to its window.
fn show(state: &mut Desktop, slot: u32, number: u32) {
    let id = note(state, number);
    if !id.exists() {
        return;
    }
    let shown = is_open(state, id);
    if shown != NONE {
        return state.focus(shown);
    }
    let me = &state.apps.notes[slot as usize];
    // A window with nothing in it can be used again.
    let empty = !me.file.exists() && me.page.bytes().is_empty();
    let slot = if empty { slot } else { state.open_window(App::Notes) };
    if slot != NONE {
        load(state, slot, id);
    }
}

fn remove(state: &mut Desktop, slot: u32) {
    // The bin gets the note as it is now, also if it was too new to have a file.
    let saved = save(state, slot);
    let file = state.apps.notes[slot as usize].file;
    if !saved && !file.exists() {
        return; // Nothing would be left of it.
    }
    if file.exists() {
        if let Err(error) = state.apps.files.recycle(ME, file) {
            return state.notice(error.text());
        }
        state.notice(b"The note is in the Recycle Bin.");
    }
    let me = &mut state.apps.notes[slot as usize];
    me.file = Id::NONE;
    me.dirty = 0;
    state.close(slot);
}

fn changed(state: &mut Desktop, slot: u32) {
    state.apps.notes[slot as usize].dirty = 1;
    state.wake_in(slot, SAVE_MS);
}

fn after(state: &mut Desktop, slot: u32, did: Did) {
    match did {
        Did::Nothing => return,
        Did::Full => return state.notice(b"There is no more room on this note."),
        Did::Changed => changed(state, slot),
        Did::Moved => {}
    }
    let mark = state.apps.notes[slot as usize].page.mark(&paper(state, slot));
    let pad = state.px(PAD);
    state.scroll_to(slot, Rect::new(0, mark.y, 1, mark.h + 2 * pad));
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let (scale, held) = (state.scale(), state.held);
    let (width, pad) = (paper(state, slot).width, scale.px(PAD));
    let rows = max(view(state, slot).h / scale.px(LINE) - 1, 1);
    let apps = &mut state.apps;
    let page = &mut apps.notes[slot as usize].page;
    let paper = Paper { metrics: &state.metrics, scale, width };
    let (x, y) = (input.x - pad, input.y - pad);
    let did = match input.act {
        Act::Press if input.part == TEXT => {
            page.press(&paper, x, y, held & SHIFT != 0);
            if input.code == 1 {
                page.select_word();
            }
            Did::Moved
        }
        Act::Drag if input.part == TEXT => {
            page.press(&paper, x, y, true);
            Did::Moved
        }
        Act::Menu if input.part == TEXT && !page.is_selected(&paper, x, y) => {
            page.press(&paper, x, y, false);
            Did::Moved
        }
        Act::Char => page.typed(input.code),
        Act::Key => page.key(input.code, held, rows, &paper, &mut apps.clipboard),
        _ => Did::Nothing,
    };
    after(state, slot, did);
}

// ---- Where things are ----

const PAD: i32 = 12;
const FOOT: i32 = 40;

/// The part of the window for the text.
fn sheet(scale: Scale, body: Rect) -> Rect {
    Rect { h: max(body.h - scale.px(FOOT), 0), ..body }
}

/// The text wraps at the width that leaves room for the scroll bar.
fn paper(state: &Desktop, slot: u32) -> Paper<'_> {
    let width = max(state.body(slot).w - 2 * state.px(PAD) - state.px(6), 1);
    Paper { metrics: &state.metrics, scale: state.scale(), width }
}

/// A button at the bottom: three from the left end, or the last one from the right end.
fn button(scale: Scale, body: Rect, number: i32) -> Rect {
    let (side, pad) = (scale.px(30), scale.px(6));
    let y = body.bottom() - scale.px(FOOT) + (scale.px(FOOT) - side) / 2;
    let x = if number < 2 { body.x + pad + number * side } else { body.right() - pad - side };
    Rect::new(x, y, side, side)
}

/// The colours stand in the middle.
fn swatch(scale: Scale, body: Rect, colour: u32) -> Rect {
    let (side, gap) = (scale.px(20), scale.px(6));
    let all = COLOURS as i32 * (side + gap) - gap;
    let y = body.bottom() - scale.px(FOOT) + (scale.px(FOOT) - side) / 2;
    let x = body.x + (body.w - all) / 2 + scale.px(15);
    Rect::new(x + colour as i32 * (side + gap), y, side, side)
}

// ---- What there is ----

/// The first line of a note that has something on it.
fn first_words(text: &[u8], out: &mut Label) {
    let mut i = 0;
    while i < text.len() && matches!(text[i], b' ' | b'\n' | b'\r') {
        i += 1;
    }
    while i < text.len() && !matches!(text[i], b'\n' | b'\r') && out.len() < 40 {
        // Damaged letters, from a file that is no text, come out whole.
        let letter = decode(&text[i..]);
        let mut bytes = [0u8; 4];
        let len = encode(letter.code, &mut bytes);
        out.add(&bytes[..len]);
        i += letter.len as usize;
    }
}

fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.notes[slot as usize]);
    controls(state, slot, body, ui);
    let mut words = Label::new();
    if ui.reads() {
        first_words(me.page.bytes(), &mut words);
    }
    let text = Part::new(Widget::Document, TEXT, sheet(scale, body)).with(OWN);
    ui.add_with(text, b"Text of the note", words.bytes());
}

fn controls(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.notes[slot as usize]);
    let add = Part::new(Widget::Button, ADD, button(scale, body, 0));
    ui.add(add.icon(Icon::Plus), words!("New note"));
    let none = !note(state, 0).exists();
    let list = Part::new(Widget::Button, LIST, button(scale, body, 1)).icon(Icon::Down);
    ui.add(list.when(none, OFF), words!("All notes"));
    let mut i = 0;
    while i < COLOURS {
        let part = Part::new(Widget::Option, COLOUR + i, swatch(scale, body, i)).with(OWN);
        ui.add(part.when(me.colour == i, CHOSEN).when(me.colour != i, PASS), colour_name(i));
        i += 1;
    }
    let remove = Part::new(Widget::Button, REMOVE, button(scale, body, 2)).icon(Icon::Bin);
    ui.add(remove, words!("Delete this note"));
}

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.notes[slot as usize];
    let dark = state.look.dark != 0;
    let (scale, ink) = (p.scale, p.colour(Role::Text));
    p.fill(body, 0, paper_colour(me.colour, dark));
    let sheet = sheet(scale, body);
    let old = p.narrow(sheet);
    let pad = p.px(PAD);
    let top = sheet.y + pad - state.window(slot).scroll;
    let place = Rect { x: sheet.x + pad, y: top, w: paper(state, slot).width, h: sheet.h };
    let mark = state.active == slot && state.window(slot).focus == 0 && state.caret_on();
    me.page.draw(p, &state.metrics, place, mark);
    p.widen(old);

    p.fill(Rect { y: sheet.bottom(), h: 1, ..body }, 0, fade(ink, 15));
    controls(state, slot, body, &mut Ui::paint(p, state.pressed_in(slot)));
    let mut i = 0;
    while i < COLOURS {
        let place = swatch(scale, body, i);
        let round = place.h / 2;
        p.fill(place, round, paper_colour(i, dark));
        p.outline(place, round, 1.0, fade(ink, if p.over(&place) { 90 } else { 45 }));
        if me.colour == i {
            p.icon(Icon::Tick, place.inset(p.px(4)), WEIGHT * 1.6, ink);
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_gives_the_colour() {
        assert_eq!(read_head(b"Colour: Blue\nMilk"), (2, 13));
        assert_eq!(read_head(b"Colour: grey\r\nMilk"), (5, 14));
        assert_eq!(read_head(b"Colour: Pink\n"), (4, 13));
        for text in ["", "Milk", "Colour: ", "Colour: Blue", "Colour: \n", "Colour: Beige\nMilk"] {
            assert_eq!(read_head(text.as_bytes()), (0, 0), "{text}");
        }
        assert_eq!(read_head(&[&START[..], &[b'x'; 100]].concat()), (0, 0));
        for colour in 0..COLOURS {
            let head = [&START[..], colour_name(colour).bytes(), b"\n"].concat();
            assert!(head.len() <= HEAD);
            assert_eq!(read_head(&head), (colour, head.len()));
        }
    }

    #[test]
    fn the_text_can_be_read_on_every_colour() {
        let light = |colour: u32| {
            let part = |shift: u32| {
                let c = (colour >> shift & 255) as f64 / 255.0;
                if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
        };
        for colour in 0..COLOURS {
            for dark in [false, true] {
                // SAFETY: zero bytes are a valid start.
                let mut look: crate::theme::Look = unsafe { core::mem::zeroed() };
                look.dark = dark as u32;
                let (a, b) = (light(paper_colour(colour, dark)), light(look.colour(Role::Text)));
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(contrast > 7.0, "{colour} {dark}: {contrast}");
            }
        }
    }
}
