//! Security: what the firewall lets through. `guard.rs` has the firewall itself, and the
//! Terminal changes the same one with `firewall`. How it looks is in `security/look.rs`.
//!
//! The first thing it says is that nothing is protected yet, because there is no network card.
//! It must never look as if all were well.

mod look;

use chos_abi::call::Status;
use chos_firewall::Address;
use chos_shell::text::Text;

use crate::apps::{Act, App, Group, Input, Program, paint_parts};
use crate::ask::Ask;
use crate::control::{Label, MAIN, OFF, Ui, Widget};
use crate::draw::{AWAY, Painter};
use crate::event::key;
use crate::field::Field;
use crate::geom::{Rect, max, min};
use crate::guard::{
    self, ADD, ALL_PORTS, ASKS, Attempt, Change, Draft, NETWORK, NOTHING, OUTGOING, Outcome, POWER,
    REMOVE, REPLACE, Sentence, address, number_of, place_of, program_at, program_count,
};
use crate::icon::Icon;
use crate::state::{NONE, SHIFT, State as Desktop, WINDOWS};
use crate::words;
use crate::words::Words;

#[repr(C)]
pub struct State {
    /// The rule that is being put together.
    draft: Draft,
    /// How long the rule that is being changed still lasts, or zero.
    left_ms: u64,
    tab: u32,
    /// The number of the selected rule, or zero.
    chosen: u32,
    /// 0 for the list of rules, [`ADD`] for a new one, [`REPLACE`] for another one.
    editing: u32,
    /// The rule that is being changed.
    old: u32,
    /// How long the new rule lasts, as one of the choices.
    lasts: u32,
    /// 1 to show what came in, 0 for what went out.
    log_in: u32,
    /// What is being tried.
    out: u32,
    program: u32,
    protocol: u32,
    /// 0 for nothing, [`CHECK`] or [`PRACTISE`].
    tried: u32,
    outcome: Outcome,
    ask: Ask,
    /// The newest question that the owner did not want to answer. Older ones wait no more.
    put_off: u32,
    /// What is wrong with what was typed.
    problem: Label,
    ports: Field,
    place: Field,
    to: Field,
    port: Field,
}

pub type Memory = State;

const OVERVIEW: u32 = 0;
const RULES: u32 = 1;
const LOG: u32 = 2;
const PAGES: u32 = 4;

// The numbers of the parts. The tabs come first, from 1.
const BANNER: u32 = 9;
const SWITCH: u32 = 10;
const KIND: u32 = 11;
const GOING: u32 = 12;
const COMING: u32 = 13;
const NEW: u32 = 20;
const EDIT: u32 = 21;
const DROP: u32 = 22;
const LIST: u32 = 23;
const WHOLE: u32 = 24;
// The form of a rule. The two choices of each pair follow each other.
const BLOCK: u32 = 30;
const ALLOW: u32 = 31;
const GOES_OUT: u32 = 33;
const COMES_IN: u32 = 34;
const PROGRAM: u32 = 36;
const PROTOCOL: u32 = 37;
const PORTS: u32 = 38;
const PLACE: u32 = 39;
const ADDRESS: u32 = 40;
const NETWORKS: u32 = 41;
const LASTS: u32 = 42;
const SAVE: u32 = 43;
const CANCEL: u32 = 44;
const PROBLEM: u32 = 45;
const LOG_OUT: u32 = 50;
const LOG_IN: u32 = 51;
// The form for trying something.
const T_PROGRAM: u32 = 60;
const T_OUT: u32 = 61;
const T_IN: u32 = 62;
const T_PROTOCOL: u32 = 64;
const T_ADDRESS: u32 = 65;
const T_PORT: u32 = 66;
const CHECK: u32 = 67;
const PRACTISE: u32 = 68;
const RESULT: u32 = 69;
const ABOUT: u32 = 70;
/// The rows of the lists come after this.
const ROWS: u32 = 0x1_0000;

/// [`Ask::about`] when the Terminal wants a change. Questions of the firewall use their own
/// number, which is never this one.
const WANTED: u32 = u32::MAX;

const HOUR: u64 = 3_600_000;

pub struct This;

impl Program for This {
    const APP: App = App::Security;
    const NAME: Words = words!("Security");
    const WORDS: Words = words!("firewall safety permissions block allow protect network ufw");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Security;
    const SIZE: [i32; 2] = [760, 600];
    const SMALLEST: [i32; 2] = [560, 320];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = LIST;

