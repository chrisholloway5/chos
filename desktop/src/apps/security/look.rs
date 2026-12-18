//! Where everything in Security is, what it says, and how it is drawn.

use super::*;
use crate::control::{CHOSEN, ON, OWN, PASS, Part};
use crate::draw::Align;
use crate::font::Face;
use crate::geom::Scale;
use crate::guard::YES;
use crate::icon::WEIGHT;
use crate::theme::{Role, fade};
use crate::tile;

const PAD: i32 = 16;
/// The height of a rule in the list, of a line of the log, and of a line of a form.
pub const ROW: i32 = 34;
const LOG_ROW: i32 = 50;
const FORM: i32 = 42;

// ---- Where things are ----

pub struct Plan {
    banner: Rect,
    tabs: Rect,
    /// The row of buttons above a list.
    tools: Rect,
    /// What moves when it is scrolled.
    pub view: Rect,
    foot: Rect,
}

pub fn plan(state: &Desktop, body: Rect) -> Plan {
    let scale = state.scale();
    let me = &state.apps.security;
    let banner = Rect { h: scale.px(62), ..body };
    let tabs = Rect { y: banner.bottom(), h: scale.px(42), ..body };
    let form = me.tab == RULES && me.editing != 0;
    let has_tools = me.tab == RULES && !form || me.tab == LOG;
    let tools = Rect { y: tabs.bottom(), h: if has_tools { scale.px(48) } else { 0 }, ..body };
    let foot = if form {
        scale.px(56)
    } else if me.tab == RULES {
        scale.px(46)
    } else {
        0
    };
    let top = tools.bottom() + if has_tools { 0 } else { scale.px(12) };
    let view = Rect { y: top, h: max(body.bottom() - foot - top, 1), ..body };
    Plan { banner, tabs, tools, view, foot: Rect { y: body.bottom() - foot, h: foot, ..body } }
}

/// How tall everything in the `view` is.
pub fn height(state: &Desktop) -> i32 {
    let me = &state.apps.security;
    match me.tab {
        OVERVIEW => 5 * state.px(tile::HIGH + tile::GAP) + state.px(PAD),
        RULES if me.editing != 0 => FORM_NAMES.len() as i32 * state.px(FORM),
        RULES => guard::rule_count(state) as i32 * state.px(ROW),
        LOG => log_count(state) as i32 * state.px(LOG_ROW),
        _ => 6 * state.px(FORM) + state.px(180),
    }
}

fn tab_place(scale: Scale, tabs: Rect, number: u32) -> Rect {
    let w = scale.px(110);
    Rect::new(tabs.x + scale.px(8) + number as i32 * w, tabs.y + scale.px(4), w, scale.px(36))
}

const fn tab_name(number: u32) -> Words {
    match number {
        OVERVIEW => words!("Overview"),
        RULES => words!("Rules"),
        LOG => words!("Log"),
        _ => words!("Try it"),
    }
}

fn card(scale: Scale, view: Rect, scroll: i32, number: i32) -> Rect {
    let pad = scale.px(PAD);
    let y = view.y - scroll + number * scale.px(tile::HIGH + tile::GAP);
    Rect::new(view.x + pad, y, view.w - 2 * pad, scale.px(tile::HIGH))
}

fn control(scale: Scale, card: Rect, w: i32) -> Rect {
    let (w, h) = (scale.px(w), scale.px(32));
    Rect::new(card.right() - scale.px(16) - w, card.y + (card.h - h) / 2, w, h)
}

/// One line of a form: the place of its name, and that of what can be set.
fn form_row(scale: Scale, view: Rect, scroll: i32, number: i32) -> [Rect; 2] {
    let y = view.y - scroll + number * scale.px(FORM);
    let (pad, h) = (scale.px(PAD), scale.px(32));
    let name = Rect::new(view.x + pad, y, scale.px(150), h);
    let x = name.right() + scale.px(8);
    [name, Rect::new(x, y, min(view.right() - pad - x, scale.px(340)), h)]
}

/// The left or right half of a place for two choices.
fn half(area: Rect, number: i32) -> Rect {
    let w = area.w / 2;
    Rect { x: area.x + number * w, w, ..area }
}

