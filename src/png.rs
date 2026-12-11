//! A small PNG writer for `--render`, with no dependency: 8-bit RGB, each
//! row filtered against the one above, and one deflate block with the fixed
//! Huffman codes. Its only matches are runs (the same byte, or the same
//! pixel, repeated), which is most of a flat UI once filtered: the
//! calculator's window comes out at a few tens of KB.
//!
//! The decoder in the tests reads back only what this writes.

/// Encodes `rgb` (`width * height` pixels, 3 bytes each, row by row).
pub fn encode(rgb: &[u8], width: u32, height: u32) -> Vec<u8> {
    let stride = width as usize * 3;
    assert_eq!(rgb.len(), stride * height as usize, "pixels for the size");

    // Each row: filter 2 (Up), the difference from the row above (the
    // first row's "above" is zeros, so it's stored as it is).
    let mut filtered = Vec::with_capacity((stride + 1) * height as usize);
    for (y, row) in rgb.chunks_exact(stride.max(1)).enumerate() {
        filtered.push(2);
        if y == 0 {
            filtered.extend_from_slice(row);
        } else {
            let above = &rgb[(y - 1) * stride..y * stride];
            filtered.extend(row.iter().zip(above).map(|(a, b)| a.wrapping_sub(*b)));
        }
    }

    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    // 8 bits a channel, RGB, deflate, adaptive filtering, no interlace.
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib(&filtered));
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in bytes.chunks(5552) {
        for &byte in chunk {
            a += byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

/// Writes bits least significant first, as deflate packs them.
struct Bits {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl Bits {
    fn put(&mut self, value: u32, count: u32) {
        self.acc |= value << self.n;
        self.n += count;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }

    /// A Huffman code, which deflate packs most significant bit first.
    fn code(&mut self, code: u32, len: u32) {
        let reversed = code.reverse_bits() >> (32 - len);
        self.put(reversed, len);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

/// The fixed literal/length code for a symbol (0..=287).
fn literal(bits: &mut Bits, symbol: u32) {
    match symbol {
        0..=143 => bits.code(0x30 + symbol, 8),
        144..=255 => bits.code(0x190 + symbol - 144, 9),
        256..=279 => bits.code(symbol - 256, 7),
        _ => bits.code(0xc0 + symbol - 280, 8),
    }
}

/// Length symbols 257..=285: (base length, extra bits).
const LENGTHS: [(u32, u32); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];

/// Distance codes 0..=29 the writer needs: (base distance, extra bits).
/// Matches go back 1 byte or 3 (one pixel), codes 0 and 2.
const DISTANCES: [(u32, u32); 4] = [(1, 0), (2, 0), (3, 0), (4, 0)];

fn length(bits: &mut Bits, len: u32) {
    let index = LENGTHS
        .iter()
        .rposition(|&(base, _)| base <= len)
        .expect("a length of 3 or more");
    let (base, extra) = LENGTHS[index];
    // 258 has its own symbol, 285, with no extra bits.
    let index = if len == 258 { 28 } else { index.min(27) };
    literal(bits, 257 + index as u32);
    if extra > 0 && len != 258 {
        bits.put(len - base, extra);
    }
}

fn distance(bits: &mut Bits, dist: u32) {
    let code = DISTANCES
        .iter()
        .position(|&(base, _)| base == dist)
        .expect("a distance of 1 to 4");
    // Fixed distance codes are 5 bits.
    bits.code(code as u32, 5);
}

/// zlib: a header, one final fixed-Huffman block, and the Adler-32.
fn zlib(data: &[u8]) -> Vec<u8> {
    let mut bits = Bits {
        out: vec![0x78, 0x01],
        acc: 0,
        n: 0,
    };
    // BFINAL, then BTYPE 01 (fixed codes).
    bits.put(1, 1);
    bits.put(1, 2);
    let mut i = 0;
    while i < data.len() {
        // The longer of a run of the same byte and of the same pixel.
        let run = |dist: usize| {
            if i < dist {
                return 0;
            }
            data[i..]
                .iter()
                .zip(&data[i - dist..])
                .take(258)
                .take_while(|(a, b)| a == b)
                .count()
        };
        let (len, dist) = [(run(1), 1), (run(3), 3)]
            .into_iter()
            .max_by_key(|&(len, _)| len)
            .unwrap_or((0, 1));
        if len >= 3 {
            length(&mut bits, len as u32);
            distance(&mut bits, dist);
            i += len;
        } else {
            literal(&mut bits, data[i] as u32);
            i += 1;
        }
    }
    literal(&mut bits, 256);
    let mut out = bits.finish();
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

/// Reads back a PNG this module wrote: (width, height, RGB pixels).
#[cfg(test)]
pub fn decode(png: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let body = png.strip_prefix(b"\x89PNG\r\n\x1a\n").ok_or("not a PNG")?;
    let (mut width, mut height, mut idat) = (0, 0, Vec::new());
    let mut rest = body;
    while rest.len() >= 12 {
        let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        let kind = &rest[4..8];
        let data = rest.get(8..8 + len).ok_or("short chunk")?;
        let crc = rest.get(8 + len..12 + len).ok_or("short chunk")?;
        if crc32(&rest[4..8 + len]).to_be_bytes() != crc {
            return Err("bad CRC".into());
        }
        match kind {
            b"IHDR" => {
                width = u32::from_be_bytes(data[..4].try_into().unwrap());
                height = u32::from_be_bytes(data[4..8].try_into().unwrap());
                if data[8..13] != [8, 2, 0, 0, 0] {
                    return Err("not 8-bit RGB".into());
                }
            }
            b"IDAT" => idat.extend_from_slice(data),
            _ => {}
        }
        rest = &rest[12 + len..];
    }
    let filtered = inflate(&idat)?;
    let stride = width as usize * 3;
    let mut rgb = vec![0u8; stride * height as usize];
    for y in 0..height as usize {
        let row = filtered
            .get(y * (stride + 1)..(y + 1) * (stride + 1))
            .ok_or("short image data")?;
        if row[0] != 2 {
            return Err(format!("filter {}", row[0]));
        }
        for x in 0..stride {
            let above = if y == 0 { 0 } else { rgb[(y - 1) * stride + x] };
            rgb[y * stride + x] = row[1 + x].wrapping_add(above);
        }
    }
    Ok((width, height, rgb))
}

/// Inflates a zlib stream of fixed-Huffman blocks.
#[cfg(test)]
fn inflate(zlib: &[u8]) -> Result<Vec<u8>, String> {
    struct Reader<'a> {
        data: &'a [u8],
        pos: usize,
    }
    impl Reader<'_> {
        fn bit(&mut self) -> Result<u32, String> {
            let byte = self.data.get(self.pos / 8).ok_or("short deflate data")?;
            let bit = (byte >> (self.pos % 8)) & 1;
            self.pos += 1;
            Ok(bit as u32)
        }
        fn bits(&mut self, n: u32) -> Result<u32, String> {
            let mut v = 0;
            for i in 0..n {
                v |= self.bit()? << i;
            }
            Ok(v)
        }
        /// A fixed-code literal/length symbol.
        fn symbol(&mut self) -> Result<u32, String> {
            let mut code = 0;
            for len in 1..=9 {
                code = (code << 1) | self.bit()?;
                match (len, code) {
                    (7, 0..=0x17) => return Ok(code + 256),
                    (8, 0x30..=0xbf) => return Ok(code - 0x30),
                    (8, 0xc0..=0xc7) => return Ok(code - 0xc0 + 280),
                    (9, 0x190..=0x1ff) => return Ok(code - 0x190 + 144),
                    _ => {}
                }
            }
            Err("bad code".into())
        }
    }
    let data = zlib
        .get(2..zlib.len().saturating_sub(4))
        .ok_or("short zlib")?;
    let mut r = Reader { data, pos: 0 };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = r.bit()?;
        if r.bits(2)? != 1 {
            return Err("not a fixed-Huffman block".into());
        }
        loop {
            let symbol = r.symbol()?;
            match symbol {
                0..=255 => out.push(symbol as u8),
                256 => break,
                _ => {
                    let (base, extra) = LENGTHS[(symbol - 257) as usize];
                    let len = base + r.bits(extra)?;
                    let mut code = 0;
                    for _ in 0..5 {
                        code = (code << 1) | r.bit()?;
                    }
                    let &(dist, _) = DISTANCES.get(code as usize).ok_or("far distance")?;
                    let start = out.len().checked_sub(dist as usize).ok_or("bad distance")?;
                    for k in 0..len as usize {
                        out.push(out[start + k]);
                    }
                }
            }
        }
        if last == 1 {
            break;
        }
    }
    let expected = u32::from_be_bytes(zlib[zlib.len() - 4..].try_into().unwrap());
    if adler32(&out) != expected {
        return Err("bad Adler-32".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        // Flat runs, a gradient and noise, at odd sizes.
        for (w, h) in [(1, 1), (7, 3), (64, 40)] {
            let mut rgb = Vec::new();
            let mut seed = 12345u32;
            for y in 0..h {
                for x in 0..w {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    let noise = (seed >> 16) as u8;
                    let px = match (x + y) % 3 {
                        0 => [10, 20, 30],
                        1 => [(x * 4) as u8, (y * 6) as u8, 200],
                        _ => [noise, noise.wrapping_mul(3), 7],
                    };
                    rgb.extend_from_slice(&px);
                }
            }
            let png = encode(&rgb, w, h);
            assert_eq!(decode(&png), Ok((w, h, rgb)));
        }
    }

    #[test]
    fn long_runs_compress() {
        let rgb = vec![0x13u8; 320 * 480 * 3];
        let png = encode(&rgb, 320, 480);
        // A run per row: about 9 bytes a row, against 961 raw.
        assert!(png.len() < 8192, "{} bytes", png.len());
        assert_eq!(decode(&png).unwrap().2, rgb);
    }

    #[test]
    fn checksums() {
        // The standard check values.
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    }
}