    fn start(state: &mut Desktop, _slot: u32) {
        let me = &mut state.apps.security;
        me.tab = OVERVIEW;
        me.chosen = 0;
        me.editing = 0;
        me.log_in = 0;
        me.out = 1;
        me.program = place_of(number_of(App::Terminal));
        me.protocol = 1;
        me.tried = 0;
        me.problem.clear();
        // An address that is set aside for examples, so it belongs to nobody.
        me.to.set(b"203.0.113.80");
        me.port.set(b"443");
        update(state);
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        if state.apps.security.ask.is_open() {
            look::ask_parts(state, body, ui);
        } else {
            look::parts(state, slot, body, ui);
        }
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        let mouse = p.mouse;
        let asking = state.apps.security.ask.is_open();
        if asking {
            p.mouse = AWAY; // The page stays where it was, and waits.
        }
        look::draw(state, slot, body, p);
        if asking {
            look::parts(state, slot, body, &mut Ui::paint(p, 0));
            p.mouse = mouse;
            look::draw_ask(state, body, state.pressed_in(slot), p);
        } else {
            paint_parts::<Self>(state, slot, body, p);
        }
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        press(state, slot, id);
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        set(state, id, value as u32);
    }

    fn options(state: &Desktop, _slot: u32, id: u32) -> u32 {
        match id {
            KIND | GOING => 2,
            PROGRAM => program_count() + 1,
            T_PROGRAM => program_count(),
            PROTOCOL => 4,
            PLACE | NETWORKS | T_PROTOCOL => 3,
            LASTS => 4 + (state.apps.security.left_ms != 0) as u32,
            _ => 0,
        }
    }

    fn option(_state: &Desktop, _slot: u32, id: u32, number: u32, out: &mut Label) {
        out.add(look::choice_name(id, number).bytes());
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        look::plan(state, body).view
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        look::height(state)
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        let part = crate::apps::part_at(state, slot, x, y);
        matches!(part.widget, Widget::Field) && !part.is(OFF)
    }

    fn wake(state: &mut Desktop, _slot: u32) {
        update(state);
        // Only time that is left can have changed.
        let counts = guard::question(state, 0).is_some() || guard::has_timed(state);
        state.changed |= counts as u32;
    }

    fn is_asking(state: &Desktop, _slot: u32) -> bool {
        state.apps.security.ask.is_open()
    }

    /// No work can be lost here, so shutting down does not wait.
    fn delays(_state: &Desktop, _slot: u32) -> bool {
        false
    }

    fn closed(state: &mut Desktop, _slot: u32) {
        // Closing the window is a way of saying no.
        put_off(state);
        state.apps.security.ask.close();
        state.guard.asked.what = NOTHING;
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.security;
        if me.tab >= PAGES || me.program >= program_count() || me.protocol == 0 {
            return Err("security shows nothing");
        }
        me.ports.check()?;
        me.place.check()?;
        me.to.check()?;
        me.port.check()
    }
}

/// Brings the window to the front, with the question if there is one.
pub fn show(state: &mut Desktop) {
    state.open(App::Security);
    if state.windows_of(App::Security) > 0 {
        update(state);
    }
}

/// Opens the right question, or closes one that is over.
fn update(state: &mut Desktop) {
    let open = state.apps.security.ask.about;
    // One that is on the screen stays there, so that no click lands on another one.
    let about = if open != WANTED && guard::question_with(state, open).is_some() {
        open
    } else if state.guard.asked.what != NOTHING {
        WANTED
    } else {
        match guard::question(state, state.apps.security.put_off) {
            Some(question) => question.id,
            None => 0,
        }
    };
    let me = &mut state.apps.security;
    if about == 0 {
        me.ask.close();
        if me.tried == PRACTISE && me.outcome.answer == ASKS {
            // It waits for an answer no longer.
            me.tried = 0;
        }
    } else if me.ask.about != about {
        me.ask.open(about);
    }
    // To count the seconds, or else the minutes that a rule still lasts.
    let pause = if about == 0 || about == WANTED { 10_000 } else { 1000 };
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        if state.window(slot).open != 0 && state.window(slot).app.same(App::Security) {
            state.wake_in(slot, pause);
        }
        slot += 1;
    }
}

// ---- What can be done ----

/// How many buttons the question has.
fn button_count(state: &Desktop) -> u32 {
    if state.apps.security.ask.about == WANTED { 2 } else { 3 }
}

