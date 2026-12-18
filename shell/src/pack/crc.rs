//! The check number of ZIP and gzip files ("CRC-32").

static TABLE: [u32; 256] = table();

const fn table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut value = i as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 != 0 { value >> 1 ^ 0xedb8_8320 } else { value >> 1 };
            bit += 1;
        }
        table[i] = value;
        i += 1;
    }
    table
}

/// The number for some bytes that follow others. `before` is 0 at the start.
pub fn crc(before: u32, bytes: &[u8]) -> u32 {
    let mut value = !before;
    let mut i = 0;
    while i < bytes.len() {
        value = TABLE[(value as u8 ^ bytes[i]) as usize] ^ value >> 8;
        i += 1;
    }
    !value
}
