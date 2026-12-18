//! Finds out what is inside the sound chip (the "codec") and sets it up.
//!
//! A codec is a web of small parts called widgets. Every PC wires them up in
//! its own way, so we ask each widget what it is and what feeds it, and then
//! look for a way through from a jack or speaker to a converter.
//!
//! This part only decides what to ask next. The driver carries the questions
//! and answers. Chapter 7 of Intel's specification has all the numbers.

/// Widget numbers go up to 127.
const WIDGETS: usize = 128;
/// Feeds we remember for one widget. Real ones have up to about 12.
const FEEDS: usize = 16;
/// Widgets on one way through. Real ones have 2 to 5.
const HOPS: usize = 8;
/// Ways through we keep: for up to five outputs and three inputs.
const ROUTES: usize = 8;
const OUTPUTS: usize = 5;
/// Questions and orders waiting to be sent.
const QUEUE: usize = 32;
const NONE: u8 = 0xff;

/// The numbers that tell a converter which stream is for it.
pub const PLAY_STREAM: u32 = 1;
pub const RECORD_STREAM: u32 = 2;
/// 48,000 Hz, 16 bits, two channels. Also used for the stream itself.
pub const FORMAT: u32 = 0x0011;
/// What a converter must say it can do: 16 bits and 48,000 Hz.
const FORMATS_NEEDED: u32 = 1 << 17 | 1 << 6;

// Questions, as verb and data.
const GET: u32 = 0xf_0000;
const GET_FEEDS: u32 = 0xf_0200;
const GET_POWER: u32 = 0xf_0500;
const GET_PLUGGED: u32 = 0xf_0900;
const GET_PIN_USE: u32 = 0xf_1c00;
// What `GET` can ask for.
const VENDOR: u32 = 0x00;
const PARTS: u32 = 0x04;
const GROUP_KIND: u32 = 0x05;
const WIDGET: u32 = 0x09;
const FORMATS: u32 = 0x0a;
const PIN: u32 = 0x0c;
const AMP_IN: u32 = 0x0d;
const FEED_COUNT: u32 = 0x0e;
const AMP_OUT: u32 = 0x12;
// Orders.
const SET_FORMAT: u32 = 0x2_0000;
const SET_AMP: u32 = 0x3_0000;
const SET_FEED: u32 = 0x7_0100;
const SET_POWER_ON: u32 = 0x7_0500;
const SET_STREAM: u32 = 0x7_0600;
const SET_PIN: u32 = 0x7_0700;
const CHECK_PLUG: u32 = 0x7_0900;
const SET_SPEAKER_AMP: u32 = 0x7_0c00;
// For `SET_AMP`. Always for left and right together.
const AMP_OUT_BOTH: u32 = 0xb000;
const AMP_IN_BOTH: u32 = 0x7000;
const MUTE: u32 = 1 << 7;

// Kinds of widget.
const PLAYER: u32 = 0;
const RECORDER: u32 = 1;
const MIXER: u32 = 2;
const SELECTOR: u32 = 3;
const PIN_WIDGET: u32 = 4;

// In a widget's own description.
const HAS_AMP_IN: u32 = 1 << 1;
const HAS_AMP_OUT: u32 = 1 << 2;
const OWN_AMP: u32 = 1 << 3;
const OWN_FORMATS: u32 = 1 << 4;
const HAS_FEEDS: u32 = 1 << 8;
const DIGITAL: u32 = 1 << 9;
const HAS_POWER: u32 = 1 << 10;

// In a pin's description, and in the order that sets it.
const PIN_NEEDS_CHECK: u32 = 1 << 1;
const PIN_CAN_SENSE: u32 = 1 << 2;
const PIN_HEADPHONE_AMP: u32 = 1 << 3;
const PIN_OUT: u32 = 1 << 4;
const PIN_IN: u32 = 1 << 5;
const PIN_SPEAKER_AMP: u32 = 1 << 16;
const ORDER_OUT: u32 = 1 << 6;
const ORDER_HEADPHONE: u32 = 1 << 7;
const ORDER_IN: u32 = 1 << 5;