fn tool(scale: Scale, tools: Rect, number: i32) -> Rect {
    let (w, h) = (scale.px(112), scale.px(32));
    let x = tools.x + scale.px(PAD) + number * (w + scale.px(8));
    Rect::new(x, tools.y + scale.px(8), w, h)
}

fn foot_button(scale: Scale, foot: Rect, number: i32) -> Rect {
    let (w, h) = (scale.px(96), scale.px(32));
    let x = foot.right() - scale.px(PAD) - w - number * (w + scale.px(8));
    Rect::new(x, foot.bottom() - scale.px(12) - h, w, h)
}

fn row_place(scale: Scale, view: Rect, scroll: i32, row: u32, high: i32) -> Rect {
    let h = scale.px(high);
    Rect { y: view.y - scroll + row as i32 * h, h, ..view }
}

fn log_count(state: &Desktop) -> u32 {
    let out = state.apps.security.log_in == 0;
    let mut count = 0;
    while guard::log_line(state, out, count).is_some() {
        count += 1;
    }
    count
}

// ---- The question ----

/// The words of the question. "No" comes first, because Enter must never open a door.
fn question(state: &Desktop, title: &mut Sentence, text: &mut Sentence) -> [Words; 3] {
    if state.apps.security.ask.about == WANTED {
        title.add(b"Terminal wants to let more through");
        guard::say_change(state, &state.guard.asked, text);
        return [words!("No"), words!("Yes"), words!("")];
    }
    if let Some(question) = guard::question(state) {
        title.add(guard::program_name(question.program.0).bytes());
        title.add(b" wants to connect");
        text.add(b"To ");
        address::say(question.remote.address, text);
        text.add(b", ");
        text.add(guard::protocol_name(question.protocol as u32).bytes());
        if question.remote.port > 0 && question.remote.port <= ALL_PORTS[1] {
            text.add(b" port ");
            text.number(question.remote.port as u64);
        }
        text.add(b". This is only practice. No answer means no: ");
        text.number(guard::seconds_left(state, &question));
        text.add(b" seconds left.");
    } else {
        title.add(b"This question is over");
        text.add(b"It stays blocked.");
    }
    [words!("Block"), words!("Allow 1 hour"), words!("Allow")]
}

pub fn ask_parts(state: &Desktop, body: Rect, ui: &mut Ui) {
    let (mut title, mut text) = (Sentence::new(), Sentence::new());
    let buttons = question(state, &mut title, &mut text);
    let buttons = &buttons[..button_count(state) as usize];
    let ask = &state.apps.security.ask;
    ask.parts(state.scale(), body, title.bytes(), text.bytes(), buttons, ui);
}

pub fn draw_ask(state: &Desktop, body: Rect, pressed: u32, p: &mut Painter) {
    let (mut title, mut text) = (Sentence::new(), Sentence::new());
    let buttons = question(state, &mut title, &mut text);
    let buttons = &buttons[..button_count(state) as usize];
    state.apps.security.ask.draw(p, body, title.bytes(), text.bytes(), buttons, pressed);
}

// ---- The parts ----

/// What stands at the top of every page.
fn banner_words(state: &Desktop) -> [Words; 2] {
    let first = words!("No network card is connected yet, so nothing is protected today.");
    if guard::is_on(state) {
        [first, words!("Rules and tries work already. They are forgotten when you shut down.")]
    } else {
        [first, words!("The firewall is also switched off, until chos starts again.")]
    }
}

pub fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let plan = plan(state, body);
    let scale = state.scale();
    let me = &state.apps.security;
    let [first, second] = banner_words(state);
    let banner = Part::new(Widget::Note, BANNER, plan.banner).with(OWN);
    ui.add_with(banner, first.bytes(), second.bytes());
    let mut i = 0;
    while i < PAGES {
        let part = Part::new(Widget::Tab, i + 1, tab_place(scale, plan.tabs, i));
        ui.add(part.when(me.tab == i, CHOSEN).when(me.tab != i, PASS), tab_name(i));
        i += 1;
    }
    let scroll = state.window(slot).scroll;
    match me.tab {
        OVERVIEW => overview_parts(state, plan.view, scroll, ui),
        RULES if me.editing != 0 => form_parts(state, &plan, scroll, ui),
        RULES => rule_parts(state, &plan, scroll, ui),
        LOG => log_parts(state, &plan, scroll, ui),
        _ => try_parts(state, plan.view, scroll, ui),
    }
}

