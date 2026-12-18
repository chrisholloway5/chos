//! The check number of ZIP, gzip and PNG files ("CRC-32").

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

/// Adds a byte. It starts with all bits set, and in the end every bit is turned round.
pub fn add(value: u32, byte: u8) -> u32 {
    TABLE[(value as u8 ^ byte) as usize] ^ value >> 8
}

/// The number for some bytes that follow others. `before` is 0 at the start.
pub fn crc(before: u32, bytes: &[u8]) -> u32 {
    let mut value = !before;
    let mut i = 0;
    while i < bytes.len() {
        value = add(value, bytes[i]);
        i += 1;
    }
    !value
}
