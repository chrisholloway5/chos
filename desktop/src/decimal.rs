//! Numbers for the calculator. They count in tens, as people do, so 0.1 + 0.2 is
//! exactly 0.3. Only whole-number sums are used, so every result is the same on
//! every machine.

use chos_shell::text::Text;

/// How many digits a result keeps.
pub const DIGITS: usize = 15;
const FULL: u64 = 10u64.pow(DIGITS as u32);
/// Sums are done with up to three more digits than that, and then rounded.
const EXTRA: u64 = FULL * 100;
/// Numbers with more zeros than this do not fit.
const FURTHEST: i32 = 999;

/// `digits` times ten to the power `exponent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Decimal {
    /// Less than [`FULL`], and not ending in a zero unless it is zero.
    digits: u64,
    exponent: i32,
    /// 1 if it is below zero.
    negative: u32,
}

impl Decimal {
    pub const ZERO: Decimal = Decimal { digits: 0, exponent: 0, negative: 0 };

    /// Rounds to [`DIGITS`] digits, with a half going up.
    fn rounded(digits: u64, exponent: i32, negative: u32) -> Decimal {
        let (mut digits, mut exponent) = (digits, exponent);
        let mut cut = 1;
        while digits / cut >= FULL {
            cut *= 10;
            exponent += 1;
        }
        digits = (digits + cut / 2) / cut;
        while digits != 0 && digits.is_multiple_of(10) {
            digits /= 10;
            exponent += 1;
        }
        if digits == 0 { Decimal::ZERO } else { Decimal { digits, exponent, negative } }
    }

    pub fn whole(value: u32) -> Decimal {
        Decimal::rounded(value as u64, 0, 0)
    }

    pub fn is_zero(&self) -> bool {
        self.digits == 0
    }

    /// True if the number is too large or too small to go on with.
    pub fn is_too_far(&self) -> bool {
        self.exponent.abs() > FURTHEST
    }

    pub fn negated(&self) -> Decimal {
        let negative = if self.is_zero() { 0 } else { 1 - self.negative };
        Decimal { negative, ..*self }
    }

    pub fn plus(&self, other: &Decimal) -> Decimal {
        if self.is_zero() {
            return *other;
        }
        if other.is_zero() {
            return *self;
        }
        // Give the one with the larger exponent more digits until both line up.
        let swap = self.exponent < other.exponent;
        let (high, low) = if swap { (other, self) } else { (self, other) };
        let (mut a, mut exponent) = (high.digits, high.exponent);
        while exponent > low.exponent && a < EXTRA {
            a *= 10;
            exponent -= 1;
        }
        // Digits of the other one that are still further down are too small to see.
        // Remember only that they were there.
        let (mut b, mut behind, mut lost) = (low.digits, exponent - low.exponent, false);
        while behind > 0 && b != 0 {
            lost = lost || !b.is_multiple_of(10);
            b /= 10;
            behind -= 1;
        }
        if high.negative == low.negative {
            Decimal::rounded(a + b, exponent, high.negative)
        } else if a >= b {
            Decimal::rounded(a - b - lost as u64, exponent, high.negative)
        } else {
            Decimal::rounded(b - a, exponent, low.negative)
        }
    }

    pub fn minus(&self, other: &Decimal) -> Decimal {
        self.plus(&other.negated())
    }

    pub fn times(&self, other: &Decimal) -> Decimal {
        // The answer can have 30 digits. Work in halves of eight digits, and keep it
        // as two numbers of up to 16 digits: `high` and `low`.
        const HALF: u64 = 100_000_000;
        let (a1, a0) = (self.digits / HALF, self.digits % HALF);
        let (b1, b0) = (other.digits / HALF, other.digits % HALF);
        let middle = a1 * b0 + a0 * b1;
        let low = (middle % HALF) * HALF + a0 * b0;
        let mut high = a1 * b1 + middle / HALF + low / (HALF * HALF);
        let mut low = low % (HALF * HALF);
        let mut exponent = self.exponent + other.exponent + 16;
        let mut place = HALF * HALF / 10;
        while high < EXTRA && place > 0 {
            high = high * 10 + low / place;
            low %= place;
            place /= 10;
            exponent -= 1;
        }
        Decimal::rounded(high, exponent, self.negative ^ other.negative)
    }

    /// The caller makes sure that `other` is not zero.
    pub fn divided_by(&self, other: &Decimal) -> Decimal {
        if other.is_zero() {
            return Decimal::ZERO;
        }
        let mut exponent = self.exponent - other.exponent;
        let mut answer = self.digits / other.digits;
        let mut rest = self.digits % other.digits;
        while rest != 0 && answer < EXTRA {
            rest *= 10;
            answer = answer * 10 + rest / other.digits;
            rest %= other.digits;
            exponent -= 1;
        }
        Decimal::rounded(answer, exponent, self.negative ^ other.negative)
    }

    /// Reads digits with at most one point, such as `-1,234.5`. Anything else, or more
    /// digits than fit, gives `None`.
    pub fn read(text: &[u8]) -> Option<Decimal> {
        let (mut digits, mut exponent, mut point, mut any) = (0u64, 0, false, false);
        let negative = !text.is_empty() && text[0] == b'-';
        let mut i = negative as usize;
        while i < text.len() {
            let byte = text[i];
            if byte == b'.' && !point {
                point = true;
            } else if byte.is_ascii_digit() {
                digits = digits * 10 + (byte - b'0') as u64;
                if digits >= FULL {
                    return None;
                }
                exponent -= point as i32;
                any = true;
            } else if byte != b',' || point || !any {
                return None;
            }
            i += 1;
        }
        if any { Some(Decimal::rounded(digits, exponent, negative as u32)) } else { None }
    }