/// The words of a drop-down's choice.
pub fn choice_name(id: u32, number: u32) -> Words {
    match (id, number) {
        (KIND, 0) => words!("Public"),
        (KIND, _) => words!("Private"),
        (GOING, 0) => words!("Ask the first time"),
        (GOING, _) => words!("Let them all"),
        (PROGRAM, 0) => words!("Every program"),
        (PROGRAM, _) => app_name(number - 1),
        (T_PROGRAM, _) => app_name(number),
        (PROTOCOL, _) => guard::protocol_name(number),
        (T_PROTOCOL, _) => guard::protocol_name(number + 1),
        (PLACE, 0) => words!("Anywhere"),
        (PLACE, 1) => words!("This network"),
        (PLACE, _) => words!("Certain addresses"),
        (NETWORKS, 0) => words!("Public and private"),
        (NETWORKS, 1) => words!("Public ones only"),
        (NETWORKS, _) => words!("Private ones only"),
        (_, 1) => words!("10 minutes"),
        (_, 2) => words!("1 hour"),
        (_, 3) => words!("8 hours"),
        (_, 4) => words!("As long as it did"),
        _ => words!("For ever"),
    }
}

fn app_name(place: u32) -> Words {
    match program_at(place) {
        Some(app) => app.name(),
        None => words!(""),
    }
}

/// A drop-down with what it is set to.
fn choice(id: u32, area: Rect, now: u32, name: Words, ui: &mut Ui) {
    let part = Part::new(Widget::Choice, id, area).value(now as i32, 0, 0, 1);
    ui.add_with(part, name.bytes(), choice_name(id, now).bytes());
}

/// Two choices next to each other.
fn pair(id: u32, area: Rect, now: u32, names: [Words; 2], ui: &mut Ui) {
    let mut i = 0;
    while i < 2 {
        let part = Part::new(Widget::Option, id + i, half(area, i as i32)).with(OWN);
        ui.add(part.when(now == i, CHOSEN).when(now != i, PASS), names[i as usize]);
        i += 1;
    }
}

const WHAT_OTHERS_DO: Words =
    words!("Blocked, unless a rule allows it or it answers something this PC asked for.");

fn overview_words(state: &Desktop, number: i32, about: &mut Sentence) -> Words {
    match number {
        0 => {
            about.add(if guard::is_on(state) {
                b"Every connection is checked, as soon as there is one.".as_slice()
            } else {
                b"Nothing would be checked. Everything would get through."
            });
            words!("Firewall")
        }
        1 => {
            let about_public = words!("Like in a café. Rules for private networks do not count.");
            let about_private = words!("Like at home. Rules for public networks do not count.");
            let private = guard::is_private(state);
            about.add(if private { about_private } else { about_public }.bytes());
            words!("This network is")
        }
        2 => {
            about.add(if guard::is_open(state) {
                b"Anything on this PC may connect, unless a rule blocks it.".as_slice()
            } else {
                b"No answer within a minute means no."
            });
            words!("When a program connects")
        }
        3 => {
            about.add(WHAT_OTHERS_DO.bytes());
            words!("When others connect to this PC")
        }
        _ => {
            let [blocked, allowed, asked] = guard::counts(state);
            about.number(allowed);
            about.add(b" let through, ");
            about.number(asked);
            about.add(b" held for your answer, ");
            about.number(blocked);
            about.add(b" blocked. All of it was practice.");
            words!("So far")
        }
    }
}

fn overview_parts(state: &Desktop, view: Rect, scroll: i32, ui: &mut Ui) {
    let old = ui.narrow(view, true);
    let scale = state.scale();
    let mut about = Sentence::new();
    let mut number = 0;
    while number < 5 {
        let place = card(scale, view, scroll, number);
        about.clear();
        let name = overview_words(state, number, &mut about);
        if ui.reads() {
            // The box says it already, so nothing has to be drawn here.
            let part = Part::new(Widget::Note, COMING + number as u32, place).with(OWN);
            ui.add_with(part, name.bytes(), about.bytes());
        }
        match number {
            0 => {
                let switch = Part::new(Widget::Switch, SWITCH, control(scale, place, 84));
                ui.add(switch.when(guard::is_on(state), ON), name);
            }
            1 => {
                let now = guard::is_private(state) as u32;
                choice(KIND, control(scale, place, 180), now, name, ui);
            }
            2 => {
                let now = guard::is_open(state) as u32;
                choice(GOING, control(scale, place, 180), now, name, ui);
            }
            _ => {}
        }
        number += 1;
    }
    ui.widen(old, true);
}

