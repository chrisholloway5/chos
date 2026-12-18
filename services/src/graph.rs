//! Which service has to wait for which.
//!
//! A set of services is one 64-bit number, with one bit for each. That keeps every
//! question about them short, which matters on a GPU thread.

use crate::text::Text;

pub const SERVICES: usize = 64;

pub type Set = u64;

pub const fn bit(i: usize) -> Set {
    1 << i
}

/// Takes the lowest member out of a set that is not empty.
pub fn take(set: &mut Set) -> usize {
    let i = set.trailing_zeros() as usize;
    *set &= *set - 1;
    i
}

/// Positions in `links`, in the order of [`crate::define::Draft::lists`].
pub const NEEDS: usize = 0;
pub const WANTS: usize = 1;
pub const AFTER: usize = 2;
pub const CONFLICTS: usize = 3;

pub type Links = [Set; 4];

#[repr(C)]
pub struct Graph {
    /// What each service's file says.
    pub links: [Links; SERVICES],
    // The rest is worked out from that by `rebuild`.
    /// Everything it needs, directly or not.
    pub all_needs: [Set; SERVICES],
    /// Everything that needs it, directly or not.
    pub needed_by: [Set; SERVICES],
    /// Services that name this one in `needs` or `after`. They stop first.
    pub followers: [Set; SERVICES],
    /// Conflicts in either direction.
    pub rivals: [Set; SERVICES],
    /// The same for this one and everything it needs.
    pub all_rivals: [Set; SERVICES],
    /// Every service, with the ones that others wait for first.
    pub order: [u32; SERVICES],
    pub count: u32,
    unused: u32,
}

impl Graph {
    /// The services that `i` waits for when it starts.
    pub fn waits_for(&self, i: usize) -> Set {
        self.links[i][NEEDS] | self.links[i][AFTER]
    }

    /// Every service that some file names.
    pub fn mentioned(&self) -> Set {
        let mut all = 0;
        let mut i = 0;
        while i < SERVICES {
            let [a, b, c, d] = self.links[i];
            all |= a | b | c | d;
            i += 1;
        }
        all
    }

    /// Works everything out again for the services in `used`. Returns the ones that
    /// can never start because they wait for each other. If there are any, the rest
    /// of the graph must not be used.
    pub fn rebuild(&mut self, used: Set) -> Set {
        self.count = 0;
        let mut left = used;
        loop {
            let before = left;
            let mut look = left;
            while look != 0 {
                let i = take(&mut look);
                if self.waits_for(i) & left == 0 {
                    left &= !bit(i);
                    self.order[self.count as usize] = i as u32;
                    self.count += 1;
                }
            }
            if left == 0 {
                break;
            }
            if left == before {
                return left;
            }
        }
        let mut i = 0;
        while i < SERVICES {
            self.needed_by[i] = 0;
            self.followers[i] = 0;
            self.rivals[i] = 0;
            i += 1;
        }
        let mut at = 0;
        while at < self.count as usize {
            let i = self.order[at] as usize;
            let mut all = self.links[i][NEEDS];
            let mut look = all;
            while look != 0 {
                all |= self.all_needs[take(&mut look)]; // Done already: it comes first.
            }
            self.all_needs[i] = all;
            while all != 0 {
                self.needed_by[take(&mut all)] |= bit(i);
            }
            let mut first = self.waits_for(i);
            while first != 0 {
                self.followers[take(&mut first)] |= bit(i);
            }
            let mut rivals = self.links[i][CONFLICTS];
            self.rivals[i] |= rivals;
            while rivals != 0 {
                self.rivals[take(&mut rivals)] |= bit(i);
            }
            at += 1;
        }
        at = 0;
        while at < self.count as usize {
            let i = self.order[at] as usize;
            let mut all = self.rivals[i];
            let mut look = self.all_needs[i];
            while look != 0 {
                all |= self.rivals[take(&mut look)];
            }
            self.all_rivals[i] = all;
            at += 1;
        }
        0
    }

    /// Finds one loop among `stuck`, which came from [`Graph::rebuild`]. Returns its
    /// members and one of them to start from.
    fn find_loop(&self, stuck: Set) -> (Set, usize) {
        // Each stuck service waits for another stuck one, so following those must
        // sooner or later come back to one we have seen.
        let mut seen = 0;
        let mut i = stuck.trailing_zeros() as usize;
        while seen & bit(i) == 0 {
            seen |= bit(i);
            i = (self.waits_for(i) & stuck).trailing_zeros() as usize;
        }
        let mut members = 0;
        while members & bit(i) == 0 {
            members |= bit(i);
            i = (self.waits_for(i) & stuck).trailing_zeros() as usize;
        }
        (members, i)
    }

    /// Writes a loop as `a needs b, b waits for a`.
    pub fn write_loop<'a, const N: usize>(
        &self,
        stuck: Set,
        name: impl Fn(usize) -> &'a [u8],
        out: &mut Text<N>,
    ) {
        let (members, start) = self.find_loop(stuck);
        let mut i = start;
        let mut left = members.count_ones();
        while left > 0 {
            let next = (self.waits_for(i) & stuck).trailing_zeros() as usize;
            out.add(name(i));
            let needs = self.links[i][NEEDS] & bit(next) != 0;
            out.add(if needs { b" needs " } else { b" waits for " });
            out.add(name(next));
            left -= 1;
            if left > 0 {
                out.add(b", ");
            }
            i = next;
        }
    }
}
