//! The drivers that are installed, and whom the owner trusts.
//!
//! A driver is only ever used if a trusted key signed it **and** the owner
//! approved that exact version. Neither is enough alone.

use ed25519_compact::{PublicKey, Signature};

use crate::Refusal;
use crate::device::DEVICES;
use crate::package::{DESCRIPTION, Description, File, FileKind, NAME, PACKAGE, Version, good_text};
use crate::state::{APPROVALS, DRIVERS, Driver, Drivers, KEYS};
use crate::text::{copy, same, trim};

impl Drivers {
    /// Trusts a maker. `owner` is the name the maker's packages must carry.
    pub fn add_key(&mut self, public: &[u8; 32], owner: &[u8]) -> Result<usize, Refusal> {
        let mut name = [0; NAME];
        copy(&mut name, owner);
        if owner.len() > NAME || !good_text(&name, false) {
            return Err(Refusal::BadName);
        }
        let mut free = KEYS;
        let mut i = KEYS;
        while i > 0 {
            i -= 1;
            let key = &self.keys[i];
            if key.state == 0 {
                free = i;
            } else if same(&key.public, public) {
                // A withdrawn key may have been stolen, so it never comes back.
                if key.state != 1 {
                    return Err(Refusal::NotSigned);
                }
                return if same(&key.owner, &name) { Ok(i) } else { Err(Refusal::OtherMaker) };
            }
        }
        if free == KEYS {
            return Err(Refusal::Full);
        }
        let key = &mut self.keys[free];
        key.state = 1;
        key.public = *public;
        key.owner = name;
        Ok(free)
    }

    /// Stops trusting a maker. All its drivers are stopped, also running ones.
    pub fn withdraw_key(&mut self, public: &[u8; 32]) -> Result<(), Refusal> {
        let mut i = 0;
        while i < KEYS {
            if self.keys[i].state != 0 && same(&self.keys[i].public, public) {
                self.keys[i].state = 2;
                self.review_all();
                return Ok(());
            }
            i += 1;
        }
        Err(Refusal::NotFound)
    }

    /// The owner says yes to exactly one version of one driver. Show
    /// [`Description::read`] first, and make sure it is the owner who answers.
    pub fn approve(&mut self, digest: &[u8; 32]) -> Result<(), Refusal> {
        if self.is_approved(digest) {
            return Ok(());
        }
        let count = self.approvals as usize;
        if count == APPROVALS {
            return Err(Refusal::Full);
        }
        self.approved[count] = *digest;
        self.approvals += 1;
        self.review_all();
        Ok(())
    }

    /// The owner changed their mind. A running driver is stopped.
    pub fn withdraw_approval(&mut self, digest: &[u8; 32]) -> Result<(), Refusal> {
        let mut i = 0;
        while i < self.approvals as usize {
            if same(&self.approved[i], digest) {
                self.approvals -= 1;
                self.approved[i] = self.approved[self.approvals as usize];
                self.review_all();
                return Ok(());
            }
            i += 1;
        }
        Err(Refusal::NotFound)
    }

