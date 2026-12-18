//! Patience: the card game with seven piles on the table and four to fill from the ace up.
//!
//! Every deal has a number, and the same number always gives the same cards. The cards are
//! moved by dragging, by two clicks, or with the keyboard. All three use [`State::carry`].

use crate::apps::{Act, App, Group, Input, Program};
use crate::chance::Chance;
use crate::control::{Label, OWN, PASS, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, limit, max, min};
use crate::icon::{Icon, WEIGHT};
use crate::place::{self, Action};
use crate::state::{CTRL, State as Desktop};
use crate::theme::{Role, fade};
use crate::words;
use crate::words::Words;

// A card is its rank from 0 for the ace, plus 13 for each suit: spades, hearts, clubs and
// diamonds. So every other suit is red. This bit says that it lies face up.
const UP: u8 = 64;
const CARDS: usize = 52;

// The piles.
const STOCK: usize = 0;
const WASTE: usize = 1;
/// Four piles that are filled from the ace up.
const HOME: usize = 2;
/// Seven piles on the table.
const TABLE: usize = 6;
const PILES: usize = 13;
/// The stock and the waste have 24 cards at most, and a pile on the table 19.
const DEEP: usize = 24;

/// How many moves can be taken back.
const MOVES: usize = 1024;
/// The highest number of a deal.
const DEALS: u32 = 999_999;
/// Time between two cards that go home by themselves, in milliseconds.
const STEP: u32 = 70;

/// One move, to take it back.
#[derive(Clone, Copy)]
#[repr(C)]
struct Move {
    from: u8,
    to: u8,
    count: u8,
    /// 1 if the card below was turned face up after it.
    turned: u8,
}

/// There is only one window of it, so there is one of these. A game goes on when the window is
/// closed and opened again.
#[repr(C)]
pub struct State {
    piles: [[u8; DEEP]; PILES],
    counts: [u32; PILES],
    /// The number of the deal, or zero before the first one.
    deal: u32,
    /// 1 if three cards are drawn at a time, and not one.
    three: u32,
    moves: [Move; MOVES],
    /// How many moves were made, and how many of them can be taken back. They go round in
    /// `moves`.
    made: u32,
    kept: u32,
    /// Where the keyboard is.
    pile: u32,
    card: u32,
    /// 1 if the cards from `held_card` on in `held_pile` are picked up.
    held: u32,
    held_pile: u32,
    held_card: u32,
    /// 1 while the mouse drags them, and where it holds them.
    dragged: u32,
    grip: [i32; 2],
    press: [i32; 2],
    /// 1 if they were picked up before the mouse went down, so a click puts them back.
    old: u32,
    /// 1 while the rest goes home by itself.
    finishing: u32,
    /// Milliseconds played before `since`, when the clock last started to run.
    spent: u32,
    since: u32,
    running: u32,
}

pub type Memory = State;

const FELT: u32 = 1;
const TOOL: u32 = 2;
const DRAW: u32 = 8;
const DEAL: u32 = 9;
const SCORE: u32 = 10;
/// The empty places of the piles.
const PLACES: u32 = 0x40;
/// The cards: 32 numbers for each pile.
const FIRST: u32 = 0x100;

static TOOLS: [Action; 4] = [Action::NewGame, Action::SameGame, Action::Undo, Action::Finish];

pub struct This;

impl Program for This {
    const APP: App = App::Cards;
    const NAME: Words = words!("Patience");
    const WORDS: Words = words!("card game klondike solitaire play");
    const GROUP: Group = Group::Games;
    const ICON: Icon = Icon::Cards;
    const SIZE: [i32; 2] = [840, 660];
    const SMALLEST: [i32; 2] = [500, 440];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const FIRST: u32 = FELT;

    fn start(state: &mut Desktop, _slot: u32) {
        if state.apps.cards.deal == 0 || state.apps.cards.is_won() {
            new_game(state);
        }
        let ms = state.ms;
        let me = &mut state.apps.cards;
        me.held = 0;
        me.finishing = 0;
        if me.made > 0 {
            me.since = ms;
            me.running = 1;
        }
    }

