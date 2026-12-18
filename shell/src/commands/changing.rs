//! Commands that make, change, move and delete files and folders.

use super::PIECE;
use crate::files::{Error, FILE, FOLDER, Id, PASS, Style};
use crate::help;
use crate::shell::{NO_WORD, Shell, World, read_mode};
use crate::text::{find_byte, is_separator, same_word};

impl Shell {
    // ---- Making, moving and deleting ----

    /// Makes one folder of a path for each turn.
    pub(super) fn mkdir(&mut self, s: usize, w: &mut World) {
        let parents = self.has(s, b'p') || self.stages[s].windows != 0;
        if self.stages[s].word == NO_WORD {
            let word = self.next_operand(s);
            if word == NO_WORD {
                return self.finish_as_is(s, w);
            }
            self.stages[s].word = word;
            self.stages[s].offset = 0;
        }
        let word = self.stages[s].word;
        let path = self.words.get(word);
        // Go to the end of the next part of the path.
        let mut end = self.stages[s].offset as usize;
        while end < path.len() && is_separator(path[end]) {
            end += 1;
        }
        while end < path.len() && (!parents || !is_separator(path[end])) {
            end += 1;
        }
        let mut rest = end;
        while rest < path.len() && is_separator(path[rest]) {
            rest += 1;
        }
        let last = rest == path.len();
        let result = match w.files.locate(self.who, self.folder, &path[..end]) {
            Ok(place) if place.found.exists() => {
                if !w.files.is_folder(place.found) {
                    Err(if last { Error::Exists } else { Error::NotFolder })
                } else if last && !self.has(s, b'p') {
                    Err(Error::Exists)
                } else {
                    Ok(())
                }
            }
            Ok(place) => {
                let name = place.name(&path[..end]);
                w.files.create(self.who, place.folder, name, FOLDER).map(|_| ())
            }
            Err(error) => Err(error),
        };
        self.stages[s].offset = end as u32;
        if let Err(error) = result {
            self.complain(s, w, word, error.text());
            self.stages[s].word = NO_WORD;
        } else if last {
            self.stages[s].word = NO_WORD;
        }
    }

    pub(super) fn touch(&mut self, s: usize, w: &mut World) {
        let word = self.next_operand(s);
        if word == NO_WORD {
            return self.finish_as_is(s, w);
        }
        let path = self.words.get(word);
        let result = match w.files.locate(self.who, self.folder, path) {
            Ok(place) if place.found.exists() => w.files.touch(self.who, place.found),
            Ok(place) if place.slash != 0 => Err(Error::NotFound),
            Ok(place) => w.files.create(self.who, place.folder, place.name(path), FILE).map(|_| ()),
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            self.complain(s, w, word, error.text());
        }
    }