    pub fn is_approved(&self, digest: &[u8; 32]) -> bool {
        let mut i = 0;
        while i < self.approvals as usize {
            if same(&self.approved[i], digest) {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Signed by a key that is still trusted, approved, and not altered.
    pub fn is_allowed(&self, version: &Version) -> bool {
        version.used != 0
            && version.altered == 0
            && self.keys[version.key as usize].state == 1
            && self.is_approved(&version.digest)
    }

    /// Installs a driver, or updates it. Running drivers switch to a new version
    /// by themselves, and back again if it does not work. Installing the version
    /// that is already there repairs it.
    pub fn install(
        &mut self,
        package: &[u8; PACKAGE],
        file: &File,
        now: u64,
    ) -> Result<usize, Refusal> {
        self.tick(now);
        match file.kind() {
            FileKind::Unknown => {}
            FileKind::Windows => return Err(Refusal::WindowsDriver),
            FileKind::Linux => return Err(Refusal::LinuxModule),
        }
        let mut bytes = [0; DESCRIPTION];
        copy(&mut bytes, package);
        let mut new = Description::default();
        Description::read(&bytes, &mut new)?;
        let version = &mut new.version;
        if file.length() != version.file_length || !same(file.sha256(), &version.file_sha256) {
            return Err(Refusal::WrongFile);
        }
        if !self.is_approved(&version.digest) {
            return Err(Refusal::NotApproved);
        }
        let Some(key) = self.signer(&new.maker, &bytes, package) else {
            return Err(Refusal::NotSigned);
        };
        version.key = key as u32;
        let row = match self.find(trim(&new.name)) {
            Some(row) => {
                self.update(row, &new)?;
                row
            }
            None => self.add(&new)?,
        };
        self.fresh_start(row);
        Ok(row)
    }

    fn add(&mut self, new: &Description) -> Result<usize, Refusal> {
        let mut row = 0;
        while row < DRIVERS && self.drivers[row].used != 0 {
            row += 1;
        }
        if row == DRIVERS {
            return Err(Refusal::Full);
        }
        self.installs += 1;
        let driver = &mut self.drivers[row];
        *driver = Driver::default();
        driver.used = 1;
        driver.order = self.installs;
        driver.name = new.name;
        driver.maker = new.maker;
        driver.current = new.version;
        Ok(row)
    }

    fn update(&mut self, row: usize, new: &Description) -> Result<(), Refusal> {
        let can_go_back = self.is_allowed(&self.drivers[row].previous);
        let works =
            self.drivers[row].current.proven != 0 && self.is_allowed(&self.drivers[row].current);
        let driver = &mut self.drivers[row];
        if driver.removing != 0 {
            return Err(Refusal::Busy);
        }
        if !same(&driver.maker, &new.maker) {
            return Err(Refusal::OtherMaker);
        }
        if same(&driver.current.digest, &new.version.digest) {
            driver.current.altered = 0;
            // The maker may have a new key since.
            driver.current.key = new.version.key;
            return Ok(());
        }
        if driver.went_back != 0 && same(&driver.bad, &new.version.digest) {
            return Err(Refusal::FailedBefore);
        }
        if !new.version.is_newer_than(&driver.current) {
            return Err(Refusal::OlderVersion);
        }
        // Keep the version that is known to work, not one that never proved itself.
        if works || !can_go_back {
            driver.previous = driver.current;
        }
        driver.current = new.version;
        driver.went_back = 0;
        Ok(())
    }

    /// The trusted key that signed this description. Only tries the keys of the
    /// maker it names, so nobody can sign in the name of another.
    fn signer(
        &self,
        maker: &[u8; NAME],
        description: &[u8; DESCRIPTION],
        package: &[u8; PACKAGE],
    ) -> Option<usize> {
        let mut bytes = [0; 64];
        copy(&mut bytes, &package[DESCRIPTION..]);
        let signature = Signature::new(bytes);
        let mut i = 0;
        while i < KEYS {
            let key = &self.keys[i];
            if key.state == 1
                && same(&key.owner, maker)
                && PublicKey::new(key.public).verify(description, &signature).is_ok()
            {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    /// Turns a driver on or off. While it is off, the next best one is used.
    pub fn set_driver_on(&mut self, driver: usize, on: bool) -> Result<(), Refusal> {
        self.check_driver(driver)?;
        self.drivers[driver].off = !on as u32;
        self.review_all();
        Ok(())
    }

    /// Removes a driver. It disappears from the list once all its runs have ended.
    pub fn remove(&mut self, driver: usize) -> Result<(), Refusal> {
        self.check_driver(driver)?;
        self.drivers[driver].removing = 1;
        self.review_all();
        Ok(())
    }

    /// The owner asks for the version before this one.
    pub fn roll_back(&mut self, driver: usize) -> Result<(), Refusal> {
        self.check_driver(driver)?;
        if !self.is_allowed(&self.drivers[driver].previous) {
            return Err(Refusal::NothingToGoBackTo);
        }
        self.drivers[driver].went_back = 0;
        self.go_back(driver);
        Ok(())
    }

    /// Forgets past failures, so that everything is tried again. The file is
    /// checked again too, as it is before every start.
    pub fn try_again(&mut self, driver: usize) -> Result<(), Refusal> {
        self.check_driver(driver)?;
        self.drivers[driver].went_back = 0;
        self.drivers[driver].current.altered = 0;
        self.fresh_start(driver);
        Ok(())
    }

    fn check_driver(&self, driver: usize) -> Result<(), Refusal> {
        if driver >= DRIVERS || self.drivers[driver].used == 0 {
            return Err(Refusal::NotFound);
        }
        if self.drivers[driver].removing != 0 { Err(Refusal::Busy) } else { Ok(()) }
    }

    /// Puts the previous version back. The caller checked that it is allowed.
    pub(crate) fn go_back(&mut self, row: usize) {
        let driver = &mut self.drivers[row];
        driver.current = driver.previous;
        driver.previous = Version::default();
        self.fresh_start(row);
    }

    /// No device holds anything against this driver any more.
    fn fresh_start(&mut self, driver: usize) {
        let mut i = 0;
        while i < DEVICES {
            let device = &mut self.devices[i];
            device.given_up &= !(1 << driver);
            i += 1;
        }
        self.review_all();
    }

    /// Takes drivers off the list that were removed and have no runs left.
    pub(crate) fn finish_removing(&mut self) {
        let mut i = 0;
        while i < DRIVERS {
            if self.drivers[i].removing != 0 && !self.is_used(i) {
                self.drivers[i] = Driver::default();
                self.fresh_start(i);
            }
            i += 1;
        }
    }
}