/// What a jack or built-in part is for, as the PC's maker wrote it down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Use {
    Nothing = 0,
    LineOut = 1,
    Speakers = 2,
    Headphones = 3,
    LineIn = 4,
    Microphone = 5,
    /// A microphone built into the PC.
    InnerMicrophone = 6,
}

#[derive(Clone, Copy)]
struct Widget {
    about: u32,
    amp_in: u32,
    amp_out: u32,
    formats: u32,
    pin: u32,
    pin_use: u32,
    feeds: [u8; FEEDS],
    feed_count: u8,
    /// The feed that an output uses here, or `NONE`.
    chosen: u8,
}

const EMPTY: Widget = Widget {
    about: 0xf << 20, // a kind that we do not use
    amp_in: 0,
    amp_out: 0,
    formats: 0,
    pin: 0,
    pin_use: 0,
    feeds: [0; FEEDS],
    feed_count: 0,
    chosen: NONE,
};

impl Widget {
    fn kind(&self) -> u32 {
        self.about >> 20 & 0xf
    }

    fn has(&self, what: u32) -> bool {
        self.about & what != 0
    }

    fn can_convert(&self) -> bool {
        !self.has(DIGITAL) && self.formats & FORMATS_NEEDED == FORMATS_NEEDED
    }

    /// Whether it can notice a plug. Only a jack can, and the maker may say no.
    fn can_sense(&self) -> bool {
        let jack = matches!(self.pin_use >> 30, 0 | 3);
        jack && self.pin & PIN_CAN_SENSE != 0 && self.pin_use & 1 << 8 == 0
    }

    /// The amplifier that this route goes through, if any.
    fn amp(&self, pick: u8) -> Amp {
        if self.has(HAS_AMP_OUT) && self.amp_out != 0 {
            Amp { about: self.amp_out, order: SET_AMP | AMP_OUT_BOTH }
        } else if self.has(HAS_AMP_IN) {
            Amp { about: self.amp_in, order: self.amp_in_order(pick) }
        } else {
            Amp { about: 0, order: 0 }
        }
    }

    /// Mixers and selectors have an amplifier for each feed.
    fn amp_in_order(&self, pick: u8) -> u32 {
        let many = matches!(self.kind(), MIXER | SELECTOR) && (pick as usize) < FEEDS;
        SET_AMP | AMP_IN_BOTH | if many { (pick as u32) << 8 } else { 0 }
    }

    fn used_for(&self) -> Use {
        let wired = self.pin_use >> 30 != 1;
        if self.kind() != PIN_WIDGET || self.has(DIGITAL) || !wired {
            return Use::Nothing;
        }
        let (out, into) = (self.pin & PIN_OUT != 0, self.pin & PIN_IN != 0);
        match self.pin_use >> 20 & 0xf {
            0x0 if out => Use::LineOut,
            0x1 if out => Use::Speakers,
            0x2 if out => Use::Headphones,
            0x8 if into => Use::LineIn,
            0xa if into && self.pin_use >> 30 == 2 => Use::InnerMicrophone,
            0xa if into => Use::Microphone,
            _ => Use::Nothing,
        }
    }
}

/// One way through the codec. An output goes from its pin to its converter, an
/// input from its converter to its pin: always against the flow of sound.
#[derive(Clone, Copy)]
struct Route {
    purpose: Use,
    nodes: [u8; HOPS],
    /// Which feed of each widget leads to the next one.
    picks: [u8; HOPS],
    len: u8,
    /// Where the volume is set and where the sound is cut off, or `NONE`.
    volume_at: u8,
    mute_at: u8,
    plugged: bool,
    ready: bool,
}

