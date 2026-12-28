//! Just enough ZIP to take a file out of a .3mf: stored or deflated entries, found through the central directory.

fn u16_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(i..i.checked_add(2)?)?.try_into().ok()?) as usize)
}
fn u32_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn u64_at(b: &[u8], i: usize) -> Option<usize> {
    usize::try_from(u64::from_le_bytes(b.get(i..i.checked_add(8)?)?.try_into().ok()?)).ok()
}

/// Unpacks the first entry whose name passes `want`.
pub fn find(b: &[u8], want: impl Fn(&str) -> bool) -> Option<Vec<u8>> {
    const BIG: usize = u32::MAX as usize;
    let end = (b.len().saturating_sub(65557)..b.len().saturating_sub(21)).rev().find(|&i| b[i..].starts_with(b"PK\x05\x06"))?;
    let (mut at, mut count) = (u32_at(b, end + 16)?, u16_at(b, end + 10)?);
    // ZIP64 keeps the real numbers in a record of its own, whatever the size of the file.
    if at == BIG || count == 0xFFFF {
        let far = u64_at(b, end.checked_sub(20)? + 8)?;
        if !b.get(far..)?.starts_with(b"PK\x06\x06") {
            return None;
        }
        (count, at) = (u64_at(b, far + 32)?, u64_at(b, far + 48)?);
    }
    for _ in 0..count {
        if !b.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (method, mut packed, mut size) = (u16_at(b, at + 10)?, u32_at(b, at + 20)?, u32_at(b, at + 24)?);
        let (name, extra, note, mut head) = (u16_at(b, at + 28)?, u16_at(b, at + 30)?, u16_at(b, at + 32)?, u32_at(b, at + 42)?);
        let names = at + 46;
        if want(std::str::from_utf8(b.get(names..names + name)?).unwrap_or("")) {
            let (mut x, stop) = (names + name, names + name + extra);
            while x + 4 <= stop {
                let (id, len) = (u16_at(b, x)?, u16_at(b, x + 2)?);
                if id == 1 {
                    // Only the numbers that did not fit, in this order.
                    let mut from = x + 4;
                    for v in [&mut size, &mut packed, &mut head] {
                        if *v == BIG {
                            *v = u64_at(b, from)?;
                            from += 8;
                        }
                    }
                }
                x += 4 + len;
            }
            let from = head.checked_add(30)?.checked_add(u16_at(b, head.checked_add(26)?)? + u16_at(b, head + 28)?)?;
            let data = b.get(from..from.checked_add(packed)?)?;
            return if method == 0 { Some(data.to_vec()) } else { inflate(data, size) };
        }
        at = names + name + extra + note;
    }
    None
}

/// Does it hold a file whose name passes `want`?
pub fn has(b: &[u8], want: impl Fn(&str) -> bool) -> bool {
    let hit = std::cell::Cell::new(false);
    find(b, |n| {
        hit.set(hit.get() || want(n));
        false
    });
    hit.get()
}

/// The checksum of ZIP, PNG and binary G-code.
pub fn crc32(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |c, &b| {
        (0..8).fold(c ^ b as u32, |c, _| (c >> 1) ^ (0xEDB8_8320 * (c & 1)))
    })
}

struct Bits<'a> {
    b: &'a [u8],
    at: usize,
    hold: u64,
    n: u32,
}
impl Bits<'_> {
    #[inline]
    fn fill(&mut self) {
        while self.n <= 56 {
            // Past the end come zeros; `inflate` stops once more than a word of them has been used.
            self.hold |= (*self.b.get(self.at).unwrap_or(&0) as u64) << self.n;
            self.at += 1;
            self.n += 8;
        }
    }
    #[inline]
    fn take(&mut self, n: u32) -> usize {
        let v = self.hold & ((1 << n) - 1);
        self.hold >>= n;
        self.n -= n;
        v as usize
    }
    /// The next symbol; 0xFFFF for a code that means nothing.
    #[inline]
    fn sym(&mut self, t: &[u16]) -> usize {
        let e = t[(self.hold & 0x7FFF) as usize];
        self.take((e & 15) as u32);
        if e == 0 { 0xFFFF } else { (e >> 4) as usize }
    }
}

