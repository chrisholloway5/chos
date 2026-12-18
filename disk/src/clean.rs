//! Clearing away what is not needed any more, a little each turn.
//!
//! Deleting a file only moves it to a hidden folder. So it is quick for any size, and a
//! power cut in the middle loses nothing: the rest is cleared away after the next start.

use crate::block::BLOCK_BYTES;
use crate::cache::{NONE, list};
use crate::disk::{Disk, State};
use crate::error::Error;
use crate::files::{
    Body, FOLDER, Id, NODES, REMOVE, Record, TRIM, body_key, entry_key, record_key,
};
use crate::head::FILES;
use crate::node::kind;
use crate::snapshots::Ask;

/// Steps in one turn.
const STEPS: u32 = 24;

impl<const F: usize> Disk<F> {
    pub(crate) fn clean(&mut self) -> Result<(), Error> {
        match self.turn_back() {
            Ok(()) | Err(Error::Later) => {}
            Err(error) if self.changing == 0 && self.state == State::Ready => {
                self.give_up_cleaning(error);
            }
            Err(error) => return Err(error),
        }
        for _ in 0..STEPS {
            if self.cleaning == 0 {
                return Ok(());
            }
            self.step = self.step.wrapping_add(1);
            match self.clean_step() {
                Ok(()) => {}
                Err(error @ (Error::Damaged | Error::DiskFull))
                    if self.changing == 0 && self.state == State::Ready =>
                {
                    self.give_up_cleaning(error);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// What cannot be cleared away stays, and the space with it. The next start tries again.
    /// Nobody may wait for it now.
    fn give_up_cleaning(&mut self, why: Error) {
        (self.cleaning, self.not_cleared) = (0, why as u32);
        if self.asked.what == Ask::GoBack {
            (self.asked.what, self.asked.done) = (Ask::Failed, self.now);
        }
    }

    fn clean_step(&mut self) -> Result<(), Error> {
        if self.is_crowded() {
            return self.settle(64);
        }
        self.check_room(8, 4)?;
        self.have_room(NODES)?;
        if self.clear_left()? == 0 && self.clear_doomed()? == 0 && self.clear_snapshot()? == 0 {
            self.cleaning = 0;
        }
        Ok(())
    }

    /// The record of something in the hidden folder.
    pub(crate) fn any_record(&mut self, id: u64) -> Result<Option<Record>, Error> {
        match self.get(FILES, &record_key(id))? {
            Some(found) => Ok(Some(self.record_at(&found))),
            None => Ok(None),
        }
    }

    /// One step of clearing away deleted files. Says 0 if there is nothing left to do.
    fn clear_doomed(&mut self) -> Result<u32, Error> {
        let root = self.head.roots[FILES];
        let found = self.seek(&root, &entry_key(Id::DOOMED, b"", self.doomed_from))?;
        let Some(found) = found else { return Ok(0) };
        if found.item.kind != kind::ENTRY || found.item.id != Id::DOOMED {
            self.doomed_from = 0;
            return Ok(0);
        }
        let place = found.item.at;
        let id = self.entry_id(&found);
        let what = self.blocks[found.frame as usize].words[found.item.value + 2];
        if self.copying.root == id {
            // A copy that is still being made.
            self.doomed_from = place + 1;
            return Ok(1);
        }
        let key = entry_key(Id::DOOMED, b"", place);
        let result = match self.any_record(id) {
            Ok(Some(record)) => self.clear_one(id, what, &record),
            Ok(None) => Ok(0),
            Err(error) => Err(error),
        };
        match result {
            Ok(0) => {
                self.look(FILES, &key)?;
                self.enter();
                self.take_out(FILES, &key)?;
                self.leave();
                Ok(1)
            }
            Err(Error::Damaged) if self.changing == 0 && self.state == State::Ready => {
                // Go on with the others.
                self.doomed_from = place + 1;
                self.not_cleared = Error::Damaged as u32;
                Ok(1)
            }
            other => other,
        }
    }

    /// Says 0 if the entry in the hidden folder belongs to nothing.
    fn clear_one(&mut self, id: u64, what: u32, record: &Record) -> Result<u32, Error> {
        if what == REMOVE && record.kind == FOLDER {
            return self.clear_folder(id);
        }
        if what == REMOVE && self.is_moving(id) {
            return Err(Error::Later);
        }
        // From the end. Contents that the file still needs stay.
        let keep = if what == TRIM { record.size.div_ceil(BLOCK_BYTES as u64) } else { 0 };
        let root = self.head.roots[FILES];
        if let Some(found) = self.seek_back(&root, &body_key(id, u64::MAX))? {
            let item = found.item;
            if item.id == id && item.kind == kind::BODY {
                let block = &self.blocks[found.frame as usize];
                let whole = block.words[item.value] & 0xff != 0;
                let count = if whole { Body::load(block, item.value).count } else { 1 };
                let (first, end) = (item.at.max(keep), item.at + count as u64);
                if first < end {
                    let count = (end - first) as u32;
                    self.look_at_range(id, first, count)?;
                    self.enter();
                    self.clear_range(id, first, count)?;
                    self.leave();
                    return Ok(1);
                }
            }
        }
        if what != TRIM {
            self.forget_pages_from(id, 0);
            return self.clear_record(id);
        }
        self.look(FILES, &entry_key(Id::DOOMED, b"", id))?;
        self.enter();
        self.save_record(id, &Record { trail: 0, ..*record })?;
        self.take_out(FILES, &entry_key(Id::DOOMED, b"", id))?;
        self.leave();
        Ok(1)
    }

    /// The last step for a file or folder: nothing of it is left.
    fn clear_record(&mut self, id: u64) -> Result<u32, Error> {
        self.look(FILES, &record_key(id))?;
        self.look(FILES, &entry_key(Id::DOOMED, b"", id))?;
        self.enter();
        self.take_out(FILES, &record_key(id))?;
        self.take_out(FILES, &entry_key(Id::DOOMED, b"", id))?;
        self.leave();
        Ok(1)
    }

    /// Puts the first thing that is in a deleted folder beside it.
    fn clear_folder(&mut self, id: u64) -> Result<u32, Error> {
        let root = self.head.roots[FILES];
        let found = self.seek(&root, &entry_key(id, b"", 0))?;
        let there = match found {
            Some(found) if found.item.id == id && found.item.kind == kind::ENTRY => found,
            _ => return self.clear_record(id),
        };
        let (child, place) = (self.entry_id(&there), there.item.at);
        let mut name = crate::names::Name::new(b"");
        name.set(self.blocks[there.frame as usize].item_name(&there.item));
        let record = self.any_record(child)?;
        self.look(FILES, &entry_key(id, name.bytes(), place))?;
        self.look(FILES, &entry_key(Id::DOOMED, b"", child))?;
        self.enter();
        self.take_out(FILES, &entry_key(id, name.bytes(), place))?;
        if let Some(record) = record
            && record.parent == id
        {
            self.add_entry(Id::DOOMED, b"", child, child, REMOVE)?;
            let gone = Record { parent: Id::DOOMED, place: child, ..record };
            self.put_record(child, &gone, b"")?;
            self.doomed_from = self.doomed_from.min(child);
        }
        self.leave();
        Ok(1)
    }

    /// Drops changed blocks from this one on, because the file ends before them.
    pub(crate) fn forget_pages_from(&mut self, file: u64, number: u64) {
        let mut frame = self.lists[list::PAGES as usize].first;
        while frame != NONE {
            let this = self.frames[frame as usize];
            if this.a == file && this.b >= number {
                self.let_go(frame);
            }
            frame = this.next;
        }
    }
}