fn rule_parts(state: &Desktop, plan: &Plan, scroll: i32, ui: &mut Ui) {
    let scale = state.scale();
    let chosen = chosen_place(state);
    let off = chosen == NONE;
    ui.add(Part::new(Widget::Button, NEW, tool(scale, plan.tools, 0)), words!("New rule"));
    let edit = Part::new(Widget::Button, EDIT, tool(scale, plan.tools, 1));
    ui.add(edit.when(off, OFF), words!("Change"));
    let remove = Part::new(Widget::Button, DROP, tool(scale, plan.tools, 2));
    ui.add(remove.when(off, OFF), words!("Remove"));
    if ui.open(Part::new(Widget::List, LIST, plan.view).with(OWN), words!("Rules")) {
        let old = ui.narrow(plan.view, true);
        let count = guard::rule_count(state);
        let mut row = 0;
        while row < count && !ui.is_done() {
            let mut text = Sentence::new();
            if ui.reads()
                && let Some((_, draft)) = guard::rule_at(state, row)
            {
                guard::say_rule(&draft, &mut text);
            }
            let place = row_place(scale, plan.view, scroll, row, ROW);
            let part = Part::new(Widget::Row, ROWS + row, place).with(OWN);
            ui.add(part.when(row == chosen, CHOSEN), text.bytes());
            row += 1;
        }
        ui.widen(old, true);
        ui.close();
    }
    if ui.reads() {
        let mut text = Sentence::new();
        foot_words(state, &mut text);
        ui.add(Part::new(Widget::Note, WHOLE, plan.foot).with(OWN), text.bytes());
    }
}

/// Under the list: the whole selected rule, which may not fit in its row.
fn foot_words(state: &Desktop, out: &mut Sentence) {
    if let Some(draft) = guard::rule_with(state, state.apps.security.chosen) {
        guard::say_rule(&draft, out);
    } else if guard::rule_count(state) == 0 {
        out.add(b"There are no rules, so what you chose in Overview decides.");
    } else {
        out.add(b"A rule that blocks always wins against one that allows.");
    }
}

const FORM_NAMES: [Words; 9] = [
    words!("What it does"),
    words!("Connections"),
    words!("Program"),
    words!("Kind"),
    words!("Ports"),
    words!("Other computers"),
    words!("Addresses"),
    words!("On networks that are"),
    words!("How long"),
];

const ACTIONS: [Words; 2] = [words!("Block"), words!("Allow")];
const WAYS: [Words; 2] = [words!("Going out"), words!("Coming in")];

fn form_parts(state: &Desktop, plan: &Plan, scroll: i32, ui: &mut Ui) {
    let scale = state.scale();
    let me = &state.apps.security;
    let draft = &me.draft;
    let old = ui.narrow(plan.view, true);
    let place = |number: i32| form_row(scale, plan.view, scroll, number)[1];
    pair(BLOCK, place(0), draft.allow, ACTIONS, ui);
    pair(GOES_OUT, place(1), 1 - draft.out, WAYS, ui);
    let program = if draft.program == 0 { 0 } else { place_of(draft.program) + 1 };
    choice(PROGRAM, place(2), program, FORM_NAMES[2], ui);
    choice(PROTOCOL, place(3), draft.protocol, FORM_NAMES[3], ui);
    let ports = Part::new(Widget::Field, PORTS, place(4)).with(OWN);
    ui.add_with(ports.when(!me.has_ports(), OFF), FORM_NAMES[4].bytes(), me.ports.bytes());
    choice(PLACE, place(5), draft.place, FORM_NAMES[5], ui);
    let part = Part::new(Widget::Field, ADDRESS, place(6)).with(OWN);
    ui.add_with(part.when(draft.place != 2, OFF), FORM_NAMES[6].bytes(), me.place.bytes());
    choice(NETWORKS, place(7), draft.networks, FORM_NAMES[7], ui);
    choice(LASTS, place(8), me.lasts, FORM_NAMES[8], ui);
    ui.widen(old, true);
    if ui.reads() && !me.problem.is_empty() {
        ui.add(Part::new(Widget::Note, PROBLEM, plan.foot).with(OWN), me.problem.bytes());
    }
    let save = Part::new(Widget::Button, SAVE, foot_button(scale, plan.foot, 1));
    ui.add(save.with(MAIN), words!("Save"));
    let cancel = Part::new(Widget::Button, CANCEL, foot_button(scale, plan.foot, 0));
    ui.add(cancel, words!("Cancel"));
}

