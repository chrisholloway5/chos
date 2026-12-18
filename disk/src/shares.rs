//! Cheap copies: files that use the same blocks.
//!
//! A copy of a file gets its own items in the tree, but these point to the same blocks. The
//! books hold how many users some blocks have besides the first. When a file changes, its
//! new contents go to new blocks as always, so the other file never notices.

use crate::disk::Disk;
use crate::error::Error;
use crate::head::BOOKS;
use crate::node::{Key, kind};

const fn share_key(addr: u64) -> Key<'static> {
    Key::new(0, kind::SHARE, addr)
}

/// Some blocks in a row with the same number of extra users.
#[derive(Clone, Copy)]
struct Share {
    addr: u64,
    blocks: u64,
    /// 0 if there is only one user, and nothing in the books.
    extra: u64,
}

impl<const F: usize> Disk<F> {
    fn share(&mut self, back: bool, addr: u64) -> Result<Option<Share>, Error> {
        let root = self.head.roots[BOOKS];
        let found = if back {
            self.seek_back(&root, &share_key(addr + 1))?
        } else {
            self.seek(&root, &share_key(addr))?
        };
        match found {
            Some(found) if found.item.kind == kind::SHARE => {
                let block = &self.blocks[found.frame as usize];
                let (blocks, extra) =
                    (block.long(found.item.value), block.long(found.item.value + 2));
                Ok(Some(Share { addr: found.item.at, blocks, extra }))
            }
            _ => Ok(None),
        }
    }

    /// What is in the books about the blocks from `addr` on, but at most up to `end`.
    fn share_at(&mut self, addr: u64, end: u64) -> Result<(Share, Share), Error> {
        if let Some(share) = self.share(true, addr)? {
            let last = share.addr + share.blocks;
            if last > addr {
                let part = Share { addr, blocks: last.min(end) - addr, extra: share.extra };
                return Ok((part, share));
            }
        }
        let mut last = end;
        if let Some(next) = self.share(false, addr)? {
            last = next.addr.min(end);
        }
        if last <= addr {
            return Err(Error::Damaged); // It was found one way, but not the other.
        }
        let part = Share { addr, blocks: last - addr, extra: 0 };
        Ok((part, part))
    }

    fn put_share(&mut self, share: Share) -> Result<(), Error> {
        if share.blocks == 0 || share.extra == 0 {
            return Ok(());
        }
        let (frame, at) = self.put(BOOKS, &share_key(share.addr), 4)?;
        self.blocks[frame as usize].set_long(at, share.blocks);
        self.blocks[frame as usize].set_long(at + 2, share.extra);
        Ok(())
    }

    /// Gives a part of some shared blocks another number of users. The rest stays.
    fn change_share(&mut self, part: Share, whole: Share, extra: u64) -> Result<(), Error> {
        // Everything that this can touch lies around these two places.
        self.look(BOOKS, &share_key(whole.addr))?;
        self.look(BOOKS, &share_key(part.addr))?;
        self.look(BOOKS, &share_key(part.addr + part.blocks))?;
        let before = if part.addr == whole.addr { self.touching(part.addr)? } else { None };
        if let Some(before) = &before {
            self.look(BOOKS, &share_key(before.addr))?;
        }
        self.enter();
        if whole.extra != 0 {
            self.take_out(BOOKS, &share_key(whole.addr))?;
            self.put_share(Share { blocks: part.addr - whole.addr, ..whole })?;
            let end = part.addr + part.blocks;
            let left = whole.addr + whole.blocks - end;
            self.put_share(Share { addr: end, blocks: left, extra: whole.extra })?;
        }
        let mut new = Share { extra, ..part };
        if let Some(before) = before {
            if before.extra == extra {
                // One item is enough for both.
                self.take_out(BOOKS, &share_key(before.addr))?;
                new.addr = before.addr;
                new.blocks += before.blocks;
            }
        }
        self.put_share(new)?;
        self.leave();
        Ok(())
    }

    /// The shared blocks that end just before this address.
    fn touching(&mut self, addr: u64) -> Result<Option<Share>, Error> {
        match self.share(true, addr - 1)? {
            Some(share) if share.addr + share.blocks == addr => Ok(Some(share)),
            _ => Ok(None),
        }
    }

    /// One more file uses these blocks. Does a part, and says how many blocks that was.
    pub(crate) fn add_user(&mut self, addr: u64, count: u32) -> Result<u32, Error> {
        self.have_room(32)?;
        let (part, whole) = self.share_at(addr, addr + count as u64)?;
        self.change_share(part, whole, part.extra + 1)?;
        Ok(part.blocks as u32)
    }

    /// One user less for some contents. The last one frees them.
    pub(crate) fn release_shared(&mut self, index: usize) -> Result<(), Error> {
        let release = self.releases[index];
        let end = release.a + release.count as u64;
        let (part, whole) = self.share_at(release.a, end)?;
        // Note the progress first: changing the books adds to the list of releases.
        if part.extra == 0 {
            self.clear_bits(part.addr, part.blocks as u32)?;
            self.done_with(index, part.blocks as u32);
            return Ok(());
        }
        self.have_room(32)?;
        self.look(BOOKS, &share_key(whole.addr))?;
        self.look(BOOKS, &share_key(part.addr + part.blocks))?;
        self.touching(part.addr)?;
        self.done_with(index, part.blocks as u32);
        self.change_share(part, whole, part.extra - 1)
    }

    fn done_with(&mut self, index: usize, blocks: u32) {
        let release = &mut self.releases[index];
        release.a += blocks as u64;
        release.count -= blocks;
        if release.count == 0 {
            // It is the last one in the list.
            self.release_count -= 1;
        }
    }
}