    fn closed(state: &mut Desktop, _slot: u32) {
        let ms = state.ms;
        state.apps.cards.stop_clock(ms);
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        let plan = plan(state.scale(), body);
        controls(state, slot, &plan, ui);
        table(state, &plan, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        let tool = id.wrapping_sub(TOOL) as usize;
        if tool < TOOLS.len() {
            Self::perform(state, slot, TOOLS[tool]);
        } else if id == PLACES + STOCK as u32 {
            state.apps.cards.pile = STOCK as u32;
            act(state, slot, |me| me.draw_cards());
        }
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        if id == DRAW {
            state.apps.cards.three = (value != 0) as u32;
            state.apps.cards.finishing = 0;
        }
    }

    fn options(_state: &Desktop, _slot: u32, id: u32) -> u32 {
        if id == DRAW { 2 } else { 0 }
    }

    fn option(_state: &Desktop, _slot: u32, _id: u32, number: u32, out: &mut Label) {
        out.add(draw_name(number).bytes());
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn wake(state: &mut Desktop, slot: u32) {
        wake(state, slot);
    }

    fn menu(_state: &Desktop, _slot: u32) -> &'static [Action] {
        &TOOLS
    }

    fn can(state: &Desktop, _slot: u32, action: Action) -> bool {
        let me = &state.apps.cards;
        match action {
            Action::NewGame => true,
            Action::SameGame => me.made > 0,
            Action::Undo => me.kept > 0,
            Action::Finish => me.can_finish() && me.finishing == 0,
            _ => false,
        }
    }

    fn perform(state: &mut Desktop, slot: u32, action: Action) {
        match action {
            Action::NewGame => new_game(state),
            Action::SameGame => {
                let deal = state.apps.cards.deal;
                state.apps.cards.lay(deal);
            }
            Action::Undo => state.apps.cards.undo(),
            Action::Finish => {
                state.apps.cards.held = 0;
                state.apps.cards.finishing = 1;
                state.wake_in(slot, STEP);
            }
            _ => {}
        }
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        state.apps.cards.check()
    }
}

// ---- The rules ----

const fn rank(card: u8) -> u8 {
    (card & !UP) % 13
}

const fn suit(card: u8) -> u8 {
    (card & !UP) / 13
}

const fn is_red(card: u8) -> bool {
    suit(card) % 2 == 1
}

impl State {
    /// Shuffles and deals the cards with this number.
    fn lay(&mut self, deal: u32) {
        let mut cards = [0; CARDS];
        let mut i = 0;
        while i < CARDS {
            cards[i] = i as u8;
            i += 1;
        }
        let mut chance = Chance::new(deal as u64);
        while i > 1 {
            let other = chance.below(i as u32) as usize;
            i -= 1;
            cards.swap(i, other);
        }
        self.piles = [[0; DEEP]; PILES];
        self.counts = [0; PILES];
        let (mut at, mut pile) = (0, TABLE);
        while pile < PILES {
            // One card in the first pile, two in the second and so on, the last face up.
            while self.count(pile) <= pile - TABLE {
                let last = self.count(pile) == pile - TABLE;
                self.put(pile, cards[at] | if last { UP } else { 0 });
                at += 1;
            }
            pile += 1;
        }
        while at < CARDS {
            self.put(STOCK, cards[at]);
            at += 1;
        }
        self.deal = deal;
        self.made = 0;
        self.kept = 0;
        self.held = 0;
        self.finishing = 0;
        self.spent = 0;
        self.running = 0;
        self.pile = TABLE as u32;
        self.card = 0;
    }

    fn count(&self, pile: usize) -> usize {
        self.counts[pile] as usize
    }

    fn put(&mut self, pile: usize, card: u8) {
        let count = self.count(pile);
        if count < DEEP {
            self.piles[pile][count] = card;
            self.counts[pile] += 1;
        }
    }

    fn take(&mut self, pile: usize) -> u8 {
        self.counts[pile] -= 1;
        self.piles[pile][self.count(pile)]
    }

    /// The card on top, or `None` if the pile is empty.
    fn top(&self, pile: usize) -> Option<u8> {
        let count = self.count(pile);
        if count == 0 { None } else { Some(self.piles[pile][count - 1]) }
    }

    /// True if the cards from this one on can be picked up.
    fn can_pick(&self, pile: usize, card: usize) -> bool {
        let count = self.count(pile);
        if pile == STOCK || card >= count {
            return false;
        }
        // On the table, cards that are face up always follow each other as they should.
        card + 1 == count || pile >= TABLE && self.piles[pile][card] & UP != 0
    }

    /// True if the rules let these cards go there.
    pub fn can_go(&self, from: usize, card: usize, to: usize) -> bool {
        if from == to || to < HOME || !self.can_pick(from, card) {
            return false;
        }
        let moved = self.piles[from][card];
        if to < TABLE {
            let next = self.count(to) as u8;
            let fits = match self.top(to) {
                Some(top) => suit(top) == suit(moved),
                None => true,
            };
            return fits && rank(moved) == next && card + 1 == self.count(from);
        }
        match self.top(to) {
            Some(top) => is_red(top) != is_red(moved) && rank(top) == rank(moved) + 1,
            None => rank(moved) == 12,
        }
    }

    fn keep(&mut self, what: Move) {
        self.moves[self.made as usize % MOVES] = what;
        self.made += 1;
        self.kept = min(self.kept as i32 + 1, MOVES as i32) as u32;
    }

    /// Moves cards from one pile to another, if the rules allow it.
    fn carry(&mut self, from: usize, card: usize, to: usize) -> bool {
        if !self.can_go(from, card, to) {
            return false;
        }
        let count = self.count(from) - card;
        let mut i = 0;
        while i < count {
            self.put(to, self.piles[from][card + i]);
            i += 1;
        }
        self.counts[from] = card as u32;
        let mut turned = 0;
        if let Some(top) = self.top(from)
            && top & UP == 0
        {
            self.piles[from][card - 1] |= UP;
            turned = 1;
        }
        self.keep(Move { from: from as u8, to: to as u8, count: count as u8, turned });
        self.held = 0;
        true
    }

    /// Draws one card or three. When none are left, the drawn ones go back.
    fn draw_cards(&mut self) -> bool {
        self.held = 0;
        let (from, to) = if self.count(STOCK) > 0 { (STOCK, WASTE) } else { (WASTE, STOCK) };
        let most = if from == WASTE { DEEP } else { 1 + 2 * self.three as usize };
        let count = min(most as i32, self.count(from) as i32) as usize;
        if count == 0 {
            return false;
        }
        self.turn_over(from, to, count);
        self.keep(Move { from: from as u8, to: to as u8, count: count as u8, turned: 0 });
        true
    }

    /// Moves cards between the stock and the waste, one by one, so they end up the other way
    /// round.
    fn turn_over(&mut self, from: usize, to: usize, count: usize) {
        let mut i = 0;
        while i < count {
            let card = self.take(from);
            self.put(to, card ^ UP);
            i += 1;
        }
    }