fn log_parts(state: &Desktop, plan: &Plan, scroll: i32, ui: &mut Ui) {
    let scale = state.scale();
    let me = &state.apps.security;
    let out = me.log_in == 0;
    pair(LOG_OUT, log_choice(scale, plan), me.log_in, WAYS, ui);
    if ui.open(Part::new(Widget::List, LIST, plan.view).with(OWN), words!("Blocked")) {
        let old = ui.narrow(plan.view, true);
        let count = log_count(state);
        let mut row = 0;
        while row < count && !ui.is_done() {
            let (mut text, mut why) = (Sentence::new(), Sentence::new());
            if ui.reads()
                && let Some((line, minutes)) = guard::log_line(state, out, row)
            {
                guard::say_line(&line, out, &mut text);
                why.add(guard::why(line.reason as u32).bytes());
                why.add(b", at ");
                let mut when = Text::new();
                guard::say_when(state, minutes, &mut when);
                why.add(when.bytes());
            }
            let place = row_place(scale, plan.view, scroll, row, LOG_ROW);
            let part = Part::new(Widget::Row, ROWS + row, place).with(OWN);
            ui.add_with(part, text.bytes(), why.bytes());
            row += 1;
        }
        ui.widen(old, true);
        ui.close();
    }
}

fn log_choice(scale: Scale, plan: &Plan) -> Rect {
    Rect { w: scale.px(240), ..tool(scale, plan.tools, 0) }
}

const TRY_NAMES: [Words; 5] = [
    words!("Program"),
    words!("Connection"),
    words!("Kind"),
    words!("Other computer"),
    words!("Port"),
];
const TRY_WAYS: [Words; 2] = [words!("It connects"), words!("It is connected to")];

const TRY_ABOUT: Words = words!(
    "Check asks the firewall and changes nothing. Practise acts as if it happened now: the question comes up, and what is blocked is in the log."
);

/// What came of the last try.
fn result_words(state: &Desktop, about: &mut Sentence) -> Words {
    let me = &state.apps.security;
    about.add(guard::why(me.outcome.reason).bytes());
    about.push(b'.');
    let checked = me.tried == CHECK;
    match me.outcome.answer {
        YES if checked => words!("This would be allowed"),
        YES => words!("Allowed"),
        ASKS if checked => words!("You would be asked first"),
        ASKS => words!("You were asked first"),
        _ if checked => words!("This would be blocked"),
        _ => words!("Blocked"),
    }
}

/// The two buttons, and below them the place for the result.
fn try_places(scale: Scale, view: Rect, scroll: i32) -> [Rect; 3] {
    let row = form_row(scale, view, scroll, 5)[1];
    let w = scale.px(112);
    let first = Rect { w, ..row };
    let pad = scale.px(PAD);
    let y = row.bottom() + scale.px(16);
    let result = Rect::new(view.x + pad, y, view.w - 2 * pad, scale.px(tile::HIGH));
    [first, first.moved(w + scale.px(8), 0), result]
}