/// A table from the next 15 bits to `symbol << 4 | length`.
fn table(lens: &[u8]) -> Vec<u16> {
    let (mut t, mut code) = (vec![0u16; 1 << 15], 0u32);
    for len in 1..=15u32 {
        for (s, _) in lens.iter().enumerate().filter(|x| *x.1 as u32 == len) {
            let first = (code.reverse_bits() >> (32 - len)) as usize;
            for i in (first..1 << 15).step_by(1 << len) {
                t[i] = (s as u16) << 4 | len as u16;
            }
            code += 1;
        }
        code <<= 1;
    }
    t
}

/// Unpacks raw deflate data. `size` is a hint, not trusted.
pub fn inflate(b: &[u8], size: usize) -> Option<Vec<u8>> {
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let mut out: Vec<u8> = Vec::with_capacity(size.min(b.len().saturating_mul(1032)));
    let mut s = Bits { b, at: 0, hold: 0, n: 0 };
    loop {
        s.fill();
        let last = s.take(1) == 1;
        let (lit, dist) = match s.take(2) {
            0 => {
                s.take(s.n % 8);
                let from = s.at - (s.n / 8) as usize;
                let n = u16_at(b, from)?;
                out.extend_from_slice(b.get(from + 4..from + 4 + n)?);
                s = Bits { b, at: from + 4 + n, hold: 0, n: 0 };
                if last {
                    return Some(out);
                }
                continue;
            }
            1 => {
                let mut l = [8u8; 288];
                l[144..256].fill(9);
                l[256..280].fill(7);
                (table(&l), table(&[5; 30]))
            }
            2 => {
                let (nl, nd, nc) = (s.take(5) + 257, s.take(5) + 1, s.take(4) + 4);
                let mut l = [0u8; 19];
                for &i in &ORDER[..nc] {
                    s.fill();
                    l[i] = s.take(3) as u8;
                }
                let (t, mut l, mut i) = (table(&l), [0u8; 320 + 138], 0);
                while i < nl + nd {
                    s.fill();
                    let (v, n) = match s.sym(&t) {
                        16 => (*l.get(i.wrapping_sub(1))?, 3 + s.take(2)),
                        17 => (0, 3 + s.take(3)),
                        18 => (0, 11 + s.take(7)),
                        v if v < 16 => (v as u8, 1),
                        _ => return None,
                    };
                    l[i..i + n].fill(v);
                    i += n;
                }
                (table(&l[..nl]), table(&l[nl..nl + nd]))
            }
            _ => return None,
        };
        loop {
            s.fill();
            let v = s.sym(&lit);
            if v < 256 {
                out.push(v as u8);
            } else if v == 256 {
                break;
            } else {
                let v = v - 257;
                let len = match v {
                    0..8 => 3 + v,
                    8..28 => {
                        let e = v / 4 - 1;
                        3 + ((4 + v % 4) << e) + s.take(e as u32)
                    }
                    28 => 258,
                    _ => return None,
                };
                let d = s.sym(&dist);
                let d = match d {
                    0..4 => 1 + d,
                    4..30 => {
                        let e = d / 2 - 1;
                        1 + ((2 + d % 2) << e) + s.take(e as u32)
                    }
                    _ => return None,
                };
                let from = out.len().checked_sub(d)?;
                if d >= len {
                    out.extend_from_within(from..from + len);
                } else {
                    for i in from..from + len {
                        out.push(out[i]);
                    }
                }
            }
            if s.at > b.len() + 16 {
                return None;
            }
        }
        if last {
            return Some(out);
        }
    }
}