const NO_ROUTE: Route = Route {
    purpose: Use::Nothing,
    nodes: [0; HOPS],
    picks: [NONE; HOPS],
    len: 0,
    volume_at: NONE,
    mute_at: NONE,
    plugged: false,
    ready: false,
};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Stage {
    Vendor = 0,
    Groups = 1,
    GroupKind = 2,
    GroupPower = 3,
    GroupParts = 4,
    GroupFormats = 5,
    GroupAmpIn = 6,
    GroupAmpOut = 7,
    About = 8,
    Formats = 9,
    AmpIn = 10,
    AmpOut = 11,
    Pin = 12,
    PinUse = 13,
    FeedCount = 14,
    Feeds = 15,
    /// Asking every jack whether something is plugged in.
    Sense = 16,
    /// Sending orders so that the codec does what we want.
    Apply = 17,
    Ready = 18,
    NoSound = 19,
}

pub struct Codec {
    address: u32,
    stage: Stage,
    /// What we are asking about now, and where to stop.
    node: u32,
    end: u32,
    /// The group of widgets that does sound.
    group: u32,
    /// Feeds still to ask for, and whether they come in pairs.
    feeds_left: u32,
    feeds_long: bool,
    /// What applies to widgets that do not say something else themselves.
    common: Widget,
    widgets: [Widget; WIDGETS],
    routes: [Route; ROUTES],
    route: u32,
    /// The step within that route, or while asking, within that widget.
    hop: u32,
    queue: [u32; QUEUE],
    queue_at: u32,
    queue_len: u32,
    /// The answer to the last one is for us, not only to say "done".
    asked: bool,
    changed: bool,
    /// How much quieter than full, in quarters of a decibel.
    quieter: u32,
    muted: bool,
    recording: bool,
}

impl Codec {
    pub const fn new() -> Self {
        Codec {
            address: 0,
            stage: Stage::Vendor,
            node: 0,
            end: 0,
            group: 0,
            feeds_left: 0,
            feeds_long: false,
            common: EMPTY,
            widgets: [EMPTY; WIDGETS],
            routes: [NO_ROUTE; ROUTES],
            route: 0,
            hop: 0,
            queue: [0; QUEUE],
            queue_at: 0,
            queue_len: 0,
            asked: false,
            changed: false,
            quieter: 0,
            muted: false,
            recording: false,
        }
    }

    /// Starts again with the codec at this address. Keeps the settings.
    pub fn start(&mut self, address: u32) {
        self.widgets.fill(EMPTY);
        self.routes.fill(NO_ROUTE);
        self.common = EMPTY;
        self.address = address & 0xf;
        self.stage = Stage::Vendor;
        (self.queue_at, self.queue_len, self.asked) = (0, 0, false);
    }

    pub fn is_ready(&self) -> bool {
        self.stage == Stage::Ready && self.queue_len == 0 && !self.changed
    }

    /// There is no sound output here that we can use.
    pub fn is_useless(&self) -> bool {
        self.stage == Stage::NoSound
    }

    pub fn can_record(&self) -> bool {
        self.routes[OUTPUTS..].iter().any(|route| route.len > 0)
    }

    pub fn set_volume(&mut self, quieter: u32, muted: bool) {
        self.changed |= (quieter, muted) != (self.quieter, self.muted);
        (self.quieter, self.muted) = (quieter, muted);
    }

    pub fn set_recording(&mut self, recording: bool) {
        self.changed |= recording != self.recording;
        self.recording = recording;
    }

    /// Whether the codec can change the volume itself.
    pub fn has_volume(&self) -> bool {
        self.routes[..OUTPUTS].iter().all(|route| route.len == 0 || route.volume_at != NONE)
    }

    /// Asks every jack again. Does nothing if something is still going on.
    pub fn check_jacks(&mut self) {
        if self.is_ready() {
            (self.stage, self.route) = (Stage::Sense, 0);
        }
    }

