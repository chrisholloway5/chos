//! About this PC. Every line is something we know, not something we hope for.

use crate::apps::{App, Group, Program};
use crate::control::{Part, Ui, Widget};
use crate::draw::{Align, Line, Painter};
use crate::font::Face;
use crate::geom::{Rect, Scale};
use crate::icon::Icon;
use crate::state::State;
use crate::theme::Role;
use crate::words;
use crate::words::Words;

const ROWS: u32 = 8;
const PAD: i32 = 24;
const TOP: i32 = 112;
const ROW: i32 = 40;

/// It remembers nothing.
pub type Memory = [u32; 0];

pub struct This;

impl Program for This {
    const APP: App = App::About;
    const NAME: Words = words!("About this PC");
    const WORDS: Words = words!("system information version graphics card memory");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Monitor;
    const SIZE: [i32; 2] = [560, 528];
    const SMALLEST: [i32; 2] = [400, 240];
    const PAGE: bool = true;

    fn parts(state: &State, _slot: u32, page: Rect, ui: &mut Ui) {
        ui.add(Part::new(Widget::Note, ROWS + 1, title(state.scale(), page)), TITLE);
        let mut number = 0;
        while number < ROWS {
            let mut value = Line::EMPTY;
            let name = row(state, number, &mut value);
            let place = line(state.scale(), page, number);
            ui.add_with(Part::new(Widget::Note, number + 1, place), name.bytes(), value.bytes());
            number += 1;
        }
    }

    fn draw(state: &State, _slot: u32, page: Rect, p: &mut Painter) {
        draw(state, page, p);
    }

    fn height(state: &State, _slot: u32) -> i32 {
        height(state.scale())
    }
}

const TITLE: Words = words!("chos, version 0.1, still being built");

fn title(scale: Scale, page: Rect) -> Rect {
    let pad = scale.px(PAD);
    Rect::new(page.x + pad, page.y + pad, page.w - 2 * pad, scale.px(64))
}

/// One line of the table.
fn line(scale: Scale, page: Rect, number: u32) -> Rect {
    let (pad, step) = (scale.px(PAD), scale.px(ROW));
    let y = page.y + scale.px(TOP) + number as i32 * step;
    Rect::new(page.x + pad, y, page.w - 2 * pad, step)
}

pub fn height(scale: Scale) -> i32 {
    scale.px(TOP) + ROWS as i32 * scale.px(ROW) + scale.px(PAD)
}

fn row(state: &State, number: u32, value: &mut Line) -> Words {
    let facts = &state.facts;
    match number {
        0 => {
            value.add(&facts.card_name[..facts.card_name_len as usize]);
            if facts.card_name_len == 0 {
                value.add(words!("Not reported"));
            }
            words!("Graphics card")
        }
        1 => {
            if facts.card_mib == 0 {
                value.add(words!("Not reported"));
            } else {
                let tenths = (facts.card_mib as u64 * 10 / 1024) as u32;
                value.number(tenths / 10, 1);
                value.add(words!("."));
                value.number(tenths % 10, 1);
                value.add(words!(" GiB"));
            }
            words!("Video memory")
        }
        2 => {
            value.number(state.screen_w as u32, 1);
            value.add(words!(" × "));
            value.number(state.screen_h as u32, 1);
            value.add(words!(", shown at "));
            value.number(state.scale().percent() as u32, 1);
            value.add(words!("%"));
            words!("Picture")
        }
        3 => {
            let minutes = state.ms / 60_000;
            if minutes >= 60 {
                value.number(minutes / 60, 1);
                value.add(words!(" h "));
            }
            value.number(minutes % 60, 1);
            value.add(words!(" min"));
            words!("Running for")
        }
        4 => {
            value.add(words!("The graphics card, which decides and draws it all"));
            words!("chos runs on")
        }
        5 => {
            value.add(words!("Only passes on input and shows the picture"));
            words!("Processor")
        }
        6 => {
            value.add(words!("Kept in memory only. Shutting down erases them"));
            words!("Your files")
        }
        _ => {
            value.add(words!("In a test program on Linux, not from power-on yet"));
            words!("How it started")
        }
    }
}

pub fn draw(state: &State, page: Rect, p: &mut Painter) {
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let pad = p.px(PAD);
    let badge = Rect::new(page.x + pad, page.y + p.px(24), p.px(64), p.px(64));
    p.fill(badge, p.px(14), p.look.accent());
    p.icon(Icon::Mark, badge.middle(p.px(46), p.px(46)), 3.0, p.look.on_accent());
    let left = badge.right() + p.px(16);
    let title = Rect::new(left, badge.y + p.px(4), page.right() - pad - left, p.px(34));
    p.text(Face::Title, title, Align::Left, words!("chos"), text);
    let version = Rect::new(left, title.bottom(), title.w, p.px(22));
    p.text(Face::Body, version, Align::Left, words!("Version 0.1, still being built"), quiet);

    let (top, step) = (page.y + p.px(TOP), p.px(ROW));
    let card = Rect::new(page.x + pad, top, page.w - 2 * pad, step * ROWS as i32);
    p.fill(card, p.px(8), p.colour(Role::Card));
    p.outline(card, p.px(8), 1.0, p.colour(Role::Outline));
    let mut number = 0;
    while number < ROWS {
        let line = line(p.scale, page, number);
        if number > 0 {
            p.fill(Rect { h: 1, ..line }, 0, p.colour(Role::Outline));
        }
        let mut value = Line::EMPTY;
        let name = row(state, number, &mut value);
        let inside = Rect::new(line.x + p.px(16), line.y, line.w - p.px(32), line.h);
        let split = p.px(136);
        p.text(Face::Body, Rect { w: split - p.px(8), ..inside }, Align::Left, name, quiet);
        let rest = Rect { x: inside.x + split, w: inside.w - split, ..inside };
        p.text(Face::Body, rest, Align::Left, value.bytes(), text);
        number += 1;
    }
}