    fn undo(&mut self) {
        self.held = 0;
        self.finishing = 0;
        if self.kept == 0 {
            return;
        }
        self.kept -= 1;
        self.made -= 1;
        let last = self.moves[self.made as usize % MOVES];
        let (from, to, count) = (last.from as usize, last.to as usize, last.count as usize);
        if from < HOME && to < HOME {
            return self.turn_over(to, from, count);
        }
        if last.turned != 0 {
            let under = self.count(from) - 1;
            self.piles[from][under] &= !UP;
        }
        let start = self.count(to) - count;
        let mut i = 0;
        while i < count {
            self.put(from, self.piles[to][start + i]);
            i += 1;
        }
        self.counts[to] = start as u32;
        self.settle_cursor();
    }

    /// Sends the top card of a pile home, if it fits there.
    fn send_home(&mut self, pile: usize) -> bool {
        if pile == STOCK || (HOME..TABLE).contains(&pile) || self.count(pile) == 0 {
            return false;
        }
        let mut to = HOME;
        while to < TABLE {
            if self.carry(pile, self.count(pile) - 1, to) {
                return true;
            }
            to += 1;
        }
        false
    }

    fn is_won(&self) -> bool {
        let (mut home, mut pile) = (0, HOME);
        while pile < TABLE {
            home += self.count(pile);
            pile += 1;
        }
        home == CARDS
    }

    /// True if the rest of the game is only work: every card on the table is face up, and
    /// each card of the stock can be reached.
    fn can_finish(&self) -> bool {
        let mut pile = TABLE;
        while pile < PILES {
            if self.count(pile) > 0 && self.piles[pile][0] & UP == 0 {
                return false;
            }
            pile += 1;
        }
        let drawn = self.count(STOCK) + self.count(WASTE) > 0;
        !self.is_won() && !(drawn && self.three != 0)
    }

    /// One step of that.
    fn finish_step(&mut self) -> bool {
        let mut pile = WASTE;
        while pile < PILES {
            if self.send_home(pile) {
                return true;
            }
            pile += 1;
        }
        self.draw_cards()
    }

    /// Milliseconds played.
    fn time(&self, ms: u32) -> u32 {
        self.spent + if self.running != 0 { ms.wrapping_sub(self.since) } else { 0 }
    }

    fn stop_clock(&mut self, ms: u32) {
        self.spent = self.time(ms);
        self.running = 0;
    }

    // ---- Where the keyboard is ----

    /// The first card of a pile that can be picked up.
    pub fn lowest(&self, pile: usize) -> usize {
        let count = self.count(pile);
        let mut card = max(count as i32 - 1, 0) as usize;
        while pile >= TABLE && card > 0 && self.piles[pile][card - 1] & UP != 0 {
            card -= 1;
        }
        card
    }

    /// Keeps the cursor on a card that is there.
    fn settle_cursor(&mut self) {
        let pile = self.pile as usize;
        let last = max(self.count(pile) as i32 - 1, 0);
        self.card = limit(self.card as i32, self.lowest(pile) as i32, last) as u32;
    }

    fn go_to(&mut self, pile: usize) {
        self.pile = pile as u32;
        self.card = max(self.count(pile) as i32 - 1, 0) as u32;
    }

    fn check(&self) -> Result<(), &'static str> {
        let (mut seen, mut pile) = (0u64, 0);
        while pile < PILES {
            let count = self.count(pile);
            if count > DEEP {
                return Err("a pile of cards is too high");
            }
            let mut i = 0;
            while i < count {
                let card = self.piles[pile][i];
                let up = card & UP != 0;
                seen |= 1 << (card & !UP);
                if up == (pile == STOCK) && pile < TABLE {
                    return Err("a card lies the wrong way up");
                }
                if (HOME..TABLE).contains(&pile) && rank(card) as usize != i {
                    return Err("a home pile is out of order");
                }
                if pile >= TABLE && i > 0 {
                    let below = self.piles[pile][i - 1];
                    let fits = rank(below) == rank(card) + 1 && is_red(below) != is_red(card);
                    if below & UP != 0 && !(up && fits) {
                        return Err("a pile on the table is out of order");
                    }
                }
                i += 1;
            }
            pile += 1;
        }
        let mut all = 0;
        let mut pile = 0;
        while pile < PILES {
            all += self.count(pile);
            pile += 1;
        }
        if all != CARDS || seen != (1 << CARDS) - 1 {
            return Err("a card is missing or there twice");
        }
        if self.pile as usize >= PILES || self.held_pile as usize >= PILES {
            return Err("the cards lost their cursor");
        }
        Ok(())
    }
}

// ---- Playing ----

fn new_game(state: &mut Desktop) {
    // The time makes it different every time even if nobody sent a random number.
    let mixed = state.ms as u64 | state.apps.system.now << 32;
    state.chance.stir(mixed);
    let deal = state.chance.below(DEALS) + 1;
    state.apps.cards.lay(deal);
}

/// Makes a move, and keeps the time.
fn act(state: &mut Desktop, slot: u32, what: impl FnOnce(&mut State) -> bool) -> bool {
    let ms = state.ms;
    let me = &mut state.apps.cards;
    let first = me.made == 0;
    let done = what(me);
    me.settle_cursor();
    if done && first {
        me.spent = 0;
        me.since = ms;
        me.running = 1;
    }
    if me.is_won() && me.running != 0 {
        me.stop_clock(ms);
        me.finishing = 0;
    }
    if me.running != 0 && state.window(slot).wake == 0 {
        state.wake_in(slot, 1000);
    }
    done
}

