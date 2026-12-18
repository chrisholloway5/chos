//! Users and Permissions: the accounts, the groups they are in, and who may use a file. The
//! page about files is in `users/access.rs`. What the buttons do goes through the same
//! commands as in the Terminal, see [`orders::act`].

use chos_shell::accounts::{ADMINS, Accounts, GROUPS, USERS};
use chos_shell::files::{ADMIN, Id};
use chos_shell::text::Text;

use crate::apps::{Act, App, Apps, Group, Input, ME, Program, part_at};
use crate::ask::Ask;
use crate::clipboard::Clipboard;
use crate::control::{CHOSEN, Label, OFF, ON, OWN, PASS, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::field::Field;
use crate::font::Face;
use crate::form::{self, Boxes};
use crate::geom::{Rect, Scale, max};
use crate::icon::Icon;
use crate::orders::{self, add_word};
use crate::picker::Picker;
use crate::place::Action;
use crate::state::{NONE, State as Desktop};
use crate::table::{self, Cell, Column, Table};
use crate::theme::Role;
use crate::tile;
use crate::words;
use crate::words::Words;

mod access;

#[repr(C)]
pub struct State {
    /// The open page.
    tab: u32,
    /// The chosen account and group, by the numbers that no other one ever gets.
    user: u32,
    group: u32,
    ask: Ask,
    /// 1 while a file is being chosen.
    picking: u32,
    /// The file or folder on the last page.
    file: Id,
    /// The name of a new account or group.
    name: Field,
    /// Where the file is, or where someone wants to go.
    path: Field,
    picker: Picker,
}

pub type Memory = State;

pub struct This;

const ACCOUNTS: u32 = 0;
const SETS: u32 = 1;
const FILES: u32 = 2;
const TABS: u32 = 3;

// The parts of the first two pages. The tabs come first.
const NAME: u32 = 10;
const ADD: u32 = 11;
const DELETE: u32 = 12;
const RIGHTS: u32 = 13;
const ABOUT: u32 = 14;
/// One check box for each account.
const MEMBERS: u32 = 40;

// The questions.
const ACCOUNT: u32 = 1;
const SET: u32 = 2;

/// What everyone should know before they count on accounts.
const STORY: Words = words!(
    "An account keeps its files apart, and services can run as it. There are no passwords and \
     no signing in yet: whoever uses this PC is the account me."
);

const fn tab_name(tab: u32) -> Words {
    match tab {
        ACCOUNTS => words!("Accounts"),
        SETS => words!("Groups"),
        _ => words!("Files"),
    }
}

impl Program for This {
    const APP: App = App::Users;
    const NAME: Words = words!("Users and Permissions");
    const WORDS: Words = words!("accounts groups owner chmod chown password administrator");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::People;
    const SIZE: [i32; 2] = [720, 560];
    const SMALLEST: [i32; 2] = [560, 440];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = table::LIST;

    fn start(state: &mut Desktop, _slot: u32) {
        let home = state.apps.home;
        let me = &mut state.apps.users;
        me.tab = ACCOUNTS;
        me.user = ME.user;
        me.group = ADMINS;
        me.picking = 0;
        me.ask.close();
        me.name.set(b"");
        access::show(state, home);
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        let scale = state.scale();
        let me = &state.apps.users;
        if me.ask.is_open() {
            let mut title = Text::new();
            let text = question(state, &mut title);
            let answers = answers(me.ask.about);
            return me.ask.parts(scale, body, title.bytes(), text.bytes(), answers, ui);
        }
        if me.picking != 0 {
            let scroll = state.window(slot).scroll;
            return me.picker.parts(scale, body, &state.apps.files, scroll, ui);
        }
        controls(state, body, ui);
        let plan = plan(scale, body, me.tab);
        match me.tab {
            ACCOUNTS => {
                let part = Part::new(Widget::Note, ABOUT, plan.about).with(OWN);
                ui.add(part, STORY);
                table::parts::<People>(state, slot, plan.table, ui);
            }
            SETS => table::parts::<Sets>(state, slot, plan.table, ui),
            _ => table::parts::<access::List>(state, slot, plan.table, ui),
        }
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        press(state, slot, id);
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        if id >= MEMBERS && id < MEMBERS + USERS as u32 {
            return join(state, (id - MEMBERS) as usize, value != 0);
        }
        access::set(state, id, value);
    }

    fn options(state: &Desktop, _slot: u32, id: u32) -> u32 {
        access::options(state, id)
    }

    fn option(state: &Desktop, _slot: u32, id: u32, number: u32, out: &mut Label) {
        access::option(state, id, number, out);
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        let scale = state.scale();
        let me = &state.apps.users;
        if me.picking != 0 {
            return me.picker.view(scale, body);
        }
        table::list(scale, plan(scale, body, me.tab).table)
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        let me = &state.apps.users;
        match me.tab {
            _ if me.picking != 0 => me.picker.height(state.scale()),
            ACCOUNTS => table::height::<People>(state),
            SETS => table::height::<Sets>(state),
            _ => table::height::<access::List>(state),
        }
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        matches!(part_at(state, slot, x, y).widget, Widget::Field)
    }

    fn menu(state: &Desktop, _slot: u32) -> &'static [Action] {
        let me = &state.apps.users;
        if me.picking != 0 || me.tab == FILES { &[] } else { &[Action::Delete] }
    }

    fn can(state: &Desktop, _slot: u32, action: Action) -> bool {
        matches!(action, Action::Delete) && can_delete(state)
    }

    fn perform(state: &mut Desktop, slot: u32, _action: Action) {
        press(state, slot, DELETE);
    }

    fn is_asking(state: &Desktop, _slot: u32) -> bool {
        state.apps.users.ask.is_open()
    }

    /// Nothing would be lost, so shutting down need not wait for the answer.
    fn delays(_state: &Desktop, _slot: u32) -> bool {
        false
    }

    fn refresh(state: &mut Desktop, _slot: u32) {
        access::refresh(state);
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.users;
        if me.tab >= TABS || me.picking > 1 || me.ask.about > SET {
            return Err("Users and Permissions has an unknown choice");
        }
        me.name.check()?;
        me.path.check()?;
        if me.picking != 0 { me.picker.check() } else { Ok(()) }
    }
}