    /// What the sound comes out of now. If several, the first one.
    pub fn output(&self) -> Use {
        self.active(0, OUTPUTS)
    }

    /// What sound is recorded from now.
    pub fn input(&self) -> Use {
        self.active(OUTPUTS, ROUTES)
    }

    fn active(&self, from: usize, to: usize) -> Use {
        for index in from..to {
            if self.is_active(index) {
                return self.routes[index].purpose;
            }
        }
        Use::Nothing
    }

    /// Something is plugged in here, or it is built in, or we cannot know.
    fn is_active(&self, index: usize) -> bool {
        let route = &self.routes[index];
        if route.len == 0 || !route.plugged {
            return false;
        }
        // The routes are in order of preference, and only one input is ever used.
        // An output gives way only if we know that something better is plugged
        // in, so that we never end up with silence.
        if index >= OUTPUTS {
            return self.routes[OUTPUTS..index].iter().all(|other| !other.plugged);
        }
        !self.routes[..index].iter().any(|other| {
            other.plugged && other.purpose != route.purpose && self.widgets[other.pin()].can_sense()
        })
    }

    /// The next order or question for the codec, if there is one.
    pub fn next(&mut self) -> Option<u32> {
        // Each turn fills the queue or moves on by one route or hop.
        for _ in 0..ROUTES * (HOPS + 2) {
            if self.queue_at < self.queue_len {
                let verb = self.queue[self.queue_at as usize % QUEUE];
                self.queue_at += 1;
                return Some(self.address << 28 | verb);
            }
            (self.queue_at, self.queue_len, self.asked) = (0, 0, false);
            match self.stage {
                Stage::NoSound => return None,
                Stage::Ready if !self.changed => return None,
                Stage::Ready => {
                    self.changed = false;
                    (self.stage, self.route, self.hop) = (Stage::Apply, 0, 0);
                }
                Stage::Sense => self.sense(),
                Stage::Apply => self.apply(),
                _ => self.ask(),
            }
        }
        None
    }

    fn push(&mut self, node: u32, verb: u32) {
        // The most for one hop is 20, so there is always room.
        if (self.queue_len as usize) < QUEUE {
            self.queue[self.queue_len as usize] = (node & 0x7f) << 20 | verb;
            self.queue_len += 1;
        }
    }

    fn ask(&mut self) {
        let (node, verb) = match self.stage {
            Stage::Vendor => (0, GET | VENDOR),
            Stage::Groups => (0, GET | PARTS),
            Stage::GroupKind => (self.node, GET | GROUP_KIND),
            Stage::GroupPower => {
                self.push(self.group, SET_POWER_ON);
                (self.group, GET_POWER)
            }
            Stage::GroupParts => (self.group, GET | PARTS),
            Stage::GroupFormats => (self.group, GET | FORMATS),
            Stage::GroupAmpIn => (self.group, GET | AMP_IN),
            Stage::GroupAmpOut => (self.group, GET | AMP_OUT),
            Stage::About => (self.node, GET | WIDGET),
            Stage::Formats => (self.node, GET | FORMATS),
            Stage::AmpIn => (self.node, GET | AMP_IN),
            Stage::AmpOut => (self.node, GET | AMP_OUT),
            Stage::Pin => (self.node, GET | PIN),
            Stage::PinUse => (self.node, GET_PIN_USE),
            Stage::FeedCount => (self.node, GET | FEED_COUNT),
            _ => (self.node, GET_FEEDS | self.hop),
        };
        self.push(node, verb);
        self.asked = true;
    }

