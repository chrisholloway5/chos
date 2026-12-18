//! `zip`, `unzip` and `tar`. The work itself is done in [`crate::pack`].

use crate::files::{Error, FILE, FOLDER, Id, PATH_TEXT};
use crate::help;
use crate::pack::{Aim, Kind, Step, What};
use crate::shell::{NO_WORD, Shell, World};
use crate::text::{Text, find_byte, is_separator, same, same_word};

// What these commands keep in `phase`.
const STARTING: u32 = 0;
const MAKING: u32 = 1;
const OPENING: u32 = 2;

/// How many of the names that were asked for can be followed. Others still work, but there
/// is no message if they are not in there.
const FOLLOWED: u32 = 64;

impl Shell {
    pub(super) fn packing(&mut self, s: usize, w: &mut World) {
        if self.stages[s].phase != STARTING {
            return self.packing_step(s, w);
        }
        if self.packer_user != 0 {
            self.complain(s, w, NO_WORD, b"Only one of these can run at a time.");
            return self.finish(s, w, 2);
        }
        let started = match self.stages[s].command {
            help::ZIP => self.start_zip(s, w),
            help::UNZIP => self.start_unzip(s, w),
            _ => self.start_tar(s, w),
        };
        if started {
            self.packer_user = s as u32 + 1;
        } else {
            self.finish(s, w, 1);
        }
    }

    /// Frees the packer for the next command.
    fn end_packing(&mut self, s: usize, w: &mut World, status: u32) {
        self.packer_user = 0;
        self.stages[s].made = Id::NONE;
        if status == 0 { self.finish_as_is(s, w) } else { self.finish(s, w, status) }
    }

    // ---- Starting ----

    fn start_zip(&mut self, s: usize, w: &mut World) -> bool {
        self.stages[s].to = self.folder;
        let word = self.next_operand(s);
        self.start_making(s, w, word, Kind::Zip)
    }

    /// Creates the archive that `word` names.
    fn start_making(&mut self, s: usize, w: &mut World, word: u32, kind: Kind) -> bool {
        let path = self.words.get(word);
        let place = match w.files.locate(self.who, self.folder, path) {
            Ok(place) => place,
            Err(error) => {
                self.complain(s, w, word, error.text());
                return false;
            }
        };
        let name = &mut self.stages[s].name;
        name.set(place.name(path));
        // `zip work folder` makes `work.zip`.
        if kind == Kind::Zip && find_byte(name.bytes(), b'.') == name.len() {
            name.add(b".zip");
        }
        match w.files.create(self.who, place.folder, name.bytes(), FILE) {
            Ok(id) => {
                self.stages[s].top = id;
                self.packer.make(self.who, w.system.zone, id, kind);
                self.phase(s, MAKING);
                true
            }
            Err(Error::Exists) => {
                let text = b"Something with this name is already there. Delete it first.";
                self.complain(s, w, word, text);
                false
            }
            Err(error) => {
                self.complain(s, w, word, error.text());
                false
            }
        }
    }

    fn start_unzip(&mut self, s: usize, w: &mut World) -> bool {
        let word = self.next_operand(s);
        let into = self.stages[s].extra_word;
        let aim = if self.has(s, b'l') { Aim::List } else { Aim::All };
        let replace = self.has(s, b'o');
        self.start_opening(s, w, word, into, aim, replace)
    }