fn wake(state: &mut Desktop, slot: u32) {
    if state.apps.cards.finishing != 0 {
        if !act(state, slot, |me| me.finish_step()) {
            state.apps.cards.finishing = 0;
        }
        state.changed = 1;
    }
    let me = &state.apps.cards;
    if me.finishing != 0 {
        state.wake_in(slot, STEP);
    } else if me.running != 0 {
        // The clock shows whole seconds.
        state.changed = 1;
        let past = me.time(state.ms) % 1000;
        state.wake_in(slot, 1000 - past);
    }
}

/// The pile and the card of a part.
fn card_of(part: u32) -> Option<(usize, usize)> {
    let number = part.wrapping_sub(FIRST) as usize;
    if number < PILES * 32 { Some((number / 32, number % 32)) } else { None }
}

/// The pile that a part belongs to, also when it is only its empty place.
fn pile_of(part: u32) -> Option<usize> {
    let place = part.wrapping_sub(PLACES) as usize;
    if place < PILES { Some(place) } else { card_of(part).map(|(pile, _)| pile) }
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let (x, y) = (input.x, input.y);
    match input.act {
        Act::Press => press(state, slot, input),
        Act::Drag => {
            let far = state.px(4);
            let me = &mut state.apps.cards;
            let moved = (x - me.press[0]).abs() > far || (y - me.press[1]).abs() > far;
            if me.held != 0 && moved && state.apps.pressed != 0 {
                state.apps.cards.dragged = 1;
            }
        }
        Act::Release => release(state, slot),
        Act::Menu => state.apps.cards.held = 0,
        // Letters and the space come as what was typed, large or small.
        Act::Char => typed(state, slot, input.code | 0x20),
        Act::Key => key_down(state, slot, input.code),
    }
}

fn press(state: &mut Desktop, slot: u32, input: &Input) {
    let body = state.body(slot);
    let plan = plan(state.scale(), body);
    let me = &mut state.apps.cards;
    me.finishing = 0;
    me.dragged = 0;
    let pile = pile_of(input.part).unwrap_or(STOCK);
    if pile == STOCK {
        // The stock is a button, and draws when the mouse comes up.
        me.held = 0;
        return;
    }
    let card = card_of(input.part).map_or(0, |(_, card)| card);
    if input.code == 1 && card + 1 == me.count(pile) {
        me.held = 0;
        act(state, slot, |me| me.send_home(pile));
        // Nothing more happens when the button comes up.
        state.apps.pressed = 0;
        return;
    }
    if me.held != 0 {
        let (from, first) = (me.held_pile as usize, me.held_card as usize);
        if act(state, slot, |me| me.carry(from, first, pile)) {
            state.apps.cards.go_to(pile);
            state.apps.pressed = 0;
            return;
        }
    }
    let me = &mut state.apps.cards;
    me.old =
        (me.held != 0 && me.held_pile as usize == pile && me.held_card as usize == card) as u32;
    me.held = me.can_pick(pile, card) as u32;
    me.pile = pile as u32;
    me.card = card as u32;
    me.settle_cursor();
    me.held_pile = pile as u32;
    me.held_card = card as u32;
    let place = plan.card(me, pile, card);
    me.press = [input.x, input.y];
    me.grip = [body.x + input.x - place.x, body.y + input.y - place.y];
}

/// The dragged cards go to the pile that they cover most, of those where they may go.
fn release(state: &mut Desktop, slot: u32) {
    let plan = plan(state.scale(), state.body(slot));
    let me = &state.apps.cards;
    if me.held == 0 || me.dragged == 0 {
        // Only a click. The cards stay picked up, for a second click on another pile.
        state.apps.cards.held &= !state.apps.cards.old;
        return;
    }
    let (from, card) = (me.held_pile as usize, me.held_card as usize);
    let moved = dragged_to(state, &plan);
    let (mut best, mut most, mut pile) = (PILES, 0, HOME);
    while pile < PILES {
        let shared = plan.whole(me, pile).meet(&moved);
        let covered = max(shared.w, 0) * max(shared.h, 0);
        if covered > most && me.can_go(from, card, pile) {
            best = pile;
            most = covered;
        }
        pile += 1;
    }
    state.apps.cards.held = 0;
    state.apps.cards.dragged = 0;
    if best < PILES {
        act(state, slot, |me| me.carry(from, card, best));
        state.apps.cards.go_to(best);
    }
}

/// Where the first of the dragged cards is now.
fn dragged_to(state: &Desktop, plan: &Plan) -> Rect {
    let [x, y] = state.apps.cards.grip;
    Rect::new(state.pointer_x - x, state.pointer_y - y, plan.card_w, plan.card_h)
}

fn typed(state: &mut Desktop, slot: u32, letter: u32) {
    const SPACE: u32 = b' ' as u32;
    const D: u32 = b'd' as u32;
    const H: u32 = b'h' as u32;
    match letter {
        SPACE => use_cursor(state, slot),
        D => {
            act(state, slot, |me| me.draw_cards());
        }
        H => {
            let pile = state.apps.cards.pile as usize;
            act(state, slot, |me| me.send_home(pile));
        }
        _ => {}
    }
}

/// Space or Enter: draws a card, picks cards up, or puts them down.
fn use_cursor(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.cards;
    let (pile, card) = (me.pile as usize, me.card as usize);
    if pile == STOCK {
        act(state, slot, |me| me.draw_cards());
    } else if me.held != 0 {
        let (from, first) = (me.held_pile as usize, me.held_card as usize);
        if act(state, slot, |me| me.carry(from, first, pile)) {
            state.apps.cards.go_to(pile);
        } else if from == pile {
            state.apps.cards.held = 0;
        }
    } else if me.can_pick(pile, card) {
        me.held = 1;
        me.held_pile = pile as u32;
        me.held_card = card as u32;
        me.dragged = 0;
    }
}

