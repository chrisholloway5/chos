//! A test of TCP in both directions. The one who connects sends a length (8 bytes),
//! that much data, and then reads the other side's SHA-256 of it. After that the other
//! side sends as much back, followed by its SHA-256.

use sha2::{Digest, Sha256};

/// Data that is the same on both sides, without having to keep it.
pub struct Data {
    seed: u64,
    left: u64,
    hash: Sha256,
}

impl Data {
    pub fn new(seed: u64, length: u64) -> Data {
        Data { seed, left: length, hash: Sha256::new() }
    }

    /// Fills the start of `room` and returns how much. Zero means: that was all.
    pub fn next(&mut self, room: &mut [u8]) -> usize {
        // Whole words, so that it does not matter in which portions it is read.
        let count = (room.len() as u64 & !7).min(self.left) as usize;
        for part in room[..count].chunks_mut(8) {
            self.seed = self.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let z = (self.seed ^ (self.seed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let bytes = (z ^ (z >> 27)).to_le_bytes();
            part.copy_from_slice(&bytes[..part.len()]);
        }
        self.left -= count as u64;
        self.hash.update(&room[..count]);
        count
    }

    pub fn hash(&self) -> [u8; 32] {
        self.hash.clone().finalize().into()
    }
}

/// The other side, for a program that is connected to a pipe.
#[cfg(not(target_os = "uefi"))]
pub fn serve(
    input: &mut impl std::io::Read,
    output: &mut impl std::io::Write,
) -> std::io::Result<()> {
    let mut length = [0; 8];
    input.read_exact(&mut length)?;
    let length = u64::from_be_bytes(length);
    let mut room = vec![0; 64 * 1024];
    let (mut hash, mut left) = (Sha256::new(), length);
    while left > 0 {
        let most = left.min(room.len() as u64) as usize;
        let count = input.read(&mut room[..most])?;
        if count == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        hash.update(&room[..count]);
        left -= count as u64;
    }
    output.write_all(&hash.finalize())?;
    let mut data = Data::new(2, length);
    loop {
        let count = data.next(&mut room);
        if count == 0 {
            break;
        }
        output.write_all(&room[..count])?;
    }
    output.write_all(&data.hash())?;
    output.flush()?;
    // Wait until the other side has read everything and hangs up.
    while input.read(&mut room)? > 0 {}
    Ok(())
}

#[cfg(target_os = "uefi")]
pub use in_vm::{Client, Server};

/// Both sides again, for the virtual PC, where nothing may wait.
#[cfg(target_os = "uefi")]
mod in_vm {
    use super::*;
    use chos_firewall::Program;
    use chos_net::network::IpAddress;
    use chos_net::{Error, Handle, Network};

    /// Bytes on their way into a connection that may not take all of them at once.
    struct Queue {
        bytes: [u8; 4096],
        start: usize,
        end: usize,
    }

    impl Queue {
        const EMPTY: Queue = Queue { bytes: [0; 4096], start: 0, end: 0 };

        fn set(&mut self, bytes: &[u8]) {
            self.bytes[..bytes.len()].copy_from_slice(bytes);
            (self.start, self.end) = (0, bytes.len());
        }

        fn is_empty(&self) -> bool {
            self.start == self.end
        }

        fn push(&mut self, net: &mut Network, who: Program, to: Handle) -> Result<(), Error> {
            self.start += net.send(who, to, &self.bytes[self.start..self.end])?;
            Ok(())
        }
    }

    /// Sends everything `data` has, and then, for the server, its hash.
    fn send_all(
        net: &mut Network,
        who: Program,
        to: Handle,
        queue: &mut Queue,
        data: &mut Data,
        hash_too: bool,
    ) -> Result<bool, Error> {
        for _ in 0..16 {
            if !queue.is_empty() {
                queue.push(net, who, to)?;
                if !queue.is_empty() {
                    return Ok(false);
                }
            }
            let count = data.next(&mut queue.bytes);
            (queue.start, queue.end) = (0, count);
            if count == 0 {
                if hash_too {
                    queue.set(&data.hash());
                    queue.push(net, who, to)?;
                }
                // 32 bytes always fit, because everything before them has been taken.
                return Ok(queue.is_empty());
            }
        }
        Ok(false)
    }

    /// Reads up to `left` bytes of data, and then 32 bytes of hash.
    struct Reader {
        left: u64,
        hash: Sha256,
        theirs: [u8; 32],
        got: usize,
    }

    impl Reader {
        fn new(left: u64) -> Reader {
            Reader { left, hash: Sha256::new(), theirs: [0; 32], got: 0 }
        }

        /// `with_hash`: also wait for the hash. True when complete.
        fn run(
            &mut self,
            net: &mut Network,
            who: Program,
            from: Handle,
            with_hash: bool,
        ) -> Result<bool, Error> {
            let mut room = [0; 4096];
            for _ in 0..32 {
                if self.left > 0 {
                    let most = self.left.min(room.len() as u64) as usize;
                    let count = net.receive(who, from, &mut room[..most])?;
                    if count == 0 {
                        return Ok(false);
                    }
                    self.hash.update(&room[..count]);
                    self.left -= count as u64;
                } else if with_hash && self.got < 32 {
                    let count = net.receive(who, from, &mut self.theirs[self.got..])?;
                    if count == 0 {
                        return Ok(false);
                    }
                    self.got += count;
                } else {
                    return Ok(true);
                }
            }
            Ok(false)
        }

        fn hash(&self) -> [u8; 32] {
            self.hash.clone().finalize().into()
        }
    }

    pub struct Client {
        who: Program,
        handle: Handle,
        stage: u32,
        queue: Queue,
        data: Data,
        length: u64,
        reader: Reader,
    }

    impl Client {
        pub fn new(
            net: &mut Network,
            who: Program,
            to: IpAddress,
            port: u16,
            length: u64,
        ) -> Result<Client, Error> {
            let handle = net.connect(who, to, port)?;
            let mut queue = Queue::EMPTY;
            queue.set(&length.to_be_bytes());
            let (data, reader) = (Data::new(1, length), Reader::new(0));
            Ok(Client { who, handle, stage: 0, queue, data, length, reader })
        }

        /// `Some(true)` at the end if both hashes were right.
        pub fn run(&mut self, net: &mut Network) -> Result<Option<bool>, Error> {
            let (who, handle) = (self.who, self.handle);
            match self.stage {
                0 if send_all(net, who, handle, &mut self.queue, &mut self.data, false)? => {
                    self.stage = 1;
                }
                // Their hash of what we sent.
                1 if self.reader.run(net, who, handle, true)? => {
                    if self.reader.theirs != self.data.hash() {
                        return Ok(Some(false));
                    }
                    self.reader = Reader::new(self.length);
                    self.stage = 2;
                }
                2 if self.reader.run(net, who, handle, true)? => {
                    net.forget(who, handle)?;
                    let expected = {
                        let mut data = Data::new(2, self.length);
                        let mut room = [0; 4096];
                        while data.next(&mut room) > 0 {}
                        data.hash()
                    };
                    let right =
                        self.reader.hash() == self.reader.theirs && self.reader.theirs == expected;
                    return Ok(Some(right));
                }
                _ => {}
            }
            Ok(None)
        }
    }

    pub struct Server {
        who: Program,
        port: u16,
        handle: Handle,
        stage: u32,
        queue: Queue,
        data: Data,
        reader: Reader,
        length: [u8; 8],
        got: usize,
    }

    impl Server {
        pub fn new(net: &mut Network, who: Program, port: u16) -> Result<Server, Error> {
            Ok(Server {
                who,
                port,
                handle: net.listen(who, port)?,
                stage: 0,
                queue: Queue::EMPTY,
                data: Data::new(2, 0),
                reader: Reader::new(0),
                length: [0; 8],
                got: 0,
            })
        }

        /// True each time a visitor has been served completely.
        pub fn run(&mut self, net: &mut Network) -> Result<bool, Error> {
            let (who, handle) = (self.who, self.handle);
            match self.stage {
                0 => {
                    self.got += net.receive(who, handle, &mut self.length[self.got..])?;
                    if self.got == 8 {
                        let length = u64::from_be_bytes(self.length);
                        self.reader = Reader::new(length);
                        self.data = Data::new(2, length);
                        self.stage = 1;
                    }
                }
                1 if self.reader.run(net, who, handle, false)? => {
                    self.queue.set(&self.reader.hash());
                    self.stage = 2;
                }
                2 if send_all(net, who, handle, &mut self.queue, &mut self.data, true)? => {
                    net.forget(who, handle)?;
                    *self = Server::new(net, who, self.port)?;
                    return Ok(true);
                }
                _ => {}
            }
            Ok(false)
        }
    }
}