    /// The codec's answer to the last order or question.
    pub fn answer(&mut self, value: u32) {
        if !self.asked || self.queue_at < self.queue_len {
            return; // only says that an order has been carried out
        }
        self.asked = false;
        let widget = &mut self.widgets[self.node as usize % WIDGETS];
        self.stage = match self.stage {
            Stage::Vendor if value == 0 || value == u32::MAX => Stage::NoSound,
            Stage::Vendor => Stage::Groups,
            Stage::Groups => {
                (self.node, self.end) = span(value);
                self.next_group()
            }
            Stage::GroupKind if value & 0xff == 1 => {
                (self.group, self.hop) = (self.node, 0);
                Stage::GroupPower
            }
            Stage::GroupKind => {
                self.node += 1;
                self.next_group()
            }
            // Waking up may take a moment, but do not ask for ever.
            Stage::GroupPower if value >> 4 & 0xf != 0 && self.hop < 1000 => {
                self.hop += 1;
                Stage::GroupPower
            }
            Stage::GroupPower => Stage::GroupFormats,
            Stage::GroupFormats => {
                self.common.formats = value;
                Stage::GroupAmpIn
            }
            Stage::GroupAmpIn => {
                self.common.amp_in = value;
                Stage::GroupAmpOut
            }
            Stage::GroupAmpOut => {
                self.common.amp_out = value;
                Stage::GroupParts
            }
            Stage::GroupParts => {
                (self.node, self.end) = span(value);
                if self.node < self.end { Stage::About } else { self.plan() }
            }
            Stage::About => {
                *widget = self.common;
                widget.about = value;
                self.after(Stage::About)
            }
            Stage::Formats => {
                if value != 0 {
                    widget.formats = value;
                }
                self.after(Stage::Formats)
            }
            Stage::AmpIn => {
                widget.amp_in = value;
                self.after(Stage::AmpIn)
            }
            Stage::AmpOut => {
                widget.amp_out = value;
                self.after(Stage::AmpOut)
            }
            Stage::Pin => {
                widget.pin = value;
                Stage::PinUse
            }
            Stage::PinUse => {
                widget.pin_use = value;
                self.after(Stage::PinUse)
            }
            Stage::FeedCount => {
                (self.feeds_left, self.feeds_long, self.hop) = (value & 0x7f, value & 0x80 != 0, 0);
                if self.feeds_left == 0 { self.after(Stage::Feeds) } else { Stage::Feeds }
            }
            Stage::Feeds => {
                self.add_feeds(value);
                if self.feeds_left == 0 { self.after(Stage::Feeds) } else { Stage::Feeds }
            }
            Stage::Sense => {
                self.sensed(value);
                Stage::Sense
            }
            same => same,
        };
    }

    fn next_group(&self) -> Stage {
        if self.node < self.end { Stage::GroupKind } else { Stage::NoSound }
    }

    /// What to ask about this widget after `done`, or else the next widget.
    fn after(&mut self, done: Stage) -> Stage {
        let widget = &self.widgets[self.node as usize % WIDGETS];
        let own_amp = widget.has(OWN_AMP);
        let open = |stage: Stage| stage as u32 > done as u32;
        if open(Stage::Formats) && widget.kind() <= RECORDER && widget.has(OWN_FORMATS) {
            Stage::Formats
        } else if open(Stage::AmpIn) && own_amp && widget.has(HAS_AMP_IN) {
            Stage::AmpIn
        } else if open(Stage::AmpOut) && own_amp && widget.has(HAS_AMP_OUT) {
            Stage::AmpOut
        } else if open(Stage::Pin) && widget.kind() == PIN_WIDGET {
            Stage::Pin
        } else if open(Stage::FeedCount) && widget.has(HAS_FEEDS) {
            Stage::FeedCount
        } else {
            self.node += 1;
            if self.node < self.end { Stage::About } else { self.plan() }
        }
    }