/// Puts the question of a program off. The firewall blocks what nobody answers.
fn put_off(state: &mut Desktop) {
    let me = &mut state.apps.security;
    if me.ask.is_open() && me.ask.about != WANTED {
        me.put_off = me.ask.about;
    }
}

/// The first button always means no.
fn answered(state: &mut Desktop, choice: u32) {
    let about = state.apps.security.ask.about;
    if about == WANTED {
        let change = state.guard.asked;
        state.guard.asked.what = NOTHING;
        if choice == 1 {
            make(state, &change);
        }
    } else if !guard::may_change(state) {
        // Every answer makes a rule.
        put_off(state);
        state.notice(ONLY_ADMINS.bytes());
        state.apps.security.ask.close();
    } else {
        let lasts = if choice == 1 { HOUR } else { 0 };
        let result = guard::answer(state, about, choice != 0, lasts);
        report(state, result);
    }
    update(state);
}

const ONLY_ADMINS: Words = words!("Only an administrator can change the firewall.");

/// Makes a change that the owner chose here, or says why not.
fn make(state: &mut Desktop, change: &Change) {
    if !guard::may_change(state) {
        return state.notice(ONLY_ADMINS.bytes());
    }
    let result = guard::apply(state, change);
    report(state, result);
}

fn report(state: &mut Desktop, result: Result<(), Status>) {
    if let Err(status) = result {
        state.notice(guard::trouble(status).bytes());
    }
}

fn press(state: &mut Desktop, slot: u32, id: u32) {
    if state.apps.security.ask.is_open() {
        let choice = state.apps.security.ask.answer(id, button_count(state));
        if choice != NONE {
            answered(state, choice);
        }
        return;
    }
    let me = &mut state.apps.security;
    match id {
        1..=PAGES => {
            me.tab = id - 1;
            me.editing = 0;
            state.window_mut(slot).scroll = 0;
        }
        NEW => {
            me.draft = Draft::PLAIN;
            me.left_ms = 0;
            edit(state, slot, ADD);
        }
        EDIT => change_chosen(state, slot),
        DROP => {
            let change = Change::new(REMOVE, me.chosen);
            make(state, &change);
        }
        BLOCK | ALLOW => me.draft.allow = id - BLOCK,
        GOES_OUT | COMES_IN => me.draft.out = (id == GOES_OUT) as u32,
        SAVE => save(state, slot),
        CANCEL => {
            me.editing = 0;
            state.window_mut(slot).scroll = 0;
            state.window_mut(slot).focus = 0;
        }
        LOG_OUT | LOG_IN => {
            me.log_in = id - LOG_OUT;
            state.window_mut(slot).scroll = 0;
        }
        T_OUT | T_IN => {
            me.out = (id == T_OUT) as u32;
            me.tried = 0;
        }
        CHECK | PRACTISE => try_it(state, id),
        _ => {}
    }
}

fn set(state: &mut Desktop, id: u32, value: u32) {
    let change = match id {
        SWITCH => Change::new(POWER, value),
        KIND => Change::new(NETWORK, value),
        GOING => Change::new(OUTGOING, value),
        _ => Change::new(NOTHING, 0),
    };
    if change.what != NOTHING {
        return make(state, &change);
    }
    let me = &mut state.apps.security;
    match id {
        PROGRAM => {
            me.draft.program = match value {
                0 => 0,
                _ => match program_at(value - 1) {
                    Some(app) => number_of(app),
                    None => 0,
                },
            }
        }
        PROTOCOL => me.draft.protocol = value,
        PLACE => me.draft.place = value,
        NETWORKS => me.draft.networks = value,
        LASTS => me.lasts = value,
        T_PROGRAM => {
            me.program = value;
            me.tried = 0;
        }
        T_PROTOCOL => {
            me.protocol = value + 1;
            me.tried = 0;
        }
        _ => {}
    }
}

/// Opens the form. What it starts with is in `draft`.
fn edit(state: &mut Desktop, slot: u32, what: u32) {
    let me = &mut state.apps.security;
    me.editing = what;
    me.problem.clear();
    me.lasts = if me.left_ms != 0 { 4 } else { 0 };
    let mut ports = Label::new();
    if me.draft.ports[0] != ALL_PORTS[0] || me.draft.ports[1] != ALL_PORTS[1] {
        address::say_ports(me.draft.ports, &mut ports);
    }
    me.ports.set(ports.bytes());
    let mut place = Text::<96>::new();
    if me.draft.place == 2 {
        let [a, b] = [me.draft.first, me.draft.last];
        let first = Address { high: a[0], low: a[1] };
        address::say_range(first, Address { high: b[0], low: b[1] }, &mut place);
    }
    me.place.set(place.bytes());
    let window = state.window_mut(slot);
    window.scroll = 0;
    window.focus = PROGRAM;
}