fn try_parts(state: &Desktop, view: Rect, scroll: i32, ui: &mut Ui) {
    let old = ui.narrow(view, true);
    let scale = state.scale();
    let me = &state.apps.security;
    let place = |number: i32| form_row(scale, view, scroll, number)[1];
    choice(T_PROGRAM, place(0), me.program, TRY_NAMES[0], ui);
    pair(T_OUT, place(1), 1 - me.out, TRY_WAYS, ui);
    choice(T_PROTOCOL, place(2), me.protocol - 1, TRY_NAMES[2], ui);
    let to = Part::new(Widget::Field, T_ADDRESS, place(3)).with(OWN);
    ui.add_with(to, TRY_NAMES[3].bytes(), me.to.bytes());
    let port = Part::new(Widget::Field, T_PORT, place(4)).with(OWN);
    ui.add_with(port.when(me.protocol == 3, OFF), TRY_NAMES[4].bytes(), me.port.bytes());
    let [check, practise, result] = try_places(scale, view, scroll);
    ui.add(Part::new(Widget::Button, CHECK, check).with(MAIN), words!("Check"));
    ui.add(Part::new(Widget::Button, PRACTISE, practise), words!("Practise"));
    if ui.reads() {
        let part = Part::new(Widget::Note, RESULT, result).with(OWN);
        if !me.problem.is_empty() {
            ui.add(part, me.problem.bytes());
        } else if me.tried != 0 {
            let mut about = Sentence::new();
            let name = result_words(state, &mut about);
            ui.add_with(part, name.bytes(), about.bytes());
        }
        let about = result.moved(0, result.h + scale.px(12));
        ui.add(Part::new(Widget::Note, ABOUT, about).with(OWN), TRY_ABOUT);
    }
    ui.widen(old, true);
}

// ---- Drawing ----

pub fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let plan = plan(state, body);
    let me = &state.apps.security;
    draw_banner(state, plan.banner, p);
    p.fill(Rect { y: plan.tabs.bottom() - 1, h: 1, ..plan.tabs }, 0, p.colour(Role::Outline));
    let scroll = state.window(slot).scroll;
    if me.tab == LOG {
        draw_pair(p, log_choice(p.scale, &plan), me.log_in, WAYS);
    }
    let old = p.narrow(plan.view);
    match me.tab {
        OVERVIEW => draw_overview(state, plan.view, scroll, p),
        RULES if me.editing != 0 => draw_form(state, slot, plan.view, scroll, p),
        RULES => draw_rules(state, slot, plan.view, scroll, p),
        LOG => draw_log(state, plan.view, scroll, p),
        _ => draw_try(state, slot, plan.view, scroll, p),
    }
    p.widen(old);
    if plan.foot.h > 0 {
        p.fill(Rect { h: 1, ..plan.foot }, 0, p.colour(Role::Outline));
        draw_foot(state, plan.foot, p);
    }
}

fn draw_banner(state: &Desktop, area: Rect, p: &mut Painter) {
    let pad = p.px(PAD);
    p.fill(area, 0, p.colour(Role::Card));
    p.fill(Rect { w: p.px(4), ..area }, 0, p.look.accent());
    let size = p.px(24);
    let mark = Rect::new(area.x + pad, area.y + (area.h - size) / 2, size, size);
    p.icon(Icon::About, mark, WEIGHT, p.look.accent());
    let x = mark.right() + p.px(12);
    let line = Rect::new(x, area.y + p.px(10), area.right() - pad - x, p.px(22));
    let [first, second] = banner_words(state);
    p.text(Face::Strong, line, Align::Left, first, p.colour(Role::Text));
    let line = Rect { y: line.bottom(), h: p.px(18), ..line };
    p.text(Face::Caption, line, Align::Left, second, p.colour(Role::Quiet));
}

/// The box around two choices, and the choices.
fn draw_pair(p: &mut Painter, area: Rect, now: u32, names: [Words; 2]) {
    p.fill(area, p.px(5), p.colour(Role::Control));
    let mut i = 0;
    while i < 2 {
        let place = half(area, i as i32);
        let on = now == i;
        if on {
            p.fill(place, p.px(5), p.look.accent());
        } else {
            p.hover(place, p.px(5), false);
        }
        let ink = if on { p.look.on_accent() } else { p.colour(Role::Text) };
        p.text(Face::Body, place, Align::Middle, names[i as usize], ink);
        i += 1;
    }
    p.outline(area, p.px(5), 1.0, p.colour(Role::Outline));
}

fn draw_overview(state: &Desktop, view: Rect, scroll: i32, p: &mut Painter) {
    let mut number = 0;
    while number < 5 {
        let card = card(p.scale, view, scroll, number);
        let mut about = Sentence::new();
        let name = overview_words(state, number, &mut about);
        tile::back(p, card);
        let room = match number {
            0 => 110,
            1 | 2 => 206,
            _ => 16,
        };
        tile::label(p, card, card.right() - p.px(room), name.bytes(), about.bytes());
        number += 1;
    }
}