impl Boxes for This {
    fn get(apps: &mut Apps, id: u32) -> Option<(&mut Field, &mut Clipboard)> {
        match id {
            NAME => Some((&mut apps.users.name, &mut apps.clipboard)),
            access::PATH => Some((&mut apps.users.path, &mut apps.clipboard)),
            _ => None,
        }
    }
}

// ---- The lists ----

fn accounts(state: &Desktop) -> &Accounts {
    &state.apps.files.accounts
}

/// True if the one who sits here may change accounts and groups.
fn may_manage(state: &Desktop) -> bool {
    accounts(state).is_admin(ME.user)
}

/// The place in [`Accounts::users`] of an account, counting only those that exist.
fn user_at(state: &Desktop, number: u32) -> Option<usize> {
    let (mut left, mut i) = (number, 0);
    while i < USERS {
        if accounts(state).has_user(i) {
            if left == 0 {
                return Some(i);
            }
            left -= 1;
        }
        i += 1;
    }
    None
}

/// The same for a group.
fn group_at(state: &Desktop, number: u32) -> Option<usize> {
    let (mut left, mut i) = (number, 0);
    while i < GROUPS {
        if accounts(state).has_group(i) {
            if left == 0 {
                return Some(i);
            }
            left -= 1;
        }
        i += 1;
    }
    None
}

fn user_count(state: &Desktop) -> u32 {
    let (mut count, mut i) = (0, 0);
    while i < USERS {
        count += accounts(state).has_user(i) as u32;
        i += 1;
    }
    count
}

fn group_count(state: &Desktop) -> u32 {
    let (mut count, mut i) = (0, 0);
    while i < GROUPS {
        count += accounts(state).has_group(i) as u32;
        i += 1;
    }
    count
}

/// The row of the account with this number, or [`NONE`].
fn user_row(state: &Desktop, number: u32) -> u32 {
    let mut row = 0;
    while let Some(i) = user_at(state, row) {
        if accounts(state).users[i].number == number {
            return row;
        }
        row += 1;
    }
    NONE
}

