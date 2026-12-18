//! Pages of video memory, handed out in blocks of 1, 2, 4, 8... pages.
//!
//! A block that comes back is zeroed before anyone can get it again. Until then it
//! still counts towards its old owner's limit. Free neighbours are joined again, so
//! memory does not crumble into small pieces for good.

use core::sync::atomic::{AtomicU64, Ordering};

use chos_abi::call::Status;

use crate::home::{Far, PageList};
use crate::kernel::Kernel;
use crate::table::{home_of, index_of, is_away};
use crate::{Link, MAX_ORDER, MAX_PAGES, PAGE_BYTES, PAGE_WORDS, ZERO_WORDS, at, link};

/// Inside a block. Only the first page of a block says anything.
pub(crate) const INSIDE: u32 = 0;
pub(crate) const UNUSED: u32 = 1;
pub(crate) const OWNED: u32 = 2;
/// Given back, but not zeroed yet. Another group may still be using it.
pub(crate) const DIRTY: u32 = 3;

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Page {
    pub next: Link,
    pub prev: Link,
    /// Who pays for an owned or dirty block.
    pub owner: u32,
    pub state: u16,
    pub order: u16,
}

#[repr(C)]
pub(crate) struct Pages {
    /// How many pages there really are.
    pub count: u32,
    /// Bit `n` is set if there is a free block of 2^n pages.
    pub sizes: u32,
    pub free: [Link; MAX_ORDER as usize + 1],
    /// Blocks waiting to be zeroed, oldest first.
    pub dirty_first: Link,
    pub dirty_last: Link,
    /// Blocks that other groups may still be using, oldest first. They have a line of
    /// their own, so that they hold up nothing else.
    pub held_first: Link,
    pub held_last: Link,
    /// The last one of those that the groups are being asked about now.
    pub held_until: Link,
    /// How far the first dirty block has been zeroed.
    pub zeroed_words: u32,
    _pad: u32,
    pub pages: Far<PageList>,
}

impl Pages {
    pub fn start(&mut self, count: usize) {
        self.count = count.min(MAX_PAGES) as u32;
        let (mut page, count) = (0, self.count as usize);
        while page < count {
            let fits = (count - page).ilog2();
            let order = if page == 0 { fits } else { fits.min(page.trailing_zeros()) };
            self.add_free(page, order);
            page += 1 << order;
        }
    }

    /// Nobody uses the held blocks up to `held_until` any more, so they can be zeroed.
    pub fn release(&mut self) {
        let (first, last) = (self.held_first, self.held_until);
        self.held_first = self.pages[at(last)].next;
        if self.held_first == 0 {
            self.held_last = 0;
        }
        self.pages[at(last)].next = 0;
        if self.dirty_last != 0 {
            self.pages[at(self.dirty_last)].next = first;
        } else {
            self.dirty_first = first;
        }
        self.dirty_last = last;
    }

    fn add_free(&mut self, page: usize, order: u32) {
        let next = self.free[order as usize];
        self.pages[page] =
            Page { next, prev: 0, owner: 0, state: UNUSED as u16, order: order as u16 };
        if next != 0 {
            self.pages[at(next)].prev = link(page);
        }
        self.free[order as usize] = link(page);
        self.sizes |= 1 << order;
    }

    fn remove_free(&mut self, page: usize) {
        let Page { next, prev, order, .. } = self.pages[page];
        if next != 0 {
            self.pages[at(next)].prev = prev;
        }
        if prev != 0 {
            self.pages[at(prev)].next = next;
        } else {
            self.free[order as usize] = next;
            if next == 0 {
                self.sizes &= !(1 << order);
            }
        }
        self.pages[page].state = INSIDE as u16;
    }

    /// Takes a block of 2^`order` pages.
    fn take(&mut self, order: u32, owner: usize) -> Option<usize> {
        let big_enough = self.sizes >> order << order;
        if big_enough == 0 {
            return None;
        }
        let mut have = big_enough.trailing_zeros();
        let page = at(self.free[have as usize]);
        self.remove_free(page);
        while have > order {
            have -= 1;
            self.add_free(page + (1 << have), have); // Give back the upper half.
        }
        self.pages[page] = Page {
            next: 0,
            prev: 0,
            owner: owner as u32,
            state: OWNED as u16,
            order: order as u16,
        };
        Some(page)
    }