/// The pile above or below another: the table has seven, and there is a gap over the third.
const ABOVE: [u8; 7] = [0, 1, 1, 2, 3, 4, 5];
const BELOW: [u8; 6] = [6, 7, 9, 10, 11, 12];

fn key_down(state: &mut Desktop, slot: u32, code: u32) {
    const Z: u32 = b'Z' as u32;
    let held = state.held;
    let me = &mut state.apps.cards;
    let (pile, card) = (me.pile as usize, me.card as usize);
    let (first, last) = if pile < TABLE { (0, TABLE - 1) } else { (TABLE, PILES - 1) };
    match code {
        Z if held & CTRL != 0 => me.undo(),
        key::F2 => new_game(state),
        key::ESCAPE => me.held = 0,
        key::ENTER => use_cursor(state, slot),
        key::LEFT if pile > first => me.go_to(pile - 1),
        key::RIGHT if pile < last => me.go_to(pile + 1),
        key::HOME => me.go_to(first),
        key::END => me.go_to(last),
        key::UP if pile >= TABLE && card > me.lowest(pile) => me.card -= 1,
        key::UP if pile >= TABLE => me.go_to(ABOVE[pile - TABLE] as usize),
        key::DOWN if pile >= TABLE && card + 1 < me.count(pile) => me.card += 1,
        key::DOWN if pile < TABLE => me.go_to(BELOW[pile] as usize),
        _ => {}
    }
}

// ---- Where things are ----

const PAD: i32 = 12;
const HEAD: i32 = 48;
const FOOT: i32 = 34;

struct Plan {
    tools: Rect,
    choice: Rect,
    felt: Rect,
    foot: Rect,
    card_w: i32,
    card_h: i32,
    /// From one pile to the next.
    step: i32,
    left: i32,
    top: i32,
    /// Where the piles on the table start.
    table: i32,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let (pad, head, foot) = (scale.px(PAD), scale.px(HEAD), scale.px(FOOT));
    let felt = Rect { y: body.y + head, h: body.h - head - foot, ..body };
    let gap = scale.px(10);
    // As large as the seven piles fit, also if the window is low.
    let wide = (felt.w - 2 * pad + gap) / 7 - gap;
    let card_w = min(min(wide, (felt.h - 2 * pad) / 5), scale.px(112));
    let card_h = card_w * 7 / 5;
    // What is left goes between the piles, up to a point.
    let step = card_w + min((felt.w - 2 * pad - 7 * card_w) / 6, scale.px(28));
    let choice = scale.px(132);
    let bar = Rect::new(body.x + pad, body.y, body.w - 2 * pad, head);
    let bar = bar.middle(bar.w, scale.px(32));
    Plan {
        tools: Rect { w: bar.w - choice - gap, ..bar },
        choice: Rect { x: bar.right() - choice, w: choice, ..bar },
        felt,
        foot: Rect::new(body.x + pad, body.bottom() - foot, body.w - 2 * pad, foot),
        card_w,
        card_h,
        step,
        left: felt.x + (felt.w - 6 * step - card_w) / 2,
        top: felt.y + pad,
        table: felt.y + pad + card_h + scale.px(16),
    }
}

impl Plan {
    /// Where the first card of a pile lies.
    fn place(&self, pile: usize) -> Rect {
        let (column, y) = match pile {
            STOCK | WASTE => (pile, self.top),
            _ if pile < TABLE => (pile + 1, self.top),
            _ => (pile - TABLE, self.table),
        };
        Rect::new(self.left + column as i32 * self.step, y, self.card_w, self.card_h)
    }

    /// Where one card lies. Low cards on the table stick out by a part of their height, and by
    /// less if the pile would not fit.
    fn card(&self, me: &State, pile: usize, card: usize) -> Rect {
        let place = self.place(pile);
        let count = me.count(pile) as i32;
        let card = card as i32;
        if pile == WASTE {
            // The last three lie side by side.
            let shown = min(count, 3);
            return place.moved(max(card - (count - shown), 0) * self.card_w * 22 / 100, 0);
        }
        if pile < TABLE {
            return place;
        }
        let mut down = 0;
        while down < count && me.piles[pile][down as usize] & UP == 0 {
            down += 1;
        }
        let (small, large) = (self.card_h * 10 / 100, self.card_h * 27 / 100);
        let drop = |card: i32| min(card, down) * small + max(card - down, 0) * large;
        let room = max(self.felt.bottom() - self.card_h / 12 - self.card_h - place.y, 0);
        let whole = drop(max(count - 1, 0));
        let y = if whole > room { drop(card) * room / whole } else { drop(card) };
        place.moved(0, y)
    }

    /// Everything that a pile covers, and its empty place.
    fn whole(&self, me: &State, pile: usize) -> Rect {
        let place = self.place(pile);
        let last = self.card(me, pile, max(me.count(pile) as i32 - 1, 0) as usize);
        Rect { h: last.bottom() - place.y, ..place }
    }
}

// ---- What there is ----

const fn draw_name(three: u32) -> Words {
    if three == 0 { words!("Draw one") } else { words!("Draw three") }
}

const fn rank_name(card: u8) -> Words {
    match rank(card) {
        0 => words!("Ace"),
        1 => words!("2"),
        2 => words!("3"),
        3 => words!("4"),
        4 => words!("5"),
        5 => words!("6"),
        6 => words!("7"),
        7 => words!("8"),
        8 => words!("9"),
        9 => words!("10"),
        10 => words!("Jack"),
        11 => words!("Queen"),
        _ => words!("King"),
    }
}