    /// One answer holds four feeds, or two long ones. The top bit of each means
    /// "and everything from the one before up to here".
    fn add_feeds(&mut self, value: u32) {
        let (count, bits) = if self.feeds_long { (2, 16) } else { (4, 8) };
        let widget = &mut self.widgets[self.node as usize % WIDGETS];
        for i in 0..count {
            if self.feeds_left == 0 {
                break;
            }
            self.feeds_left -= 1;
            self.hop += 1;
            let entry = value >> (i * bits) & ((1 << bits) - 1);
            let last = entry & !(1 << (bits - 1));
            let mut first = last;
            if entry != last && widget.feed_count > 0 {
                first = widget.feeds[widget.feed_count as usize - 1] as u32 + 1;
            }
            // No further than the feeds we have room for.
            for feed in first..=last {
                if widget.feed_count as usize == FEEDS {
                    self.feeds_left = 0;
                    return;
                }
                // A number that cannot be right still needs its place in line.
                widget.feeds[widget.feed_count as usize] = if feed < 128 { feed as u8 } else { 0 };
                widget.feed_count += 1;
            }
        }
    }

    /// Looks for a way through for every output and input worth having.
    fn plan(&mut self) -> Stage {
        let mut at = 0;
        for purpose in [Use::Headphones, Use::LineOut, Use::Speakers] {
            for pin in 1..WIDGETS {
                if at < OUTPUTS && self.widgets[pin].used_for() == purpose {
                    let route = self.find(pin, 0);
                    if route.len > 0 {
                        self.keep(at, purpose, route);
                        at += 1;
                    }
                }
            }
        }
        if at == 0 {
            return Stage::NoSound;
        }
        at = OUTPUTS;
        for purpose in [Use::Microphone, Use::InnerMicrophone, Use::LineIn] {
            for pin in 1..WIDGETS {
                if at == ROUTES || self.widgets[pin].used_for() != purpose {
                    continue;
                }
                for converter in 1..WIDGETS {
                    let widget = &self.widgets[converter];
                    if widget.kind() != RECORDER || !widget.can_convert() {
                        continue;
                    }
                    let route = self.find(converter, pin);
                    if route.len > 0 {
                        self.keep(at, purpose, route);
                        at += 1;
                        break;
                    }
                }
            }
        }
        self.changed = true;
        self.route = 0;
        Stage::Sense
    }

    /// The shortest way from one widget to a pin, or to any converter that
    /// plays if `goal` is 0. The length is 0 if there is none.
    fn find(&self, start: usize, goal: usize) -> Route {
        let (mut from, mut pick, mut line) = ([NONE; WIDGETS], [NONE; WIDGETS], [0u8; WIDGETS]);
        let (mut next, mut len) = (0, 1);
        line[0] = start as u8;
        from[start] = 0;
        while next < len {
            let node = line[next] as usize;
            next += 1;
            let widget = &self.widgets[node];
            let found = if goal == 0 {
                widget.kind() == PLAYER && widget.can_convert()
            } else {
                node == goal
            };
            if found {
                return self.trace(start, node, &from, &pick);
            }
            let between = matches!(widget.kind(), MIXER | SELECTOR);
            if node != start && !between {
                continue;
            }
            for index in 0..widget.feed_count as usize {
                // Another output may have picked its feed here already.
                let free = widget.chosen == NONE || widget.chosen == index as u8;
                let feed = widget.feeds[index] as usize % WIDGETS;
                if feed == 0 || from[feed] != NONE || !free {
                    continue;
                }
                // Recording must not change what an output depends on.
                if goal != 0 && self.widgets[feed].chosen != NONE {
                    continue;
                }
                (from[feed], pick[feed]) = (node as u8, index as u8);
                line[len] = feed as u8;
                len += 1;
            }
        }
        NO_ROUTE
    }

    fn trace(&self, start: usize, end: usize, from: &[u8; 128], pick: &[u8; 128]) -> Route {
        let mut route = NO_ROUTE;
        let (mut node, mut len) = (end, 1);
        while node != start {
            node = from[node] as usize;
            len += 1;
            if len > HOPS {
                return NO_ROUTE;
            }
        }
        (node, route.len) = (end, len as u8);
        for hop in (0..len).rev() {
            route.nodes[hop] = node as u8;
            if hop > 0 {
                route.picks[hop - 1] = pick[node];
                node = from[node] as usize;
            }
        }
        route
    }