/// The same for a group.
fn group_row(state: &Desktop, number: u32) -> u32 {
    let mut row = 0;
    while let Some(i) = group_at(state, row) {
        if accounts(state).groups[i].number == number {
            return row;
        }
        row += 1;
    }
    NONE
}

fn choose_user(state: &mut Desktop, row: u32) {
    if let Some(i) = user_at(state, row) {
        state.apps.users.user = accounts(state).users[i].number;
    }
}

struct People;

impl Table for People {
    const NAME: Words = words!("Accounts");
    const COLUMNS: u32 = 3;
    const MARKS: bool = false;

    fn column(number: u32) -> Column {
        match number {
            0 => Column::new(words!("Name"), 150),
            1 => Column::new(words!("Kind"), 180),
            _ => Column::new(words!("Groups"), 0),
        }
    }

    fn count(state: &Desktop) -> u32 {
        user_count(state)
    }

    fn chosen(state: &Desktop) -> u32 {
        user_row(state, state.apps.users.user)
    }

    fn choose(state: &mut Desktop, row: u32) {
        choose_user(state, row);
    }

    fn cell(state: &Desktop, row: u32, column: u32, out: &mut Cell) {
        let Some(i) = user_at(state, row) else { return };
        let accounts = accounts(state);
        let user = &accounts.users[i];
        match column {
            0 => out.add(user.name.bytes()),
            1 if user.number == ADMIN => out.add(b"chos itself"),
            1 => {
                let admin = accounts.is_admin(user.number);
                out.add(if admin { b"Administrator".as_slice() } else { b"Ordinary account" });
                if user.number == ME.user {
                    out.add(b", you");
                }
            }
            _ => {
                let mut group = 0;
                while group < GROUPS {
                    if accounts.has_group(group) && accounts.is_in(i, group) {
                        if !out.is_empty() {
                            out.add(b", ");
                        }
                        out.add(accounts.groups[group].name.bytes());
                    }
                    group += 1;
                }
            }
        }
    }

    fn empty(_state: &Desktop) -> Words {
        words!("There are no accounts.")
    }
}

struct Sets;

impl Table for Sets {
    const NAME: Words = words!("Groups");
    const COLUMNS: u32 = 2;
    const MARKS: bool = false;

    fn column(number: u32) -> Column {
        match number {
            0 => Column::new(words!("Name"), 150),
            _ => Column::new(words!("Who is in it"), 0),
        }
    }

    fn count(state: &Desktop) -> u32 {
        group_count(state)
    }

    fn chosen(state: &Desktop) -> u32 {
        group_row(state, state.apps.users.group)
    }

    fn choose(state: &mut Desktop, row: u32) {
        if let Some(i) = group_at(state, row) {
            state.apps.users.group = accounts(state).groups[i].number;
        }
    }

    fn cell(state: &Desktop, row: u32, column: u32, out: &mut Cell) {
        let Some(group) = group_at(state, row) else { return };
        let accounts = accounts(state);
        if column == 0 {
            return out.add(accounts.groups[group].name.bytes());
        }
        let mut i = 0;
        while i < USERS {
            if accounts.has_user(i) && accounts.is_in(i, group) {
                if !out.is_empty() {
                    out.add(b", ");
                }
                out.add(accounts.users[i].name.bytes());
            }
            i += 1;
        }
        if out.is_empty() {
            out.add(b"Nobody");
        }
    }

    fn empty(_state: &Desktop) -> Words {
        words!("There are no groups.")
    }
}

/// The name of the chosen account or group. Empty if it is gone.
fn chosen_name(state: &Desktop) -> Text<32> {
    let mut name = Text::new();
    let accounts = accounts(state);
    if state.apps.users.tab == SETS {
        if let Some(i) = accounts.group_row(state.apps.users.group) {
            name.set(accounts.groups[i].name.bytes());
        }
    } else if let Some(i) = accounts.user_row(state.apps.users.user) {
        name.set(accounts.users[i].name.bytes());
    }
    name
}