const fn suit_name(card: u8) -> Words {
    match suit(card) {
        0 => words!("spades"),
        1 => words!("hearts"),
        2 => words!("clubs"),
        _ => words!("diamonds"),
    }
}

fn say_card(card: u8, out: &mut Label) {
    if card & UP == 0 {
        return out.add(b"Card that lies face down");
    }
    out.add(rank_name(card).bytes());
    out.add(b" of ");
    out.add(suit_name(card).bytes());
}

fn say_pile(pile: usize, out: &mut Label) {
    match pile {
        STOCK => out.add(b"stock"),
        WASTE => out.add(b"drawn cards"),
        _ if pile < TABLE => {
            out.add(b"home pile ");
            out.number((pile - HOME) as u64 + 1);
        }
        _ => {
            out.add(b"table pile ");
            out.number((pile - TABLE) as u64 + 1);
        }
    }
}

/// What is under the table: the number of the deal, or how the game went.
fn say_deal(me: &State, out: &mut Label) {
    if me.is_won() {
        return out.add(b"You won!");
    }
    out.add(b"Deal ");
    out.number(me.deal as u64);
}

fn say_score(me: &State, ms: u32, out: &mut Label) {
    let time = me.time(ms) / 1000;
    out.number(me.made as u64);
    out.add(if me.made == 1 { b" move, " } else { b" moves, " });
    out.number((time / 60) as u64);
    out.push(b':');
    out.number_right((time % 60) as u64, 2, b'0');
}

const HINT: Words = words!("Space picks up and puts down, D draws, H sends a card home");

fn controls(state: &Desktop, slot: u32, plan: &Plan, ui: &mut Ui) {
    let me = &state.apps.cards;
    place::tools(state, slot, plan.tools, &TOOLS, TOOL, ui);
    let choice = Part::new(Widget::Choice, DRAW, plan.choice).value(me.three as i32, 0, 1, 1);
    ui.add_with(choice, b"Cards to draw at a time", draw_name(me.three).bytes());
    let (mut deal, mut score) = (Label::new(), Label::new());
    if ui.reads() {
        say_deal(me, &mut deal);
        say_score(me, state.ms, &mut score);
    }
    let half = Rect { w: plan.foot.w / 2, ..plan.foot };
    ui.add(Part::new(Widget::Note, DEAL, half).with(OWN), deal.bytes());
    let other = half.moved(half.w, 0);
    ui.add(Part::new(Widget::Note, SCORE, other).with(OWN), score.bytes());
}

fn table(state: &Desktop, plan: &Plan, ui: &mut Ui) {
    let me = &state.apps.cards;
    let (mut name, mut about) = (Label::new(), Label::new());
    if ui.reads() {
        name.add(b"Card table, the keyboard is on the ");
        say_pile(me.pile as usize, &mut name);
    }
    let felt = Part::new(Widget::Picture, FELT, plan.felt).with(OWN);
    if !ui.open(felt, name.bytes()) {
        return;
    }
    let mut pile = 0;
    while pile < PILES && !ui.is_done() {
        // The card on top comes first, because it covers the others.
        let mut card = if pile == STOCK { 0 } else { me.count(pile) };
        while card > 0 && !ui.is_done() {
            card -= 1;
            let number = FIRST + (pile * 32 + card) as u32;
            let part = Part::new(Widget::Icon, number, plan.card(me, pile, card)).with(OWN);
            if ui.reads() {
                name.clear();
                about.clear();
                say_card(me.piles[pile][card], &mut name);
                say_pile(pile, &mut about);
                let held = me.held != 0 && me.held_pile as usize == pile;
                if held && me.held_card as usize <= card {
                    about.add(b", picked up");
                }
            }
            ui.add_with(part, name.bytes(), about.bytes());
        }
        if ui.reads() {
            name.clear();
            name.add(if pile == STOCK { b"Draw from the " } else { b"Place of the " });
            say_pile(pile, &mut name);
            about.clear();
            if pile == STOCK {
                about.number(me.count(STOCK) as u64);
                about.add(b" cards left");
            }
        }
        let empty = me.count(STOCK) + me.count(WASTE) == 0;
        let kind = if pile == STOCK && !empty { Widget::Button } else { Widget::Icon };
        let part = Part::new(kind, PLACES + pile as u32, plan.place(pile)).with(OWN | PASS);
        ui.add_with(part, name.bytes(), about.bytes());
        pile += 1;
    }
    ui.close();
}

// ---- Drawing ----