    fn start_opening(
        &mut self,
        s: usize,
        w: &mut World,
        word: u32,
        into: u32,
        aim: Aim,
        replace: bool,
    ) -> bool {
        let id = match self.find(w, word) {
            // `unzip work` opens `work.zip`.
            Err(Error::NotFound) => {
                self.row.set(self.words.get(word));
                self.row.add(b".zip");
                let found = w.files.find(self.who, self.folder, self.row.bytes());
                self.row.clear();
                found
            }
            found => found,
        };
        let id = match id {
            Ok(id) => id,
            Err(error) => {
                self.complain(s, w, word, error.text());
                return false;
            }
        };
        let folder = if aim == Aim::List { Ok(self.folder) } else { self.folder_for(w, into) };
        let folder = match folder {
            Ok(folder) => folder,
            Err(error) => {
                self.complain(s, w, into, error.text());
                return false;
            }
        };
        // Some of it, if there are more names after the first.
        let some = self.operands(s) > (self.stages[s].command == help::UNZIP) as u32;
        self.stages[s].counts[0] = some as u64;
        let aim = if aim == Aim::All && some { Aim::Some } else { aim };
        let zone = w.system.zone;
        match self.packer.open(w.files, self.who, zone, id, folder, aim, replace) {
            Ok(()) => {
                self.stages[s].counts[1] = (aim == Aim::List) as u64;
                self.phase(s, OPENING);
                true
            }
            Err(error) => {
                self.complain(s, w, word, error.text());
                false
            }
        }
    }

    /// The folder to unpack to. It is made if it is not there.
    fn folder_for(&mut self, w: &mut World, word: u32) -> Result<Id, Error> {
        if word == NO_WORD {
            return Ok(self.folder);
        }
        self.add_path_work(word);
        let path = self.words.get(word);
        let place = w.files.locate(self.who, self.folder, path)?;
        if !place.found.exists() {
            return w.files.create(self.who, place.folder, place.name(path), FOLDER);
        }
        if w.files.is_folder(place.found) { Ok(place.found) } else { Err(Error::NotFolder) }
    }

    fn start_tar(&mut self, s: usize, w: &mut World) -> bool {
        let (make, take, list) = (self.has(s, b'c'), self.has(s, b'x'), self.has(s, b't'));
        if make as u32 + take as u32 + list as u32 != 1 {
            let text = b"Say what to do: tar -c packs, tar -x unpacks and tar -t shows a list.";
            self.complain(s, w, NO_WORD, text);
            return false;
        }
        let word = self.stages[s].word;
        if word == NO_WORD {
            let text = b"Name the tar file after -f, such as tar -xf work.tar.";
            self.complain(s, w, NO_WORD, text);
            return false;
        }
        let into = self.stages[s].extra_word;
        if !make {
            let aim = if list { Aim::List } else { Aim::All };
            return self.start_opening(s, w, word, into, aim, !self.has(s, b'k'));
        }
        if self.operands(s) == 0 {
            self.complain(s, w, NO_WORD, b"Name the files and folders to pack.");
            return false;
        }
        self.stages[s].to = self.folder;
        if into != NO_WORD {
            match self.find(w, into) {
                Ok(id) => self.stages[s].to = id,
                Err(error) => {
                    self.complain(s, w, into, error.text());
                    return false;
                }
            }
        }
        // A name such as `work.tar.gz` promises that it is packed.
        let name = self.words.get(word);
        let packed = self.has(s, b'z') || ends_with(name, b".gz") || ends_with(name, b".tgz");
        self.start_making(s, w, word, if packed { Kind::TarGz } else { Kind::Tar })
    }

    // ---- Working ----

    fn packing_step(&mut self, s: usize, w: &mut World) {
        let step = self.packer.step(w.files);
        self.spent += self.packer.cost;
        match step.what {
            What::Busy => {}
            What::Wants => self.give_next(s, w),
            What::Found => self.choose(s, w),
            What::Made => {
                let tar = self.stages[s].command == help::TAR;
                if self.has(s, b'v') || !tar && !self.has(s, b'q') {
                    self.row.add(self.packer.name.bytes());
                    self.row.push(b'\n');
                    self.send(s, w);
                }
            }
            What::Trouble => self.complain_packed(s, w, step),
            What::Failed => {
                self.complain(s, w, NO_WORD, step.why);
                self.end_packing(s, w, 1);
            }
            What::Done => self.packing_done(s, w),
        }
    }