/// The command says why something has to stay, so this only looks whether there is anything.
fn can_delete(state: &Desktop) -> bool {
    !chosen_name(state).is_empty()
}

// ---- What the buttons do ----

/// Runs a command with a name at the end.
fn act(state: &mut Desktop, command: Words, name: &[u8]) -> bool {
    let mut line = Text::<400>::new();
    line.add(command.bytes());
    add_word(name, &mut line);
    orders::act(state, line.bytes())
}

fn press(state: &mut Desktop, slot: u32, id: u32) {
    let about = state.apps.users.ask.about;
    if state.apps.users.ask.is_open() {
        let answer = state.apps.users.ask.answer(id, answers(about).len() as u32);
        return answered(state, answer);
    }
    if state.apps.users.picking != 0 {
        return access::pick_press(state, slot, id);
    }
    match id {
        1..=TABS => {
            let me = &mut state.apps.users;
            if me.tab != id - 1 {
                me.tab = id - 1;
                me.name.set(b"");
                state.window_mut(slot).scroll = 0;
            }
        }
        ADD => add(state, slot),
        DELETE if can_delete(state) => {
            let sets = state.apps.users.tab == SETS;
            state.apps.users.ask.open(if sets { SET } else { ACCOUNT });
        }
        RIGHTS => {
            let name = chosen_name(state);
            let admin = accounts(state).is_admin(state.apps.users.user);
            let mut line = Text::<100>::new();
            line.add(if admin { b"gpasswd -d " } else { b"gpasswd -a " });
            line.add(name.bytes());
            line.add(b" admins");
            orders::act(state, line.bytes());
        }
        _ => access::press(state, slot, id),
    }
}

/// Makes an account or a group with the name in the box.
fn add(state: &mut Desktop, slot: u32) {
    let mut name = Text::<64>::new();
    name.add(state.apps.users.name.bytes());
    if name.is_empty() {
        state.notice(words!("Type a name first.").bytes());
        state.window_mut(slot).focus = NAME;
        return;
    }
    let sets = state.apps.users.tab == SETS;
    let command = if sets { words!("groupadd") } else { words!("useradd") };
    if !act(state, command, name.bytes()) {
        return;
    }
    state.apps.users.name.set(b"");
    let accounts = accounts(state);
    if sets {
        if let Some(i) = accounts.group(name.bytes()) {
            state.apps.users.group = accounts.groups[i].number;
        }
        let row = Sets::chosen(state);
        table::show(state, slot, row);
    } else {
        if let Some(i) = accounts.user(name.bytes()) {
            state.apps.users.user = accounts.users[i].number;
        }
        let row = People::chosen(state);
        table::show(state, slot, row);
    }
}

/// Puts an account in the chosen group, or takes it out.
fn join(state: &mut Desktop, row: usize, on: bool) {
    let group = chosen_name(state);
    let mut line = Text::<100>::new();
    line.add(if on { b"gpasswd -a " } else { b"gpasswd -d " });
    line.add(accounts(state).users[row].name.bytes());
    line.push(b' ');
    line.add(group.bytes());
    orders::act(state, line.bytes());
}

const fn answers(about: u32) -> &'static [Words] {
    if about == ACCOUNT {
        &[words!("Keep files"), words!("Delete files"), words!("Cancel")]
    } else {
        &[words!("Delete"), words!("Cancel")]
    }
}

fn question(state: &Desktop, title: &mut Text<96>) -> Words {
    let account = state.apps.users.ask.about == ACCOUNT;
    title.add(if account { b"Delete the account ".as_slice() } else { b"Delete the group " });
    title.add(chosen_name(state).bytes());
    title.push(b'?');
    if account {
        words!("Its home folder can stay here, or go too.")
    } else {
        words!("The accounts and files that are in it stay.")
    }
}