    /// Makes a zeroed block free again, joined with its free neighbours.
    fn give_back(&mut self, block: usize) {
        let mut page = block;
        let mut order = self.pages[page].order as u32;
        self.pages[page].state = INSIDE as u16;
        while order < MAX_ORDER {
            let neighbour = page ^ (1 << order);
            if neighbour >= self.count as usize {
                break;
            }
            let found = &self.pages[neighbour];
            if found.state != UNUSED as u16 || found.order != order as u16 {
                break;
            }
            self.remove_free(neighbour);
            page = page.min(neighbour);
            order += 1;
        }
        self.add_free(page, order);
    }
}

impl Kernel {
    /// Gets a block with room for `wanted` pages (at most `MAX_PAGES`), within the program's limit.
    /// Returns its first page. The limit counts the whole block.
    pub(crate) fn take_pages(&mut self, program: usize, wanted: u32) -> Result<usize, Status> {
        let order = wanted.next_power_of_two().trailing_zeros();
        let owner = &mut self.programs[program];
        if owner.pages_held + (1 << order) > owner.limits.pages {
            return Err(Status::NoSpace);
        }
        let Some(page) = self.pages.take(order, program) else { return Err(Status::NoSpace) };
        owner.pages_held += 1 << order;
        Ok(page)
    }

    /// Puts a block in line to be zeroed. If it was `lent` to other groups, it must first
    /// wait until they have finished with it.
    pub(crate) fn throw_away(&mut self, page: usize, lent: bool) {
        let pages = &mut self.pages;
        if pages.pages[page].state != OWNED as u16 {
            return; // Never free anything twice.
        }
        pages.pages[page].state = DIRTY as u16;
        pages.pages[page].next = 0;
        let (first, last) = if lent {
            (&mut pages.held_first, &mut pages.held_last)
        } else {
            (&mut pages.dirty_first, &mut pages.dirty_last)
        };
        if *last != 0 {
            pages.pages[at(*last)].next = link(page);
        } else {
            *first = link(page);
        }
        *last = link(page);
    }

    /// Memory that must be zeroed next: its first word and how many, at most `most`.
    ///
    /// Zeroing is slow for one GPU thread and quick for many. So either give `clean`
    /// the pool, or let other threads do this part and report it to `zeroed`.
    pub fn dirty(&self, most: usize) -> Option<(usize, usize)> {
        // Memory is left alone while a piece runs, which may still use it.
        if self.pages.dirty_first == 0 || self.piece != 0 {
            return None;
        }
        let page = at(self.pages.dirty_first);
        let words = PAGE_WORDS << self.pages.pages[page].order;
        let done = self.pages.zeroed_words as usize;
        let first = page_start(self.first_page()) as usize / 8 + page * PAGE_WORDS;
        Some((first + done, most.min(words - done)))
    }

    /// The first `words` of what `dirty` said are zero now.
    pub fn zeroed(&mut self, words: usize) {
        let pages = &mut self.pages;
        if pages.dirty_first == 0 {
            return;
        }
        let page = at(pages.dirty_first);
        let Page { order, owner, next, .. } = pages.pages[page];
        pages.zeroed_words += words as u32;
        if (pages.zeroed_words as usize) < PAGE_WORDS << order {
            return;
        }
        pages.zeroed_words = 0;
        pages.dirty_first = next;
        if next == 0 {
            pages.dirty_last = 0;
        }
        pages.give_back(page);
        self.programs[owner as usize].pages_held -= 1 << order;
    }

    /// Where this group's part of the pool starts. All parts have the same size.
    fn first_page(&self) -> usize {
        self.group as usize * self.pages.count as usize
    }

    /// Where some memory starts, in bytes from the start of the pool. It may belong to
    /// another group.
    pub(crate) fn place_of_memory(&self, object: u64) -> u64 {
        let first = if is_away(object) {
            home_of(object) * self.pages.count as usize
        } else {
            self.first_page()
        };
        page_start(first + index_of(object))
    }

    /// One small piece of zeroing.
    pub(crate) fn clean_page(&mut self, pool: &[AtomicU64]) {
        if let Some((first, words)) = self.dirty(ZERO_WORDS) {
            for word in &pool[first..first + words] {
                word.store(0, Ordering::Relaxed);
            }
            self.zeroed(words);
        }
    }
}

/// Where a page starts, in bytes from the start of the pool.
pub(crate) const fn page_start(page: usize) -> u64 {
    page as u64 * PAGE_BYTES
}