fn draw_names(p: &mut Painter, view: Rect, scroll: i32, names: &[Words]) {
    let mut i = 0;
    while i < names.len() {
        let [name, _] = form_row(p.scale, view, scroll, i as i32);
        p.text(Face::Body, name, Align::Left, names[i], p.colour(Role::Text));
        i += 1;
    }
}

/// A box to type in. `hint` stands in it while it is empty or has no use.
fn draw_field(state: &Desktop, slot: u32, id: u32, area: Rect, hint: Words, p: &mut Painter) {
    let me = &state.apps.security;
    let (field, used) = match id {
        PORTS => (&me.ports, me.has_ports()),
        ADDRESS => (&me.place, me.draft.place == 2),
        T_ADDRESS => (&me.to, true),
        _ => (&me.port, me.protocol != 3),
    };
    let typing = used && state.active == slot && state.window(slot).focus == id;
    let strength = if used { 100 } else { 60 };
    if typing {
        field.draw(p, &state.metrics, area, state.caret_on());
    } else {
        p.fill(area, p.px(5), fade(p.colour(Role::Control), strength));
        p.outline(area, p.px(5), 1.0, p.colour(Role::Outline));
    }
    let inside = Rect { x: area.x + p.px(8), w: area.w - p.px(16), ..area };
    if !used || field.bytes().is_empty() {
        p.text(Face::Body, inside, Align::Left, hint, p.colour(Role::Quiet));
    } else if !typing {
        p.text(Face::Body, inside, Align::Left, field.bytes(), p.colour(Role::Text));
    }
}

fn draw_form(state: &Desktop, slot: u32, view: Rect, scroll: i32, p: &mut Painter) {
    let me = &state.apps.security;
    draw_names(p, view, scroll, &FORM_NAMES);
    let scale = p.scale;
    let place = |number: i32| form_row(scale, view, scroll, number)[1];
    draw_pair(p, place(0), me.draft.allow, ACTIONS);
    draw_pair(p, place(1), 1 - me.draft.out, WAYS);
    let hint = if me.has_ports() { words!("All") } else { words!("Only TCP and UDP have them") };
    draw_field(state, slot, PORTS, place(4), hint, p);
    let some = me.draft.place == 2;
    let hint = if some { words!("Such as 203.0.113.0/24") } else { words!("All of them") };
    draw_field(state, slot, ADDRESS, place(6), hint, p);
}

fn draw_rules(state: &Desktop, slot: u32, view: Rect, scroll: i32, p: &mut Painter) {
    let chosen = chosen_place(state);
    let mut row = (scroll / p.px(ROW)) as u32;
    while let Some((_, draft)) = guard::rule_at(state, row) {
        let place = row_place(p.scale, view, scroll, row, ROW);
        if place.y >= view.bottom() {
            return;
        }
        let back = Rect { x: place.x + p.px(8), w: place.w - p.px(24), ..place }.inset(1);
        p.row(back, row == chosen, state.active == slot);
        let allow = draft.allow != 0;
        let size = p.px(16);
        let mark = Rect::new(back.x + p.px(8), place.y + (place.h - size) / 2, size, size);
        let icon = if allow { Icon::Right } else { Icon::Stop };
        p.icon(icon, mark, WEIGHT, p.colour(Role::Quiet));
        let word = Rect { x: mark.right() + p.px(10), w: p.px(52), ..place };
        p.text(Face::Strong, word, Align::Left, ACTIONS[allow as usize], p.colour(Role::Text));
        let mut text = Sentence::new();
        guard::say_rule(&draft, &mut text);
        let rest = Rect { x: word.right(), w: back.right() - p.px(8) - word.right(), ..place };
        p.text(Face::Body, rest, Align::Left, text.bytes(), p.colour(Role::Text));
        row += 1;
    }
}