fn answered(state: &mut Desktop, answer: u32) {
    if answer == NONE {
        return;
    }
    let account = state.apps.users.ask.about == ACCOUNT;
    state.apps.users.ask.close();
    let name = chosen_name(state);
    match answer {
        0 if account => act(state, words!("userdel"), name.bytes()),
        1 if account => act(state, words!("userdel -r"), name.bytes()),
        0 => act(state, words!("groupdel"), name.bytes()),
        _ => return,
    };
    // If it is gone, there is always something else to choose.
    if chosen_name(state).is_empty() {
        state.apps.users.user = ME.user;
        state.apps.users.group = ADMINS;
    }
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let is_key = matches!(input.act, Act::Key);
    let me = &mut state.apps.users;
    if me.ask.is_open() {
        if is_key {
            let count = answers(me.ask.about).len() as u32;
            let answer = me.ask.key(input.code, count);
            answered(state, answer);
        }
        return;
    }
    if me.picking != 0 {
        return access::pick_event(state, slot, input);
    }
    if form::event::<This>(state, slot, input) {
        return;
    }
    let focus = state.window(slot).focus;
    if is_key && input.code == key::ENTER && focus == NAME {
        return add(state, slot);
    }
    if is_key && input.code == key::ENTER && focus == access::PATH {
        return access::go(state);
    }
    match state.apps.users.tab {
        FILES => {
            table::event::<access::List>(state, slot, input);
        }
        _ if is_key && input.code == key::DELETE => press(state, slot, DELETE),
        ACCOUNTS => {
            table::event::<People>(state, slot, input);
        }
        _ => {
            table::event::<Sets>(state, slot, input);
        }
    }
}

// ---- Where things are ----

struct Plan {
    /// What has to be said first. On the page about files, all that can be changed.
    about: Rect,
    table: Rect,
    /// The check boxes of a group.
    members: Rect,
    foot: Rect,
}

const MEMBER: i32 = 28;

fn plan(scale: Scale, body: Rect, tab: u32) -> Plan {
    let pad = scale.px(16);
    let top = body.y + scale.px(52);
    let foot = if tab == FILES { 0 } else { scale.px(56) };
    let about = match tab {
        ACCOUNTS => scale.px(48),
        SETS => 0,
        _ => scale.px(access::HEIGHT),
    };
    let members = if tab == SETS { scale.px(4 * MEMBER + 44) } else { 0 };
    let below = body.bottom() - foot;
    let inside = Rect { x: body.x + pad, w: body.w - 2 * pad, ..body };
    Plan {
        about: Rect { y: top, h: about, ..inside },
        table: Rect { y: top + about, h: max(below - members - top - about, 0), ..body },
        members: Rect { y: below - members, h: members, ..inside },
        foot: Rect { y: below, h: foot, ..body },
    }
}

fn tab_place(scale: Scale, body: Rect, tab: u32) -> Rect {
    let w = scale.px(110);
    Rect::new(body.x + scale.px(4) + tab as i32 * w, body.y + scale.px(8), w, scale.px(36))
}

fn member_place(scale: Scale, members: Rect, number: i32) -> Rect {
    let w = members.w / 4;
    let y = members.y + scale.px(36) + number / 4 * scale.px(MEMBER);
    Rect::new(members.x + number % 4 * w, y, w - scale.px(6), scale.px(MEMBER))
}

/// The places at the bottom: the box for a name, and from there the buttons.
fn foot_place(scale: Scale, foot: Rect, id: u32) -> Rect {
    let (pad, h) = (scale.px(16), scale.px(32));
    let y = foot.y + (foot.h - h) / 2;
    let (left, right) = (foot.x + pad, foot.right() - pad);
    match id {
        NAME => Rect::new(left, y, scale.px(170), h),
        ADD => Rect::new(left + scale.px(176), y, scale.px(70), h),
        DELETE => Rect::new(right - scale.px(86), y, scale.px(86), h),
        _ => Rect::new(right - scale.px(86 + 6 + 150), y, scale.px(150), h),
    }
}

// ---- Drawing ----