const RED: u32 = 0xffc9304a;
const BLACK: u32 = 0xff22262e;

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.cards;
    let plan = plan(p.scale, body);
    controls(state, slot, &plan, &mut Ui::paint(p, state.pressed_in(slot)));
    let (ink, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let (mut deal, mut score) = (Label::new(), Label::new());
    say_deal(me, &mut deal);
    say_score(me, state.ms, &mut score);
    let (face, colour) = if me.is_won() { (Face::Strong, ink) } else { (Face::Body, quiet) };
    p.text(face, plan.foot, Align::Left, deal.bytes(), colour);
    p.text(Face::Body, plan.foot, Align::Right, score.bytes(), quiet);
    let mine = state.active == slot && state.window(slot).focus == 0 && state.by_keyboard != 0;
    if mine && plan.foot.w > p.px(640) {
        p.text(Face::Body, plan.foot, Align::Middle, HINT, quiet);
    }

    let accent = p.look.accent();
    p.gradient(plan.felt, 0, fade(accent, 26), fade(accent, 44));
    let old = p.narrow(plan.felt);
    let dragged = me.held != 0 && me.dragged != 0;
    let mut pile = 0;
    while pile < PILES {
        draw_place(me, pile, plan.place(pile), p);
        let count = me.count(pile);
        // Only the top ones can be seen where cards lie on top of each other.
        let shown = if pile < TABLE { min(count as i32, 4) as usize } else { count };
        let mut card = count - shown;
        while card < count {
            let place = plan.card(me, pile, card);
            let held = me.held != 0 && me.held_pile as usize == pile;
            let held = held && card >= me.held_card as usize;
            if !(held && dragged) {
                draw_card(me.piles[pile][card], place, p);
                if held {
                    p.outline(place, p.px(6), p.px(3) as f32, p.look.accent());
                }
            }
            card += 1;
        }
        pile += 1;
    }
    if mine {
        let (pile, card) = (me.pile as usize, me.card as usize);
        let first = plan.card(me, pile, card);
        let last = plan.card(me, pile, max(me.count(pile) as i32 - 1, 0) as usize);
        let around = Rect { h: last.bottom() - first.y, w: last.right() - first.x, ..first };
        p.outline(around.inset(-p.px(3)), p.px(8), p.px(2) as f32, ink);
    }
    if dragged {
        let pile = me.held_pile as usize;
        let start = plan.card(me, pile, me.held_card as usize);
        let place = dragged_to(state, &plan);
        let mut card = me.held_card as usize;
        while card < me.count(pile) {
            let down = plan.card(me, pile, card).y - start.y;
            let shadow = place.moved(0, down + p.px(4));
            p.shadow(shadow, p.px(6), p.px(14), p.colour(Role::Shadow));
            draw_card(me.piles[pile][card], place.moved(0, down), p);
            card += 1;
        }
    }
    p.widen(old);
}

const fn suit_icon(suit: u8) -> Icon {
    match suit {
        0 => Icon::Spade,
        1 => Icon::Heart,
        2 => Icon::Club,
        _ => Icon::Diamond,
    }
}

/// The empty place of a pile.
fn draw_place(me: &State, pile: usize, area: Rect, p: &mut Painter) {
    if me.count(pile) > 0 && pile != STOCK {
        return;
    }
    let round = p.px(6);
    let line = fade(p.colour(Role::Text), 45);
    let mark = area.middle(area.w / 2, area.w / 2);
    if me.count(pile) > 0 {
        draw_card(me.piles[pile][me.count(pile) - 1], area, p);
    } else {
        p.fill(area, round, p.colour(Role::Chosen));
        p.outline(area, round, p.px(1) as f32, line);
        if pile == STOCK && me.count(WASTE) > 0 {
            p.icon(Icon::Back, mark, WEIGHT, line);
        } else if (HOME..TABLE).contains(&pile) {
            p.text(Face::Title, area, Align::Middle, b"A", line);
        }
    }
    if pile == STOCK && me.count(STOCK) + me.count(WASTE) > 0 {
        p.hover(area, round, false);
    }
}