fn draw_log(state: &Desktop, view: Rect, scroll: i32, p: &mut Painter) {
    let out = state.apps.security.log_in == 0;
    let mut row = (scroll / p.px(LOG_ROW)) as u32;
    let pad = p.px(PAD);
    let quiet = p.colour(Role::Quiet);
    while let Some((line, minutes)) = guard::log_line(state, out, row) {
        let place = row_place(p.scale, view, scroll, row, LOG_ROW);
        if place.y >= view.bottom() {
            return;
        }
        row += 1;
        let inside = Rect { x: place.x + pad, w: place.w - pad - p.px(20), ..place };
        let mut when = Text::new();
        guard::say_when(state, minutes, &mut when);
        p.text(Face::Body, inside, Align::Right, when.bytes(), quiet);
        let mut text = Sentence::new();
        guard::say_line(&line, out, &mut text);
        let w = inside.w - p.px(80);
        let first = Rect { y: place.y + p.px(5), w, h: p.px(22), ..inside };
        p.text(Face::Body, first, Align::Left, text.bytes(), p.colour(Role::Text));
        let second = Rect { y: first.bottom(), h: p.px(18), ..first };
        p.text(Face::Caption, second, Align::Left, guard::why(line.reason as u32), quiet);
        p.fill(Rect { y: place.bottom() - 1, h: 1, ..inside }, 0, p.colour(Role::Outline));
    }
    if row == 0 {
        let place = Rect { y: view.y + p.px(16), h: p.px(30), ..view };
        p.text(Face::Body, place, Align::Middle, words!("Nothing was blocked"), quiet);
    }
}

fn draw_try(state: &Desktop, slot: u32, view: Rect, scroll: i32, p: &mut Painter) {
    let me = &state.apps.security;
    draw_names(p, view, scroll, &TRY_NAMES);
    let scale = p.scale;
    let place = |number: i32| form_row(scale, view, scroll, number)[1];
    draw_pair(p, place(1), 1 - me.out, TRY_WAYS);
    draw_field(state, slot, T_ADDRESS, place(3), words!("Such as 203.0.113.80"), p);
    let has_port = me.protocol != 3;
    let hint = if has_port { words!("Such as 443") } else { words!("A ping has none") };
    draw_field(state, slot, T_PORT, place(4), hint, p);
    let [_, _, result] = try_places(p.scale, view, scroll);
    let mut below = result;
    if !me.problem.is_empty() {
        let line = Rect { h: p.px(32), ..result };
        p.text(Face::Body, line, Align::Left, me.problem.bytes(), p.colour(Role::Text));
        below = result.moved(0, p.px(44));
    } else if me.tried != 0 {
        let mut about = Sentence::new();
        let name = result_words(state, &mut about);
        tile::back(p, result);
        let size = p.px(24);
        let mark = Rect::new(result.x + p.px(16), result.y + (result.h - size) / 2, size, size);
        let icon = match me.outcome.answer {
            YES => Icon::Right,
            ASKS => Icon::Bell,
            _ => Icon::Stop,
        };
        p.icon(icon, mark, WEIGHT, p.colour(Role::Text));
        let words = Rect { x: mark.right(), w: result.right() - mark.right(), ..result };
        tile::label(p, words, words.right() - p.px(16), name.bytes(), about.bytes());
        below = result.moved(0, result.h + p.px(12));
    }
    let first = Rect { h: p.px(18), ..below };
    tile::wrapped(p, Face::Caption, first, 3, TRY_ABOUT.bytes(), p.colour(Role::Quiet));
}

fn draw_foot(state: &Desktop, foot: Rect, p: &mut Painter) {
    let me = &state.apps.security;
    let pad = p.px(PAD);
    let line = Rect { x: foot.x + pad, w: foot.w - 2 * pad, ..foot };
    if me.editing == 0 {
        let mut text = Sentence::new();
        foot_words(state, &mut text);
        let first = Rect { y: foot.y + p.px(5), h: p.px(18), ..line };
        tile::wrapped(p, Face::Caption, first, 2, text.bytes(), p.colour(Role::Quiet));
        return;
    }
    let first = Rect { y: foot.y + p.px(10), h: p.px(18), w: line.w - p.px(212), ..line };
    let (text, role) = if me.problem.is_empty() {
        (words!("A rule that blocks always wins against one that allows.").bytes(), Role::Quiet)
    } else {
        (me.problem.bytes(), Role::Text)
    };
    tile::wrapped(p, Face::Caption, first, 2, text, p.colour(role));
}