/// Everything but the lists, the same for drawing and for using.
fn controls(state: &Desktop, body: Rect, ui: &mut Ui) {
    let scale = state.scale();
    let me = &state.apps.users;
    let mut i = 0;
    while i < TABS {
        let part = Part::new(Widget::Tab, i + 1, tab_place(scale, body, i));
        // The Tab key stops at the open one, and the arrow keys change it.
        ui.add(part.when(me.tab == i, CHOSEN).when(me.tab != i, PASS), tab_name(i));
        i += 1;
    }
    let plan = plan(scale, body, me.tab);
    if me.tab == FILES {
        return access::controls(state, plan.about, ui);
    }
    let able = may_manage(state);
    if me.tab == SETS {
        members(state, plan.members, able, ui);
    }
    let at = |id: u32| foot_place(scale, plan.foot, id);
    let part = Part::new(Widget::Field, NAME, at(NAME)).with(OWN);
    let name = if me.tab == SETS { words!("New group") } else { words!("New account") };
    ui.add_with(part, name.bytes(), me.name.bytes());
    ui.add(Part::new(Widget::Button, ADD, at(ADD)).when(!able, OFF), words!("Add"));
    if me.tab == ACCOUNTS {
        let admin = accounts(state).is_admin(me.user);
        let name = if admin { words!("Make ordinary") } else { words!("Make administrator") };
        let off = !able || me.user == ADMIN;
        ui.add(Part::new(Widget::Button, RIGHTS, at(RIGHTS)).when(off, OFF), name);
    }
    let off = !able || !can_delete(state);
    ui.add(Part::new(Widget::Button, DELETE, at(DELETE)).when(off, OFF), words!("Delete"));
}

/// The accounts, with a tick if they are in the chosen group.
fn members(state: &Desktop, area: Rect, able: bool, ui: &mut Ui) {
    let accounts = accounts(state);
    let Some(group) = accounts.group_row(state.apps.users.group) else { return };
    let (mut row, mut number) = (0, 0);
    while row < USERS {
        if accounts.has_user(row) {
            // An account is always in the group of its own.
            let own = accounts.users[row].group == accounts.groups[group].number;
            let place = member_place(state.scale(), area, number);
            let part = Part::new(Widget::CheckBox, MEMBERS + row as u32, place)
                .when(accounts.is_in(row, group), ON)
                .when(own || !able, OFF);
            ui.add_with(part, accounts.users[row].name.bytes(), b"in this group");
            number += 1;
        }
        row += 1;
    }
}

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.users;
    let pressed = state.pressed_in(slot);
    let asking = me.ask.is_open();
    if me.picking != 0 {
        let scroll = state.window(slot).scroll;
        let mark = state.active == slot && state.caret_on();
        me.picker.draw(p, &state.metrics, &state.apps.files, body, scroll, mark, pressed);
        return;
    }
    let plan = plan(p.scale, body, me.tab);
    let (text, outline) = (p.colour(Role::Text), p.colour(Role::Outline));
    match me.tab {
        ACCOUNTS => {
            tile::paragraph(p, plan.about, STORY.bytes(), text);
            table::draw::<People>(state, slot, plan.table, p);
        }
        SETS => {
            table::draw::<Sets>(state, slot, plan.table, p);
            p.fill(Rect { x: body.x, w: body.w, h: 1, ..plan.members }, 0, outline);
            let head = Rect { y: plan.members.y + p.px(8), h: p.px(24), ..plan.members };
            let mut line = Text::<96>::new();
            line.add(b"Who is in ");
            line.add(chosen_name(state).bytes());
            if me.group == ADMINS {
                line.add(b", and so may manage services, accounts and tasks");
            }
            p.text(Face::Strong, head, Align::Left, line.bytes(), text);
        }
        _ => {
            access::draw(state, slot, plan.about, p);
            table::draw::<access::List>(state, slot, plan.table, p);
        }
    }
    if me.tab != FILES {
        p.fill(Rect { h: 1, ..plan.foot }, 0, outline);
        let hint = if me.tab == SETS { words!("New group") } else { words!("New account") };
        form::draw(state, slot, NAME, &me.name, foot_place(p.scale, plan.foot, NAME), hint, p);
    }
    controls(state, body, &mut Ui::paint(p, pressed));
    if asking {
        let mut title = Text::new();
        let text = question(state, &mut title);
        let answers = answers(me.ask.about);
        me.ask.draw(p, body, title.bytes(), text.bytes(), answers, pressed);
    }
}