fn draw_card(card: u8, area: Rect, p: &mut Painter) {
    let round = p.px(6);
    let edge = 0x66101828;
    if card & UP == 0 {
        let accent = p.look.accent_number(p.look.accent);
        p.fill(area, round, 0xfff6f8fb);
        p.outline(area, round, 1.0, edge);
        let inner = area.inset(max(area.w / 18, 2));
        p.fill(inner, p.px(4), 0xff26344a);
        p.gradient(inner, p.px(4), fade(accent, 85), fade(accent, 55));
        let size = area.w * 2 / 5;
        p.icon(Icon::Mark, area.middle(size, size), 2.6, 0xccffffff);
        return;
    }
    p.gradient(area, round, 0xffffffff, 0xfff1f4f8);
    p.outline(area, round, 1.0, edge);
    let ink = if is_red(card) { RED } else { BLACK };
    let icon = suit_icon(suit(card));
    let (name, large) = (rank_name(card), area.w >= p.px(72));
    // Court cards and the ace have their first letter.
    let short = if matches!(rank(card), 0 | 10..) { 1 } else { name.bytes().len() };
    let short = &name.bytes()[..short];
    let face = if large { Face::Subtitle } else { Face::Strong };
    let line = min(area.h * 25 / 100, p.px(28));
    let corner = Rect { x: area.x + area.w / 12, w: area.w * 2 / 3, h: line, ..area };
    p.text(face, corner, Align::Left, short, ink);
    let size = line * 3 / 5;
    let x = corner.x + p.width(face, short) + p.px(3);
    p.icon(icon, Rect::new(x, corner.y + (line - size) / 2, size, size), WEIGHT, ink);
    let below = Rect { y: area.y + line, h: area.h - line, ..area };
    let size = area.w * 11 / 20;
    let middle = below.middle(size, size);
    p.icon(icon, middle, WEIGHT, if matches!(rank(card), 10..) { fade(ink, 30) } else { ink });
    if rank(card) >= 10 {
        p.text(Face::Title, middle, Align::Middle, short, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deal(number: u32) -> Box<State> {
        // SAFETY: zero bytes are a valid start.
        let mut me: Box<State> = unsafe { Box::new(core::mem::zeroed()) };
        me.lay(number);
        me
    }

    /// Everything but the list of moves, which keeps what was taken back.
    fn look(me: &State) -> ([[u8; DEEP]; PILES], [u32; PILES]) {
        let mut piles = me.piles;
        for (pile, &count) in piles.iter_mut().zip(&me.counts) {
            pile[count as usize..].fill(0);
        }
        (piles, me.counts)
    }

    #[test]
    fn a_number_always_gives_the_same_cards() {
        assert_eq!(look(&deal(5)), look(&deal(5)));
        assert_ne!(look(&deal(5)), look(&deal(6)));
        for number in 1..2000 {
            let me = deal(number);
            me.check().unwrap();
            let expected = [24, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7];
            assert_eq!(me.counts, expected);
        }
    }

    #[test]
    fn every_card_turns_up_everywhere_about_equally_often() {
        let mut counts = [[0u32; CARDS]; 3];
        for number in 1..=20_000 {
            let me = deal(number);
            for (count, pile) in counts.iter_mut().zip([STOCK, TABLE, PILES - 1]) {
                count[(me.piles[pile][0] & !UP) as usize] += 1;
            }
        }
        // About 385 each.
        assert!(counts.iter().flatten().all(|c| (280..500).contains(c)), "{counts:?}");
    }

    /// Plays at random by the rules, and takes everything back.
    #[test]
    fn random_games_keep_to_the_rules_and_can_be_taken_back() {
        let mut won = 0;
        for number in 1..400 {
            let mut me = deal(number);
            me.three = number % 2;
            let before = look(&me);
            let mut chance = Chance::new(number as u64);
            for _ in 0..400 {
                let last = look(&me);
                let (from, to) = (chance.below(13) as usize, chance.below(13) as usize);
                let card = chance.below(me.counts[from].max(1)) as usize;
                let made = me.made;
                let done = match chance.below(6) {
                    0 => me.draw_cards(),
                    1 => me.send_home(from),
                    2 if me.can_finish() => me.finish_step(),
                    _ => me.carry(from, card, to),
                };
                me.check().unwrap();
                assert_eq!(done, look(&me) != last);
                assert_eq!(me.made, made + done as u32);
                if done {
                    me.undo();
                    assert_eq!(look(&me), last, "game {number}");
                    // Make the same move again.
                    me.made += 1;
                    me.kept += 1;
                    let again = me.moves[made as usize % MOVES];
                    me.made -= 1;
                    me.kept -= 1;
                    let (from, to) = (again.from as usize, again.to as usize);
                    if from < HOME && to < HOME {
                        assert!(me.draw_cards());
                    } else {
                        assert!(me.carry(from, me.count(from) - again.count as usize, to));
                    }
                }
            }
            won += me.is_won() as u32;
            while me.kept > 0 {
                me.undo();
                me.check().unwrap();
            }
            assert_eq!(look(&me), before);
        }
        println!("{won} of 400 random games were won");
    }

    #[test]
    fn the_rest_goes_home_by_itself() {
        // Four piles in order, half of the cards still in the stock.
        let mut me = deal(1);
        me.piles = [[0; DEEP]; PILES];
        me.counts = [0; PILES];
        for rank in (7..13).rev() {
            for pile in 0..4 {
                // Colours take turns, so every other card has its neighbour's suit.
                let suit = if rank % 2 == 0 { pile } else { pile ^ 1 };
                me.put(TABLE + pile, (suit * 13 + rank) as u8 | UP);
            }
        }
        for card in (0..CARDS).filter(|c| c % 13 < 7) {
            let pile = if me.count(STOCK) < DEEP { STOCK } else { WASTE };
            me.put(pile, card as u8 | if pile == WASTE { UP } else { 0 });
        }
        me.check().unwrap();
        assert!(me.can_finish());
        me.three = 1;
        assert!(!me.can_finish(), "not every card can be reached");
        me.three = 0;
        let mut steps = 0;
        while !me.is_won() {
            assert!(me.finish_step());
            me.check().unwrap();
            steps += 1;
            assert!(steps < 1000);
        }
        assert!(!me.can_finish());
    }

    #[test]
    fn the_rules_of_the_piles() {
        let mut me = deal(1);
        me.piles = [[0; DEEP]; PILES];
        me.counts = [0; PILES];
        let [spade, heart, club] = [0, 13, 26];
        me.put(TABLE, spade + 5);
        me.put(TABLE, (heart + 12) | UP);
        me.put(TABLE, (spade + 11) | UP);
        me.put(TABLE + 1, (heart + 10) | UP);
        me.put(TABLE + 2, (club + 11) | UP);
        me.put(WASTE, heart | UP);
        assert!(!me.can_go(TABLE, 0, TABLE + 3), "a card that lies face down stays");
        assert!(me.can_go(TABLE, 1, TABLE + 3), "a king goes to an empty pile");
        assert!(!me.can_go(TABLE, 2, TABLE + 3), "a queen does not");
        assert!(me.can_go(TABLE + 1, 0, TABLE), "a red jack goes on a black queen");
        assert!(!me.can_go(TABLE + 2, 0, TABLE + 1), "only smaller ones go on top");
        assert!(me.can_go(WASTE, 0, HOME + 3), "an ace goes to any home pile");
        assert!(!me.can_go(WASTE, 0, WASTE) && !me.can_go(WASTE, 0, STOCK));
        assert!(me.carry(TABLE, 1, TABLE + 3));
        assert_eq!(me.counts[TABLE..TABLE + 4], [1, 1, 1, 2]);
        assert_eq!(me.piles[TABLE][0], (spade + 5) | UP, "the card below is turned over");
        me.undo();
        assert_eq!(me.counts[TABLE..TABLE + 4], [3, 1, 1, 0]);
        assert_eq!(me.piles[TABLE][0], spade + 5);
    }
}