fn change_chosen(state: &mut Desktop, slot: u32) {
    let number = state.apps.security.chosen;
    if let Some(draft) = guard::rule_with(state, number) {
        let me = &mut state.apps.security;
        me.draft = draft;
        me.left_ms = draft.lasts_ms;
        me.old = number;
        edit(state, slot, REPLACE);
    }
}

/// Puts what was typed into the rule. Returns false, and says why, if it makes no sense.
fn read_fields(me: &mut State) -> bool {
    me.problem.clear();
    me.draft.ports = ALL_PORTS;
    if me.has_ports() && !me.ports.bytes().is_empty() {
        match address::parse_ports(me.ports.bytes()) {
            Some(ports) => me.draft.ports = ports,
            None => {
                me.problem.set(b"Ports are numbers from 1 to 65535, such as 80 or 80-90.");
                return false;
            }
        }
    }
    if me.draft.place == 2 {
        match address::parse_range(me.place.bytes()) {
            Some(range) => me.draft.set_range(range),
            None => {
                me.problem.set(b"That is not an address. Such as 203.0.113.0/24.");
                return false;
            }
        }
    }
    me.draft.lasts_ms = match me.lasts {
        1 => 10 * 60_000,
        2 => HOUR,
        3 => 8 * HOUR,
        4 => me.left_ms,
        _ => 0,
    };
    true
}

impl State {
    /// True if the rule in the form is about something that has ports.
    fn has_ports(&self) -> bool {
        self.draft.protocol == 1 || self.draft.protocol == 2
    }

    /// The box that a part stands for, if it is one to type in.
    fn field(&mut self, id: u32) -> Option<&mut Field> {
        match id {
            PORTS => Some(&mut self.ports),
            ADDRESS => Some(&mut self.place),
            T_ADDRESS => Some(&mut self.to),
            T_PORT => Some(&mut self.port),
            _ => None,
        }
    }
}

fn save(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.security;
    if !read_fields(me) {
        return;
    }
    let change = Change { what: me.editing, number: me.old, draft: me.draft };
    if !guard::may_change(state) {
        return state.apps.security.problem.set(ONLY_ADMINS.bytes());
    }
    match guard::apply(state, &change) {
        Ok(()) => {
            // The new one has the highest number.
            let (mut newest, mut place) = (0, 0);
            while let Some((number, _)) = guard::rule_at(state, place) {
                newest = if number > newest { number } else { newest };
                place += 1;
            }
            let me = &mut state.apps.security;
            me.chosen = newest;
            me.editing = 0;
            state.window_mut(slot).scroll = 0;
            state.window_mut(slot).focus = 0;
            show_chosen(state, slot);
        }
        Err(status) => state.apps.security.problem.set(guard::trouble(status).bytes()),
    }
}

fn try_it(state: &mut Desktop, how: u32) {
    let may = guard::may_change(state);
    let me = &mut state.apps.security;
    me.tried = 0;
    me.problem.clear();
    if how == PRACTISE && !may {
        // It leaves something behind, in the log and perhaps as a rule.
        return me.problem.set(b"Only an administrator can practise. Check is for everyone.");
    }
    let Some(address) = address::parse(me.to.bytes()) else {
        me.problem.set(b"That is not an address. Such as 203.0.113.80.");
        return;
    };
    let mut port = 0;
    if me.protocol != 3 {
        match address::parse_ports(me.port.bytes()) {
            Some([first, last]) if first == last => port = first,
            _ => {
                me.problem.set(b"A port is one number from 1 to 65535, such as 443.");
                return;
            }
        }
    }
    let program = match program_at(me.program) {
        Some(app) => number_of(app),
        None => 0,
    };
    let other = [address.high, address.low];
    let attempt = Attempt { out: me.out, program, protocol: me.protocol, port, other };
    let outcome =
        if how == CHECK { guard::check(state, &attempt) } else { guard::practise(state, &attempt) };
    let me = &mut state.apps.security;
    me.tried = how;
    me.outcome = outcome;
    if how == PRACTISE && outcome.answer == ASKS {
        update(state);
    }
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    if state.apps.security.ask.is_open() {
        if matches!(input.act, Act::Key) {
            ask_key(state, input.code);
        }
        return;
    }
    let focus = state.window(slot).focus;
    match input.act {
        Act::Press | Act::Drag => pressed(state, slot, input),
        Act::Char => {
            let me = &mut state.apps.security;
            if let Some(field) = me.field(focus) {
                field.typed(input.code);
                me.tried = 0;
            }
        }
        Act::Key => typed_key(state, slot, focus, input.code),
        Act::Release | Act::Menu => {}
    }
}

