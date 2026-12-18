//! Commands that the shell cannot do itself, such as `systemctl`. It hands the whole line to
//! the desktop, which has the services, and shows the answer.

use crate::commands::PIECE;
use crate::files::{Id, Who};
use crate::shell::{NO_WORD, Shell, World};
use crate::text::{Text, find_byte};

/// The longest line, with its quotes.
pub const ORDER: usize = 512;
/// Room for the longest answer.
pub const ANSWER: usize = 16 * 1024;

/// Nobody is asking.
pub const FREE: u32 = 0;
/// The desktop has to answer. It fills in `code`, `follow` and `answer`.
pub const ASKED: u32 = 1;
/// The answer is there. Whoever asked reads it, and makes this free again.
pub const ANSWERED: u32 = 2;

/// One question at a time, for all command lines together.
#[repr(C)]
pub struct Request {
    pub state: u32,
    /// How the command went. 0 means it worked.
    pub code: u32,
    /// Goes up with every question, so that each command line knows its own.
    pub ticket: u64,
    /// For a command that goes on, such as `journalctl -f`: what it has shown already.
    pub after: u64,
    /// Not 0 if it goes on. Then this is the next `after`.
    pub follow: u64,
    pub who: Who,
    pub folder: Id,
    /// The desktop counts here for how long nobody looked at the answer. If whoever asked was
    /// stopped, nobody ever will, and the desktop makes this free.
    pub unseen: u64,
    pub line: Text<ORDER>,
    pub answer: Text<ANSWER>,
}

impl Shell {
    /// The words of a command as one line again. False if it is too long.
    fn write_order(&mut self, s: usize, w: &mut World) -> bool {
        let line = &mut w.system.request.line;
        line.set(self.words.get(self.stages[s].name_word));
        loop {
            let word = self.next_operand(s);
            if word == NO_WORD {
                return line.room() > 0;
            }
            let text = self.words.get(word);
            let quotes = text.is_empty() || find_byte(text, b' ') < text.len();
            line.push(b' ');
            if quotes {
                line.push(b'"');
            }
            let mut i = 0;
            while i < text.len() {
                // Two quotes stand for one.
                if text[i] == b'"' {
                    line.push(b'"');
                }
                line.push(text[i]);
                i += 1;
            }
            if quotes {
                line.push(b'"');
            }
        }
    }

    /// Asks the desktop, waits for the answer and shows it, piece by piece.
    pub(crate) fn order(&mut self, s: usize, w: &mut World) {
        /// How often to look before giving up.
        const PATIENCE: u64 = 1000;
        const ASK: u32 = 0;
        const WAIT: u32 = 1;
        const SHOW: u32 = 2;
        // What `counts` is used for here.
        const TICKET: usize = 0;
        const TRIES: usize = 1;
        const SHOWN: usize = 2;
        const AFTER: usize = 3;

        let now = w.system.now;
        let request = &mut w.system.request;
        match self.stages[s].phase {
            ASK => {
                if request.state != FREE {
                    return self.wait_for_desktop(s, w, TRIES, PATIENCE);
                }
                self.stages[s].next_word = self.stages[s].name_word + 1;
                if !self.write_order(s, w) {
                    self.complain(s, w, NO_WORD, b"This line is too long.");
                    return self.finish(s, w, 2);
                }
                let request = &mut w.system.request;
                request.ticket += 1;
                request.who = self.who;
                request.folder = self.folder;
                request.after = self.stages[s].counts[AFTER];
                request.state = ASKED;
                self.stages[s].counts[TICKET] = request.ticket;
                self.stages[s].counts[TRIES] = 0;
                self.stages[s].counts[SHOWN] = 0;
                self.stages[s].phase = WAIT;
                // The desktop answers after this step.
                self.waits = 1;
            }
            WAIT if request.state != ANSWERED => {
                self.wait_for_desktop(s, w, TRIES, PATIENCE);
            }
            WAIT => self.stages[s].phase = SHOW,
            SHOW => {
                if request.ticket != self.stages[s].counts[TICKET] {
                    self.complain(s, w, NO_WORD, b"This took too long, so the rest is lost.");
                    return self.finish(s, w, 1);
                }
                request.unseen = 0;
                let from = self.stages[s].counts[SHOWN] as usize;
                let told = request.answer.bytes();
                if from < told.len() {
                    let mut end = from + find_byte(&told[from..], b'\n') + 1;
                    end = end.min(told.len()).min(from + PIECE);
                    self.row.add(&told[from..end]);
                    self.stages[s].counts[SHOWN] = end as u64;
                    return self.send(s, w);
                }
                request.state = FREE;
                if request.follow == 0 {
                    let code = request.code;
                    return self.finish(s, w, code);
                }
                // There may be more next second.
                self.stages[s].counts[AFTER] = request.follow;
                self.stages[s].offset = now as u32;
                self.stages[s].phase = SHOW + 1;
            }
            _ => {
                self.waits = 1;
                if self.stages[s].offset != now as u32 {
                    self.stages[s].phase = ASK;
                }
            }
        }
    }

    fn wait_for_desktop(&mut self, s: usize, w: &mut World, tries: usize, patience: u64) {
        self.waits = 1;
        self.stages[s].counts[tries] += 1;
        if self.stages[s].counts[tries] > patience {
            self.complain(s, w, NO_WORD, b"Nothing here can answer this.");
            self.finish(s, w, 1);
        }
    }
}