    /// The next file or folder to pack.
    fn give_next(&mut self, s: usize, w: &mut World) {
        let word = self.next_operand(s);
        if word == NO_WORD {
            if self.packer.files + self.packer.folders == 0 {
                self.complain(s, w, NO_WORD, b"There is nothing to pack, so nothing was made.");
                self.packer.stop(w.files);
                return self.end_packing(s, w, 1);
            }
            return self.packer.end();
        }
        let path = self.words.get(word);
        match w.files.find(self.who, self.stages[s].to, path) {
            Ok(id) => {
                let mut name = Text::<PATH_TEXT>::new();
                name_inside(path, &mut name);
                self.packer.add(id, name.bytes());
            }
            Err(error) => self.complain(s, w, word, error.text()),
        }
    }

    /// Decides about a file or folder that was found in the archive.
    fn choose(&mut self, s: usize, w: &mut World) {
        if self.stages[s].counts[0] != 0 {
            let mut wanted = false;
            let mut number = 0;
            let mut word = self.stages[s].next_word;
            while word < self.stages[s].last {
                if self.words.marks[word as usize] == 0 {
                    if self.packer.is_called(self.words.get(word)) {
                        wanted = true;
                        if number < FOLLOWED {
                            self.stages[s].counts[2] |= 1 << number;
                        }
                    }
                    number += 1;
                }
                word += 1;
            }
            self.spent += number;
            if !wanted {
                return self.packer.skip();
            }
        }
        if self.stages[s].counts[1] == 0 {
            return self.packer.accept();
        }
        // Only a list.
        if self.stages[s].command == help::UNZIP || self.has(s, b'v') {
            if self.packer.is_folder != 0 {
                self.row.add(b"         <DIR>  ");
            } else {
                self.row.grouped(self.packer.length as u64, 14);
                self.row.add(b"  ");
            }
            self.add_time(w, self.packer.time);
            self.row.add(b"  ");
        }
        self.row.add(self.packer.name.bytes());
        if self.packer.is_folder != 0 {
            self.row.push(b'/');
        }
        self.row.push(b'\n');
        self.packer.skip();
        self.send(s, w);
    }

    fn packing_done(&mut self, s: usize, w: &mut World) {
        if self.stages[s].phase == OPENING && self.stages[s].counts[0] != 0 {
            // Say which of the names were not there, one for each turn.
            let number = self.stages[s].counts[3];
            self.stages[s].counts[3] += 1;
            let word = self.next_operand(s);
            if word != NO_WORD {
                if number < FOLLOWED as u64 && self.stages[s].counts[2] >> number & 1 == 0 {
                    self.complain(s, w, word, b"There is nothing with this name in it.");
                }
                return;
            }
        }
        self.end_packing(s, w, 0);
    }

    /// Shows what went wrong with the file or folder that the packer was working on.
    fn complain_packed(&mut self, s: usize, w: &mut World, step: Step) {
        let mut text = Text::<700>::new();
        text.add(self.packer.name.bytes());
        text.add(b": ");
        text.add(step.why);
        self.complain(s, w, NO_WORD, text.bytes());
    }
}

/// What something is called in an archive: the path as it was typed, with `/` between its
/// parts, and without anything that leads to the top or out of the folder.
fn name_inside(path: &[u8], out: &mut Text<PATH_TEXT>) {
    let mut at = if path.len() > 1 && path[1] == b':' { 2 } else { 0 };
    while at < path.len() {
        let mut end = at;
        while end < path.len() && !is_separator(path[end]) {
            end += 1;
        }
        let part = &path[at..end];
        at = end + 1;
        if same(part, b"..") {
            out.clear();
        } else if !part.is_empty() && !same(part, b".") {
            if !out.is_empty() {
                out.push(b'/');
            }
            out.add(part);
        }
    }
}

fn ends_with(name: &[u8], end: &[u8]) -> bool {
    name.len() > end.len() && same_word(&name[name.len() - end.len()..], end)
}