fn pressed(state: &mut Desktop, slot: u32, input: &Input) {
    let (scale, part) = (state.scale(), crate::apps::part(state, slot, input.part));
    let x = input.x + state.body(slot).x;
    let press = matches!(input.act, Act::Press);
    if matches!(part.widget, Widget::Field) && !part.is(OFF) {
        let select = !press || state.held & SHIFT != 0;
        if let Some(field) = state.apps.security.field(input.part) {
            field.press(&state.metrics, scale, part.area, x, select);
            state.window_mut(slot).focus = input.part;
        }
    } else if press && state.apps.security.tab == RULES {
        if input.part == LIST {
            state.apps.security.chosen = 0;
        } else if input.part >= ROWS
            && let Some((number, _)) = guard::rule_at(state, input.part - ROWS)
        {
            state.apps.security.chosen = number;
            if input.code == 1 {
                change_chosen(state, slot);
            }
        }
    }
}

fn ask_key(state: &mut Desktop, code: u32) {
    if code == key::ESCAPE {
        // Not now.
        if state.apps.security.ask.about == WANTED {
            state.guard.asked.what = NOTHING;
        }
        put_off(state);
        state.apps.security.ask.close();
        update(state);
        return;
    }
    let count = button_count(state);
    let choice = state.apps.security.ask.key(code, count);
    if choice != NONE {
        answered(state, choice);
    }
}

fn typed_key(state: &mut Desktop, slot: u32, focus: u32, code: u32) {
    let held = state.held;
    let me = &mut state.apps.security;
    let (editing, tab) = (me.editing != 0, me.tab);
    if code == key::ESCAPE && tab == RULES && editing {
        return press(state, slot, CANCEL);
    }
    if me.field(focus).is_some() {
        if code == key::ENTER {
            press(state, slot, if tab == RULES { SAVE } else { CHECK });
        } else if code == key::ESCAPE {
            state.window_mut(slot).focus = 0;
        } else {
            let apps = &mut state.apps;
            if let Some(field) = apps.security.field(focus) {
                field.key(code, held, &mut apps.clipboard);
            }
            apps.security.tried = 0;
        }
        return;
    }
    if tab == RULES && !editing {
        return list_key(state, slot, code);
    }
    let step = match code {
        key::UP => -look::ROW,
        key::DOWN => look::ROW,
        key::PAGE_UP => -200,
        key::PAGE_DOWN => 200,
        _ => return,
    };
    let step = state.px(step.abs()) * step.signum();
    state.window_mut(slot).scroll = max(state.window(slot).scroll + step, 0);
    state.settle_scroll(slot);
}

fn list_key(state: &mut Desktop, slot: u32, code: u32) {
    let last = guard::rule_count(state) as i32 - 1;
    let now = chosen_place(state);
    let place = match code {
        key::DELETE => return press(state, slot, DROP),
        key::ENTER => return change_chosen(state, slot),
        key::END => last,
        key::HOME => 0,
        key::UP if now != NONE => max(now as i32 - 1, 0),
        key::DOWN if now != NONE => min(now as i32 + 1, last),
        key::UP | key::DOWN => 0,
        _ => return,
    };
    if last >= 0
        && let Some((number, _)) = guard::rule_at(state, place as u32)
    {
        state.apps.security.chosen = number;
        show_chosen(state, slot);
    }
}

/// The place of the selected rule in the list, or [`NONE`].
fn chosen_place(state: &Desktop) -> u32 {
    let mut place = 0;
    while let Some((number, _)) = guard::rule_at(state, place) {
        if number == state.apps.security.chosen {
            return place;
        }
        place += 1;
    }
    NONE
}

fn show_chosen(state: &mut Desktop, slot: u32) {
    let place = chosen_place(state);
    if place != NONE {
        let h = state.px(look::ROW);
        state.scroll_to(slot, Rect::new(0, place as i32 * h, 1, h));
    }
}