    fn keep(&mut self, at: usize, purpose: Use, mut route: Route) {
        route.purpose = purpose;
        for hop in 0..route.len as usize {
            let node = route.nodes[hop] as usize;
            let widget = &mut self.widgets[node];
            let amp = widget.amp(route.picks[hop]);
            // The volume as close to the converter as possible: outputs that
            // share a converter then also share their volume.
            // One that can only make it louder is no use.
            if amp.unchanged() > 0 && at < OUTPUTS {
                route.volume_at = hop as u8;
            }
            if amp.can_mute() && route.mute_at == NONE {
                route.mute_at = hop as u8;
            }
            if at < OUTPUTS {
                widget.chosen = if route.picks[hop] == NONE { 0 } else { route.picks[hop] };
            }
        }
        self.routes[at] = route;
    }

    /// Moves on to the next jack and asks whether something is plugged in.
    fn sense(&mut self) {
        while (self.route as usize) < ROUTES {
            let index = self.route as usize;
            let pin = self.routes[index].pin();
            let widget = &self.widgets[pin];
            if self.routes[index].len > 0 && widget.can_sense() {
                if widget.pin & PIN_NEEDS_CHECK != 0 {
                    self.push(pin as u32, CHECK_PLUG);
                }
                self.push(pin as u32, GET_PLUGGED);
                self.asked = true;
                return;
            }
            // Built in, or we cannot know: treat it as always there.
            self.routes[index].plugged = self.routes[index].len > 0;
            self.route += 1;
        }
        self.stage = Stage::Ready;
    }

    fn sensed(&mut self, value: u32) {
        let route = &mut self.routes[self.route as usize % ROUTES];
        let plugged = value >> 31 != 0;
        self.changed |= route.plugged != plugged;
        route.plugged = plugged;
        self.route += 1;
    }

    /// Orders for the next hop, or for the end of a route.
    fn apply(&mut self) {
        let index = self.route as usize;
        if index >= ROUTES {
            self.stage = Stage::Ready;
            return;
        }
        let (route, active) = (self.routes[index], self.is_active(index));
        // Outputs are set up from the start. An input is only once it is used,
        // because inputs may share a converter.
        let wanted = index < OUTPUTS || (active && self.recording);
        if wanted && !route.ready && self.hop < route.len as u32 {
            self.set_up(&route, index, self.hop as usize);
            self.hop += 1;
            return;
        }
        if route.len > 0 && (wanted || route.ready) {
            self.finish(&route, index, active);
        }
        self.routes[index].ready = wanted;
        (self.route, self.hop) = (self.route + 1, 0);
    }

    fn set_up(&mut self, route: &Route, index: usize, hop: usize) {
        let node = route.nodes[hop] as u32;
        let widget = self.widgets[node as usize % WIDGETS];
        let pick = route.picks[hop] as u32;
        if widget.has(HAS_POWER) {
            self.push(node, SET_POWER_ON);
        }
        match widget.kind() {
            PLAYER | RECORDER => {
                let stream = if index < OUTPUTS { PLAY_STREAM } else { RECORD_STREAM };
                self.push(node, SET_FORMAT | FORMAT);
                self.push(node, SET_STREAM | stream << 4);
            }
            PIN_WIDGET if widget.pin & PIN_SPEAKER_AMP != 0 => {
                self.push(node, SET_SPEAKER_AMP | 1 << 1);
            }
            _ => {}
        }
        if widget.kind() != MIXER && widget.feed_count > 1 && pick < FEEDS as u32 {
            self.push(node, SET_FEED | pick);
        }
        if widget.has(HAS_AMP_OUT) {
            let amp = Amp { about: widget.amp_out, order: SET_AMP | AMP_OUT_BOTH };
            self.push(node, amp.order | amp.unchanged());
        }
        if widget.has(HAS_AMP_IN) {
            let amp = Amp { about: widget.amp_in, order: widget.amp_in_order(route.picks[hop]) };
            self.push(node, amp.order | amp.unchanged());
            if widget.kind() == MIXER {
                // It joins everything that feeds it, so silence the others.
                for feed in 0..widget.feed_count as u32 {
                    if feed != pick {
                        self.push(node, SET_AMP | AMP_IN_BOTH | feed << 8 | MUTE);
                    }
                }
            }
        }
    }