    /// Checks that something can be deleted without pulling the floor from under us.
    fn check_free(&self, w: &World, id: Id) -> Result<(), &'static [u8]> {
        if id == Id::TOP {
            return Err(b"This is the top folder. It cannot be deleted.");
        }
        if w.files.is_inside(self.folder, id) {
            return Err(b"You are in this folder. Go to another one first.");
        }
        Ok(())
    }

    pub(super) fn rm(&mut self, s: usize, w: &mut World) {
        if self.stages[s].phase == 1 {
            let done = self.delete_step(s, w);
            if done {
                self.phase(s, 0);
            }
            return;
        }
        let word = self.next_operand(s);
        if word == NO_WORD {
            return self.finish_as_is(s, w);
        }
        self.stages[s].word = word;
        let only_folders = self.stages[s].command == help::RMDIR;
        let deep = self.has(s, b'r') || self.has(s, b'R');
        let id = match self.find(w, word) {
            Ok(id) => id,
            Err(Error::NotFound) if self.has(s, b'f') => return,
            Err(error) => return self.complain(s, w, word, error.text()),
        };
        let folder = w.files.is_folder(id);
        if only_folders && !folder {
            return self.complain(s, w, word, Error::NotFolder.text());
        }
        if folder && !only_folders && !deep {
            let text = b"This is a folder. To delete it with everything in it, use rm -r or rd /s.";
            return self.complain(s, w, word, text);
        }
        if let Err(text) = self.check_free(w, id) {
            return self.complain(s, w, word, text);
        }
        if deep {
            self.stages[s].top = id;
            self.stages[s].at = id;
            self.phase(s, 1);
        } else if let Err(error) = w.files.remove(self.who, id) {
            self.complain(s, w, word, error.text());
        }
    }

    /// Goes down to something without anything in it, deletes that, and goes back up.
    /// Returns true when `top` is gone, or after the first thing that cannot be deleted.
    fn delete_step(&mut self, s: usize, w: &mut World) -> bool {
        let (top, at) = (self.stages[s].top, self.stages[s].at);
        let mut result = Ok(());
        if w.files.is_folder(at) {
            match w.files.first(self.who, at) {
                Ok(child) if child.exists() => {
                    self.stages[s].at = child;
                    return false;
                }
                Ok(_) => {}
                // An empty folder can be deleted without being able to look inside.
                Err(error) => result = Err(error),
            }
        }
        let parent = w.files.parent(at).unwrap_or(Id::NONE);
        match w.files.remove(self.who, at) {
            Ok(()) if at == top => return true,
            Ok(()) => {
                self.stages[s].at = parent;
                return false;
            }
            Err(error) if result.is_ok() => result = Err(error),
            Err(_) => {}
        }
        if let Err(error) = result {
            self.complain_about(s, w, at, error.text());
        }
        true
    }

    /// Works out where something goes when it is copied or moved to `word`. The folder
    /// is returned and the name is put in `name`.
    fn target(&mut self, s: usize, w: &World, from: Id, word: u32) -> Result<Id, Error> {
        self.add_path_work(word);
        let path = self.words.get(word);
        let place = w.files.locate(self.who, self.folder, path)?;
        if w.files.is_folder(place.found) {
            self.stages[s].name.set(w.files.name(from));
            return Ok(place.found);
        }
        if self.operands(s) > 2 || place.slash != 0 {
            return Err(if place.found.exists() { Error::NotFolder } else { Error::NotFound });
        }
        // If the name is too long, what fits here is still too long to be accepted.
        self.stages[s].name.set(place.name(path));
        Ok(place.folder)
    }

    /// For -v: puts where something was in `row`. [`Shell::show_pair`] does the rest.
    fn add_old_path(&mut self, w: &World, id: Id) {
        if w.files.path(id, Style::Linux, &mut self.path).is_ok() {
            self.row.add(self.path.bytes());
        }
    }

    fn show_pair(&mut self, s: usize, w: &mut World, to: Id) {
        self.row.add(b" -> ");
        if w.files.path(to, Style::Linux, &mut self.path).is_ok() {
            self.row.add(self.path.bytes());
        }
        self.row.push(b'\n');
        self.send(s, w);
    }

    pub(super) fn mv(&mut self, s: usize, w: &mut World) {
        let last = self.last_operand(s);
        let word = self.next_operand(s);
        if word == last {
            return self.finish_as_is(s, w);
        }
        let windows = self.stages[s].windows != 0;
        let replace = !self.has(s, b'n') && (!windows || self.has(s, b'y'));
        let id = match self.find(w, word) {
            Ok(id) => id,
            Err(error) => return self.complain(s, w, word, error.text()),
        };
        let folder = match self.target(s, w, id, last) {
            Ok(folder) => folder,
            Err(error) => return self.complain(s, w, last, error.text()),
        };
        let show = self.has(s, b'v');
        if show {
            self.add_old_path(w, id);
        }
        let name = self.stages[s].name.bytes();
        let result = w.files.move_to(self.who, id, folder, name, replace);
        if result.is_ok() && show {
            return self.show_pair(s, w, id);
        }
        self.row.clear();
        match result {
            Ok(()) => {}
            Err(Error::Exists) if self.has(s, b'n') => {}
            Err(Error::Exists) if windows => {
                let text = b"Something with this name is already there. Add /y to replace it.";
                self.complain(s, w, word, text);
            }
            Err(error) => self.complain(s, w, word, error.text()),
        }
    }

    /// `ren name newname`, or `ren *.txt *.bak`.
    pub(super) fn ren(&mut self, s: usize, w: &mut World) {
        let last = self.last_operand(s);
        let word = self.next_operand(s);
        if word == last {
            return self.finish_as_is(s, w);
        }
        let new = self.words.get(last);
        if find_byte(new, b'/') < new.len() || find_byte(new, b'\\') < new.len() {
            self.complain(
                s,
                w,
                last,
                b"The new name cannot have a folder in it. Use move for that.",
            );
            return self.finish(s, w, 1);
        }
        // `*.bak` keeps the first part of the name and changes the ending.
        let ending = new.len() > 2 && new[0] == b'*' && new[1] == b'.';
        if !ending && self.operands(s) > 2 {
            self.complain(s, w, last, b"Several names need a new ending, such as *.bak.");
            return self.finish(s, w, 1);
        }
        let id = match self.find(w, word) {
            Ok(id) => id,
            Err(error) => return self.complain(s, w, word, error.text()),
        };
        let name = &mut self.stages[s].name;
        if ending {
            let old = w.files.name(id);
            // The last dot starts the ending, unless it is the first letter.
            let mut keep = old.len();
            while keep > 1 && old[keep - 1] != b'.' {
                keep -= 1;
            }
            let keep = if keep > 1 { keep - 1 } else { old.len() };
            name.set(&old[..keep]);
            name.add(&new[1..]);
        } else {
            name.set(new);
        }
        let result = match w.files.parent(id) {
            Ok(folder) => w.files.move_to(self.who, id, folder, name.bytes(), false),
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            self.complain(s, w, word, error.text());
        }
    }

    /// Copies. `at` is what is being copied, and `to` the folder it goes into.
    pub(super) fn cp(&mut self, s: usize, w: &mut World) {
        match self.stages[s].phase {
            0 => self.cp_next(s, w),
            1 => self.cp_start(s, w),
            2 => self.cp_contents(s, w),
            // Go to the next thing in the folder, or back up.
            _ => {
                let (top, at) = (self.stages[s].top, self.stages[s].at);
                if at == top {
                    return self.phase(s, 0);
                }
                match w.files.next(at) {
                    Ok(next) if next.exists() => {
                        self.stages[s].at = next;
                        self.stages[s].name.set(w.files.name(next));
                        self.phase(s, 1);
                    }
                    Ok(_) => {
                        self.stages[s].at = w.files.parent(at).unwrap_or(top);
                        let to = self.stages[s].to;
                        self.stages[s].to = w.files.parent(to).unwrap_or(to);
                    }
                    Err(error) => {
                        self.complain(s, w, NO_WORD, error.text());
                        self.phase(s, 0);
                    }
                }
            }
        }
    }

    fn cp_next(&mut self, s: usize, w: &mut World) {
        let last = self.last_operand(s);
        let word = self.next_operand(s);
        if word == last {
            return self.finish_as_is(s, w);
        }
        self.stages[s].word = word;
        let id = match self.find(w, word) {
            Ok(id) => id,
            Err(error) => return self.complain(s, w, word, error.text()),
        };
        if w.files.is_folder(id) && !self.has(s, b'r') && !self.has(s, b'R') {
            let text = b"This is a folder. To copy it with everything in it, use cp -r.";
            return self.complain(s, w, word, text);
        }
        match self.target(s, w, id, last) {
            Ok(to) if w.files.is_folder(id) && w.files.is_inside(to, id) => {
                self.complain(s, w, word, Error::IntoItself.text());
            }
            Ok(to) => {
                self.stages[s].top = id;
                self.stages[s].at = id;
                self.stages[s].to = to;
                self.phase(s, 1);
            }
            Err(error) => self.complain(s, w, last, error.text()),
        }
    }

    /// Creates the copy of one file or folder.
    fn cp_start(&mut self, s: usize, w: &mut World) {
        self.phase(s, 3);
        let (at, to) = (self.stages[s].at, self.stages[s].to);
        let result = if w.files.is_folder(at) {
            self.cp_folder(s, w, at, to)
        } else {
            self.cp_file(s, w, at, to)
        };
        match result {
            Ok(()) => {}
            Err(Error::Exists) if self.stages[s].windows != 0 => {
                let text = b"Something with this name is already there. Add /y to replace it.";
                self.complain_about(s, w, at, text);
            }
            Err(error) => self.complain_about(s, w, at, error.text()),
        }
    }

    fn cp_folder(&mut self, s: usize, w: &mut World, at: Id, to: Id) -> Result<(), Error> {
        let name = self.stages[s].name.bytes();
        let first = w.files.first(self.who, at)?;
        w.files.allowed(self.who, at, PASS)?;
        let place = w.files.locate(self.who, to, name)?;
        let copy = if place.found.exists() {
            if !w.files.is_folder(place.found) {
                return Err(Error::NotFolder);
            }
            place.found
        } else {
            let mode = w.files.info(at)?.mode;
            let copy = w.files.create(self.who, to, name, FOLDER)?;
            // The owner must be able to put things in it.
            w.files.set_mode(self.who, copy, mode & 0o755 | 0o700)?;
            copy
        };
        if self.has(s, b'v') {
            self.add_old_path(w, at);
            self.show_pair(s, w, copy);
        }
        if first.exists() {
            self.stages[s].name.set(w.files.name(first));
            self.stages[s].at = first;
            self.stages[s].to = copy;
            self.phase(s, 1);
        }
        Ok(())
    }

    fn cp_file(&mut self, s: usize, w: &mut World, at: Id, to: Id) -> Result<(), Error> {
        let name = self.stages[s].name.bytes();
        // Reading nothing checks that reading is possible.
        w.files.read(self.who, at, 0, &mut [])?;
        let size = w.files.info(at)?.size as usize;
        let place = w.files.locate(self.who, to, name)?;
        let copy = if place.found.exists() {
            let old = w.files.info(place.found)?;
            if self.has(s, b'n') {
                return Ok(());
            }
            if old.kind == FOLDER {
                return Err(Error::IsFolder);
            }
            let ask_first = self.stages[s].windows != 0 && !self.has(s, b'y');
            if place.found == at || ask_first {
                return Err(Error::Exists);
            }
            if !w.files.fits(size, old.size as usize) {
                return Err(Error::DiskFull); // Better now than after emptying it.
            }
            w.files.cut_to(self.who, place.found, 0)?;
            place.found
        } else {
            if !w.files.fits(size, 0) {
                return Err(Error::DiskFull);
            }
            let mode = w.files.info(at)?.mode;
            let copy = w.files.create(self.who, to, name, FILE)?;
            // Until it is complete, only the owner can open it. It might be a secret.
            w.files.set_mode(self.who, copy, 0o600)?;
            self.stages[s].counts[0] = (mode & 0o755) as u64;
            self.stages[s].made = copy;
            copy
        };
        if self.has(s, b'v') {
            self.add_old_path(w, at);
            self.show_pair(s, w, copy);
        }
        self.stages[s].copy = copy;
        self.stages[s].offset = 0;
        self.phase(s, 2);
        Ok(())
    }

    fn cp_contents(&mut self, s: usize, w: &mut World) {
        let at = self.stages[s].at;
        let copy = self.stages[s].copy;
        let offset = self.stages[s].offset as usize;
        // `cp` reads no other input, so the chunk is free to use.
        let piece = &mut self.stages[s].chunk;
        let result = match w.files.read(self.who, at, offset, piece) {
            Ok(count) => w.files.write(self.who, copy, offset, &piece[..count]).map(|_| count),
            Err(error) => Err(error),
        };
        self.spent += PIECE as u32 / 32;
        match result {
            Ok(0) => {
                if self.stages[s].made.exists() {
                    let mode = self.stages[s].counts[0] as u32;
                    let _ = w.files.set_mode(self.who, copy, mode);
                    self.stages[s].made = Id::NONE;
                }
                self.phase(s, 3);
            }
            Ok(count) => self.stages[s].offset += count as u32,
            Err(error) => {
                // Half a copy would look like a whole one.
                let made = self.stages[s].made;
                if made.exists() {
                    let _ = w.files.remove(self.who, made);
                    self.stages[s].made = Id::NONE;
                }
                self.complain_about(s, w, at, error.text());
                self.phase(s, 3);
            }
        }
    }

    pub(super) fn chmod(&mut self, s: usize, w: &mut World) {
        if self.stages[s].extra_word == NO_WORD {
            self.stages[s].extra_word = self.next_operand(s);
            if read_mode(self.words.get(self.stages[s].extra_word), 0, false).is_none() {
                let word = self.stages[s].extra_word;
                self.complain(s, w, word, b"This is not a mode. Examples: 644, u+w, go-rwx.");
                self.finish(s, w, 2);
            }
            return;
        }
        if self.stages[s].phase == 0 {
            let word = self.next_operand(s);
            if word == NO_WORD {
                return self.finish_as_is(s, w);
            }
            self.stages[s].word = word;
            match self.find(w, word) {
                Ok(id) => {
                    self.stages[s].top = id;
                    self.stages[s].at = id;
                    self.phase(s, 1);
                }
                Err(error) => self.complain(s, w, word, error.text()),
            }
            return;
        }
        let (top, at) = (self.stages[s].top, self.stages[s].at);
        let folder = w.files.is_folder(at);
        let old = w.files.info(at).map_or(0, |info| info.mode);
        let text = self.words.get(self.stages[s].extra_word);
        let mode = read_mode(text, old, folder).unwrap_or(old);
        if let Err(error) = w.files.set_mode(self.who, at, mode) {
            self.complain_about(s, w, at, error.text());
        }
        if !self.has(s, b'R') {
            return self.phase(s, 0);
        }
        let next = match w.files.walk(self.who, top, at, true) {
            Err(Error::NotAllowed) => {
                self.complain_about(s, w, at, Error::NotAllowed.text());
                w.files.walk(self.who, top, at, false)
            }
            other => other,
        };
        match next {
            Ok(id) if id.exists() => self.stages[s].at = id,
            _ => self.phase(s, 0),
        }
    }

    // ---- Recycle Bin ----

    pub(super) fn trash(&mut self, s: usize, w: &mut World) {
        if self.operands(s) > 0 {
            let word = self.next_operand(s);
            if word == NO_WORD {
                return self.finish_as_is(s, w);
            }
            let id = match self.find(w, word) {
                Ok(id) => id,
                Err(error) => return self.complain(s, w, word, error.text()),
            };
            if let Err(text) = self.check_free(w, id) {
                return self.complain(s, w, word, text);
            }
            if let Err(error) = w.files.recycle(self.who, id) {
                self.complain(s, w, word, error.text());
            }
            return;
        }
        if self.has(s, b'e') {
            return self.empty_trash(s, w);
        }
        let at = self.stages[s].at;
        let next = if at.exists() {
            w.files.next_in_bin(self.who, at)
        } else {
            w.files.first_in_bin(self.who)
        };
        if !next.exists() {
            if !at.exists() {
                self.row.add(b"The Recycle Bin is empty.\n");
                self.send(s, w);
            }
            return self.finish_as_is(s, w);
        }
        self.stages[s].at = next;
        let Ok(info) = w.files.info(next) else { return };
        self.add_time(w, info.deleted_at);
        if info.kind == FOLDER {
            self.row.add(b"    <DIR>          ");
        } else {
            self.row.grouped(info.size as u64, 18);
            self.row.push(b' ');
        }
        self.row.add(w.files.name(next));
        if w.files.path(info.old_parent, Style::Windows, &mut self.path).is_ok() {
            self.row.add(b"  from ");
            self.row.add(self.path.bytes());
        }
        self.row.push(b'\n');
        self.send(s, w);
    }

    fn empty_trash(&mut self, s: usize, w: &mut World) {
        if self.stages[s].phase == 0 {
            let first = w.files.first_in_bin(self.who);
            if !first.exists() {
                return self.finish_as_is(s, w);
            }
            self.stages[s].top = first;
            self.stages[s].at = first;
            return self.phase(s, 1);
        }
        let top = self.stages[s].top;
        if self.delete_step(s, w) {
            if w.files.info(top).is_ok() {
                // It could not be deleted, and would come up again for ever.
                return self.finish(s, w, 1);
            }
            self.phase(s, 0);
        }
    }

    pub(super) fn restore(&mut self, s: usize, w: &mut World) {
        let word = self.next_operand(s);
        if word == NO_WORD {
            return self.finish_as_is(s, w);
        }
        let name = self.words.get(word);
        let mut best = Id::NONE;
        let mut when = 0;
        let mut at = w.files.first_in_bin(self.who);
        while at.exists() {
            let deleted = w.files.info(at).map_or(0, |info| info.deleted_at);
            if same_word(w.files.name(at), name) && (!best.exists() || deleted >= when) {
                best = at;
                when = deleted;
            }
            at = w.files.next_in_bin(self.who, at);
        }
        self.spent += 16;
        if !best.exists() {
            return self.complain(s, w, word, b"This is not in the Recycle Bin.");
        }
        match w.files.restore(self.who, best) {
            Ok(()) => {
                if w.files.path(best, Style::Windows, &mut self.path).is_ok() {
                    self.row.add(b"Back in ");
                    self.row.add(self.path.bytes());
                    self.row.push(b'\n');
                    self.send(s, w);
                }
            }
            Err(error) => self.complain(s, w, word, error.text()),
        }
    }
}
