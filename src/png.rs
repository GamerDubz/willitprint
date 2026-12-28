//! Writes PNG pictures with up to 256 colours.

/// `px` holds one index into `pal` a pixel.
pub fn write(w: usize, h: usize, px: &[u8], pal: &[[u8; 3]]) -> Vec<u8> {
    let mut o = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        o.extend((data.len() as u32).to_be_bytes());
        let from = o.len();
        o.extend(kind);
        o.extend(data);
        let crc = !o[from..].iter().fold(!0u32, |c, &b| (0..8).fold(c ^ b as u32, |c, _| (c >> 1) ^ (0xEDB8_8320 * (c & 1))));
        o.extend(crc.to_be_bytes());
    };
    let mut head = [(w as u32).to_be_bytes(), (h as u32).to_be_bytes()].concat();
    head.extend([8, 3, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"PLTE", &pal.concat());
    let raw: Vec<u8> = px.chunks(w).flat_map(|r| std::iter::once(0).chain(r.iter().copied())).collect();
    chunk(b"IDAT", &zlib(&raw, w + 1));
    chunk(b"IEND", &[]);
    o
}

/// Deflate with the fixed codes, matching only the pixel before and the row above: small enough for flat pictures.
fn zlib(d: &[u8], row: usize) -> Vec<u8> {
    let mut o = vec![0x78, 1];
    let (mut hold, mut n) = (0u64, 0u32);
    let mut put = |v: u32, len: u32, o: &mut Vec<u8>| {
        hold |= (v as u64) << n;
        n += len;
        while n >= 8 {
            o.push(hold as u8);
            hold >>= 8;
            n -= 8;
        }
    };
    let code = |s: u32| match s {
        0..144 => (0x30 + s, 8),
        144..256 => (0x190 + s - 144, 9),
        256..280 => (s - 256, 7),
        _ => (0xC0 + s - 280, 8),
    };
    let rev = |(v, len): (u32, u32)| (v.reverse_bits() >> (32 - len), len);
    put(3, 3, &mut o);
    let mut i = 0;
    while i < d.len() {
        let run = |back: usize| if back > i || back > 32768 { 0 } else { d[i..].iter().zip(&d[i - back..]).take(258).take_while(|x| x.0 == x.1).count() };
        let (a, b) = (run(1), run(row));
        let (len, back) = if a >= b { (a, 1) } else { (b, row) };
        if len < 4 {
            let (v, l) = rev(code(d[i] as u32));
            put(v, l, &mut o);
            i += 1;
            continue;
        }
        // Lengths and distances come as a power of two, a few steps in it and extra bits.
        let (s, extra, bits) = if len == 258 {
            (285, 0, 0)
        } else if len < 11 {
            (254 + len as u32, 0, 0)
        } else {
            let v = len as u32 - 3;
            let e = v.ilog2() - 2;
            (257 + 4 * (e + 1) + (v >> e) - 4, v & ((1 << e) - 1), e)
        };
        let (v, l) = rev(code(s));
        put(v, l, &mut o);
        put(extra, bits, &mut o);
        let v = back as u32 - 1;
        let (s, extra, bits) = if v < 4 {
            (v, 0, 0)
        } else {
            let e = v.ilog2() - 1;
            (2 * (e + 1) + (v >> e) - 2, v & ((1 << e) - 1), e)
        };
        put(s.reverse_bits() >> 27, 5, &mut o);
        put(extra, bits, &mut o);
        i += len;
    }
    put(0, 7, &mut o);
    put(0, 7, &mut o);
    let (a, b) = d.iter().fold((1u32, 0u32), |(a, b), &x| {
        let a = (a + x as u32) % 65521;
        (a, (a + b) % 65521)
    });
    o.extend((b << 16 | a).to_be_bytes());
    o
}