    /// The volume, and whether sound may pass at all.
    fn finish(&mut self, route: &Route, index: usize, active: bool) {
        let pin = self.widgets[route.pin()];
        let order = if index < OUTPUTS {
            self.set_level(route);
            let cut_off = self.muted && route.mute_at == NONE;
            match active && !cut_off {
                true if pin.pin & PIN_HEADPHONE_AMP != 0 => ORDER_OUT | ORDER_HEADPHONE,
                true => ORDER_OUT,
                false => 0,
            }
        } else if active && self.recording {
            // Microphones need a small voltage: 80% of the supply, or else 50%.
            match route.purpose {
                Use::LineIn => ORDER_IN,
                _ if pin.pin & 1 << 12 != 0 => ORDER_IN | 4,
                _ if pin.pin & 1 << 9 != 0 => ORDER_IN | 1,
                _ => ORDER_IN,
            }
        } else {
            let used = (OUTPUTS..ROUTES).any(|other| {
                let same = self.routes[other].nodes[0] == route.nodes[0];
                same && self.recording && self.is_active(other)
            });
            if !used {
                self.push(route.nodes[0] as u32, SET_STREAM);
            }
            0
        };
        self.push(route.pin() as u32, SET_PIN | order);
    }

    fn set_level(&mut self, route: &Route) {
        for hop in 0..route.len as usize {
            let at = hop as u8;
            if at != route.volume_at && at != route.mute_at {
                continue;
            }
            let node = route.nodes[hop];
            let amp = self.widgets[node as usize % WIDGETS].amp(route.picks[hop]);
            let quieter = if at == route.volume_at { self.quieter } else { 0 };
            let mute = if self.muted && amp.can_mute() { MUTE } else { 0 };
            self.push(node as u32, amp.order | amp.quieter(quieter) | mute);
        }
    }
}

impl Default for Codec {
    fn default() -> Self {
        Self::new()
    }
}

impl Route {
    /// The jack or speaker: the first widget of an output, the last of an input.
    fn pin(&self) -> usize {
        let input = self.purpose as u32 >= Use::LineIn as u32;
        let hop = if input { (self.len as usize).saturating_sub(1) } else { 0 };
        self.nodes[hop % HOPS] as usize % WIDGETS
    }
}

/// An amplifier: what it can do, and the order that sets it.
struct Amp {
    about: u32,
    order: u32,
}

impl Amp {
    fn steps(&self) -> u32 {
        self.about >> 8 & 0x7f
    }

    fn can_mute(&self) -> bool {
        self.about >> 31 != 0
    }

    /// The setting that makes sound neither louder nor quieter.
    fn unchanged(&self) -> u32 {
        (self.about & 0x7f).min(self.steps())
    }

    /// The setting nearest to this many quarters of a decibel quieter.
    fn quieter(&self, quarters: u32) -> u32 {
        let size = (self.about >> 16 & 0x7f) + 1;
        self.unchanged().saturating_sub(quarters.saturating_add(size / 2) / size)
    }
}

/// The first widget in a group and the one after the last, from one answer.
fn span(value: u32) -> (u32, u32) {
    let (start, count) = ((value >> 16 & 0xff).max(1), value & 0xff);
    (start, (start + count).min(WIDGETS as u32))
}