    /// Writes the number the way people do: `-1,234.5`, or `1.5e+20` if it is long.
    pub fn write(&self, out: &mut Text<40>) {
        let mut plain = Text::<24>::new();
        plain.number(self.digits);
        let count = plain.len() as i32;
        if self.negative != 0 {
            out.push(b'-');
        }
        // How many digits stand before the point.
        let before = count + self.exponent;
        if before > DIGITS as i32 || before < -5 {
            out.push(plain.bytes()[0]);
            if count > 1 {
                out.push(b'.');
                out.add(&plain.bytes()[1..]);
            }
            out.push(b'e');
            out.push(if before > 0 { b'+' } else { b'-' });
            out.number((before - 1).unsigned_abs() as u64);
            return;
        }
        if before <= 0 {
            out.push(b'0');
            out.push(b'.');
            let mut zeros = before;
            while zeros < 0 {
                out.push(b'0');
                zeros += 1;
            }
        }
        let mut i = 0;
        while i < count || i < before {
            if i == before && i > 0 {
                out.push(b'.');
            }
            out.push(if i < count { plain.bytes()[i as usize] } else { b'0' });
            let left = before - i - 1;
            if left > 0 && left % 3 == 0 {
                out.push(b',');
            }
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(d: Decimal) -> String {
        let mut text = Text::new();
        d.write(&mut text);
        String::from_utf8(text.bytes().to_vec()).unwrap()
    }

    fn read(text: &str) -> Decimal {
        Decimal::read(text.as_bytes()).unwrap()
    }

    #[test]
    fn numbers_look_the_way_people_write_them() {
        for text in [
            "0",
            "7",
            "-7",
            "10",
            "100",
            "1,000",
            "1,234,567",
            "0.5",
            "-0.05",
            "12.25",
            "1,000.001",
            "999,999,999,999,999",
            "0.00001",
        ] {
            assert_eq!(show(read(text)), text);
        }
        assert_eq!(show(read("007.50")), "7.5");
        assert_eq!(show(read("-0")), "0");
        assert_eq!(show(read("0.0000001")), "1e-7");
        assert_eq!(show(read("999999999999999").times(&read("1000"))), "9.99999999999999e+17");
        for wrong in ["", "-", ".", "1.2.3", "12a", "1234567890123456", "1 2", "1.2,3", ",1"] {
            assert_eq!(Decimal::read(wrong.as_bytes()), None, "{wrong}");
        }
    }

    #[test]
    fn sums_are_what_they_are_on_paper() {
        let sum = |a: &str, op: char, b: &str| {
            let (a, b) = (read(a), read(b));
            show(match op {
                '+' => a.plus(&b),
                '-' => a.minus(&b),
                '*' => a.times(&b),
                _ => a.divided_by(&b),
            })
        };
        assert_eq!(sum("0.1", '+', "0.2"), "0.3");
        assert_eq!(sum("1", '-', "0.9"), "0.1");
        assert_eq!(sum("19.99", '*', "3"), "59.97");
        assert_eq!(sum("1", '/', "3"), "0.333333333333333");
        assert_eq!(sum("2", '/', "3"), "0.666666666666667");
        assert_eq!(sum("999999999999999", '+', "1"), "1e+15");
        assert_eq!(sum("123456789", '*', "987654321"), "1.21932631112635e+17");
        assert_eq!(sum("5", '-', "5"), "0");
        assert_eq!(sum("-8", '/', "0.5"), "-16");
    }

    /// Rounds a fraction to 15 digits the slow and certain way.
    fn exact(top: i128, bottom: i128) -> Decimal {
        if top == 0 {
            return Decimal::ZERO;
        }
        let negative = ((top < 0) != (bottom < 0)) as u32;
        let (mut top, mut bottom, mut exponent) = (top.unsigned_abs(), bottom.unsigned_abs(), 0);
        while top / bottom < FULL as u128 / 10 {
            top *= 10;
            exponent -= 1;
        }
        while top / bottom >= FULL as u128 {
            bottom *= 10;
            exponent += 1;
        }
        Decimal::rounded(((2 * top + bottom) / (2 * bottom)) as u64, exponent, negative)
    }

    #[test]
    fn a_million_random_sums_match_exact_ones() {
        let mut random = crate::storm::Storm::new(11);
        let mut one = || {
            let size = random.below(DIGITS as u32) + 1;
            let mut value = 0i128;
            for _ in 0..size {
                value = value * 10 + random.below(10) as i128;
            }
            let places = random.below(9);
            let d = Decimal::rounded(value as u64, -(places as i32), 0);
            let below = random.below(2) == 0;
            (
                if below { -value } else { value },
                10i128.pow(places),
                if below { d.negated() } else { d },
            )
        };
        for _ in 0..250_000 {
            let ((a, pa, x), (b, pb, y)) = (one(), one());
            assert_eq!(x.plus(&y), exact(a * pb + b * pa, pa * pb), "{x:?} + {y:?}");
            assert_eq!(x.minus(&y), exact(a * pb - b * pa, pa * pb), "{x:?} - {y:?}");
            assert_eq!(x.times(&y), exact(a * b, pa * pb), "{x:?} * {y:?}");
            if b != 0 {
                assert_eq!(x.divided_by(&y), exact(a * pb, b * pa), "{x:?} / {y:?}");
            }
        }
    }
}
