//! Where a kernel's state lies.
//!
//! The big tables stay in one place, and the kernel reaches them through an address. The
//! rest is about 60 KB and changes all the time. The GPU takes that part into a block's
//! own memory while it runs: in video memory, whatever was written must come back from far
//! away when it is read again, which takes five times as long.

use core::marker::PhantomData;
use core::ops::{Deref, DerefMut, Index, IndexMut};
use core::ptr::{with_exposed_provenance, with_exposed_provenance_mut};

use chos_abi::message::REMEMBERED;

use crate::kernel::Kernel;
use crate::pages::Page;
use crate::program::Past;
use crate::table::Row;
use crate::{LOG_LINES, MAX_PAGES, PROGRAMS, ROWS};

/// A table that lies elsewhere. Only [`Home::open`] and what follows it fill this in, and
/// nobody gets a kernel without them.
// Its address is a number, because cuda-oxide v0.5.0 mixes up the types of a pointer that is
// used as more than one.
#[repr(transparent)]
pub(crate) struct Far<T>(usize, PhantomData<*mut T>);

impl<T> Far<T> {
    /// The table that begins at this number of a home.
    fn in_home(home: *mut Home, first: usize) -> Self {
        Far(home as usize + 8 * first, PhantomData)
    }
}

impl<T> Deref for Far<T> {
    type Target = T;

    #[inline(always)]
    fn deref(&self) -> &T {
        // SAFETY: whoever filled this in promised that the table stays there, and that only
        // this kernel uses it. So it is borrowed together with the kernel.
        unsafe { &*with_exposed_provenance(self.0) }
    }
}

impl<T> DerefMut for Far<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as above.
        unsafe { &mut *with_exposed_provenance_mut(self.0) }
    }
}

pub(crate) type Rows = [Row; PROGRAMS * ROWS];
pub(crate) type Pasts = [[Past; REMEMBERED]; PROGRAMS];
/// The time, then up to 24 bytes of text.
pub(crate) type Logs = [[[u64; 4]; LOG_LINES]; PROGRAMS];
pub(crate) type PageList = [Page; MAX_PAGES];

/// Numbers in the tables.
#[cfg(any(test, feature = "sim"))]
pub(crate) const TABLE_WORDS: usize = HOME_WORDS - ROWS_AT;

// Where each part begins in a home. The kernel comes first.
const ROWS_AT: usize = words::<Kernel>();
const PAST_AT: usize = ROWS_AT + words::<Rows>();
const LOG_AT: usize = PAST_AT + words::<Pasts>();
const PAGES_AT: usize = LOG_AT + words::<Logs>();
const HOME_WORDS: usize = PAGES_AT + words::<PageList>();

const fn words<T>() -> usize {
    assert!(size_of::<T>().is_multiple_of(8) && align_of::<T>() <= 8);
    size_of::<T>() / 8
}

/// Everything one kernel knows, at rest. Apart from four addresses, which are filled in
/// again before each use, it contains only numbers: a byte for byte copy is a working
/// copy, and zeros are a kernel that has not been started.
// Only numbers, because cuda-oxide v0.5.0 mixes up the fields of structs inside structs like
// these.
#[repr(C)]
pub struct Home([u64; HOME_WORDS]);

impl Home {
    /// The kernel that lives here.
    ///
    /// # Safety
    ///
    /// `home` must be all zeros or the state of a kernel, must stay there for `'a`, and
    /// nobody else may use it meanwhile.
    pub unsafe fn open<'a>(home: *mut Home) -> &'a mut Kernel {
        // SAFETY: the caller promises this. The kernel and its tables do not overlap.
        unsafe {
            let kernel = &mut *Home::moving_part(home);
            kernel.find_tables(home);
            kernel
        }
    }

    /// What may be copied elsewhere for a run, and must be copied back after it.
    pub const fn moving_part(home: *mut Home) -> *mut Kernel {
        home.cast()
    }
}

impl Kernel {
    /// After this kernel was copied out of its home: the tables are still there.
    ///
    /// # Safety
    ///
    /// As for [`Home::open`], as long as this kernel is used.
    pub unsafe fn find_tables(&mut self, home: *mut Home) {
        self.rows = Far::in_home(home, ROWS_AT);
        self.past = Far::in_home(home, PAST_AT);
        self.log = Far::in_home(home, LOG_AT);
        self.pages.pages = Far::in_home(home, PAGES_AT);
    }

    /// Where this kernel and its tables lie when it does not run.
    #[cfg(any(test, feature = "sim"))]
    pub(crate) fn home(&self) -> *mut Home {
        self.tables().wrapping_sub(ROWS_AT).cast()
    }

    /// The first number of its tables.
    #[cfg(any(test, feature = "sim"))]
    pub(crate) fn tables(&self) -> *mut u64 {
        with_exposed_provenance_mut(self.rows.0)
    }

    /// Removes the addresses, so that only numbers are left. Nobody may use this kernel
    /// before `find_tables`.
    ///
    /// # Safety
    ///
    /// `kernel` must be a kernel or a copy of one.
    pub unsafe fn forget_tables(kernel: *mut Kernel) {
        // SAFETY: the caller promises this.
        unsafe {
            (*kernel).rows = Far(0, PhantomData);
            (*kernel).past = Far(0, PhantomData);
            (*kernel).log = Far(0, PhantomData);
            (*kernel).pages.pages = Far(0, PhantomData);
        }
    }
}

/// The kernels of all groups, one home after the other.
pub struct Homes<'a> {
    first: *mut Home,
    count: usize,
    _alive: PhantomData<&'a mut Home>,
}

impl<'a> Homes<'a> {
    /// # Safety
    ///
    /// As for [`Home::open`], for `count` homes side by side.
    pub unsafe fn new(first: *mut Home, count: usize) -> Self {
        for i in 0..count {
            // SAFETY: the caller promises this.
            let _ = unsafe { Home::open(first.add(i)) };
        }
        Homes { first, count, _alive: PhantomData }
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn as_mut_ptr(&mut self) -> *mut Home {
        self.first
    }

    pub fn iter(&self) -> impl Iterator<Item = &Kernel> {
        (0..self.count).map(|i| &self[i])
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Kernel> {
        let first = self.first;
        // SAFETY: `new` was promised so many, and each is lent once.
        (0..self.count).map(move |i| unsafe { &mut *Home::moving_part(first.add(i)) })
    }
}

impl Index<usize> for Homes<'_> {
    type Output = Kernel;

    fn index(&self, i: usize) -> &Kernel {
        assert!(i < self.count);
        // SAFETY: `new` was promised so many, and they are borrowed with `self`.
        unsafe { &*Home::moving_part(self.first.add(i)) }
    }
}

impl IndexMut<usize> for Homes<'_> {
    fn index_mut(&mut self, i: usize) -> &mut Kernel {
        assert!(i < self.count);
        // SAFETY: as above.
        unsafe { &mut *Home::moving_part(self.first.add(i)) }
    }
}
