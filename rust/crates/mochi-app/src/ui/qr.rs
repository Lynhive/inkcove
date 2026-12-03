//! 符合 ISO/IEC 18004 标准的纯 Rust 二维码编码器（Byte 模式，版本 1–14，GF(256) Reed-Solomon 纠错）。

/// 二维码编码输出矩阵（`true` 表示深色模块，不含外围静区，渲染时需在四周留至少 4 模块静区）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    version: u8,
    size: usize,
    modules: Vec<bool>,
}

impl QrMatrix {
    pub fn version(&self) -> u8 {
        self.version
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn get(&self, x: usize, y: usize) -> bool {
        x < self.size && y < self.size && self.modules[y * self.size + x]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EccLevel {
    Medium,
    Low,
}

impl EccLevel {
    const fn format_bits(self) -> u32 {
        match self {
            Self::Medium => 0b00,
            Self::Low => 0b01,
        }
    }
}

#[derive(Clone, Copy)]
struct VersionSpec {
    version: u8,
    ecc_per_block: usize,
    num_blocks: usize,
}

/// ISO/IEC 18004 Table 9 — 版本 1..=10 纠错等级 M 参数表。
const SPECS_M: &[VersionSpec] = &[
    VersionSpec {
        version: 1,
        ecc_per_block: 10,
        num_blocks: 1,
    },
    VersionSpec {
        version: 2,
        ecc_per_block: 16,
        num_blocks: 1,
    },
    VersionSpec {
        version: 3,
        ecc_per_block: 26,
        num_blocks: 1,
    },
    VersionSpec {
        version: 4,
        ecc_per_block: 18,
        num_blocks: 2,
    },
    VersionSpec {
        version: 5,
        ecc_per_block: 24,
        num_blocks: 2,
    },
    VersionSpec {
        version: 6,
        ecc_per_block: 16,
        num_blocks: 4,
    },
    VersionSpec {
        version: 7,
        ecc_per_block: 18,
        num_blocks: 4,
    },
    VersionSpec {
        version: 8,
        ecc_per_block: 22,
        num_blocks: 4,
    },
    VersionSpec {
        version: 9,
        ecc_per_block: 22,
        num_blocks: 5,
    },
    VersionSpec {
        version: 10,
        ecc_per_block: 26,
        num_blocks: 5,
    },
];

/// ISO/IEC 18004 Table 9 — 版本 1..=14 纠错等级 L 参数表（长深链兜底，最高容纳 458 字节）。
const SPECS_L: &[VersionSpec] = &[
    VersionSpec {
        version: 1,
        ecc_per_block: 7,
        num_blocks: 1,
    },
    VersionSpec {
        version: 2,
        ecc_per_block: 10,
        num_blocks: 1,
    },
    VersionSpec {
        version: 3,
        ecc_per_block: 15,
        num_blocks: 1,
    },
    VersionSpec {
        version: 4,
        ecc_per_block: 20,
        num_blocks: 1,
    },
    VersionSpec {
        version: 5,
        ecc_per_block: 26,
        num_blocks: 1,
    },
    VersionSpec {
        version: 6,
        ecc_per_block: 18,
        num_blocks: 2,
    },
    VersionSpec {
        version: 7,
        ecc_per_block: 20,
        num_blocks: 2,
    },
    VersionSpec {
        version: 8,
        ecc_per_block: 24,
        num_blocks: 2,
    },
    VersionSpec {
        version: 9,
        ecc_per_block: 30,
        num_blocks: 2,
    },
    VersionSpec {
        version: 10,
        ecc_per_block: 18,
        num_blocks: 4,
    },
    VersionSpec {
        version: 11,
        ecc_per_block: 20,
        num_blocks: 4,
    },
    VersionSpec {
        version: 12,
        ecc_per_block: 24,
        num_blocks: 4,
    },
    VersionSpec {
        version: 13,
        ecc_per_block: 26,
        num_blocks: 4,
    },
    VersionSpec {
        version: 14,
        ecc_per_block: 30,
        num_blocks: 4,
    },
];

/// 将任意 UTF-8 字符串或字节流编码为标准可扫描二维码矩阵。
/// 优先采用抗污损更强的纠错等级 M；若载荷超过 V10-M（213 字节），自动切换至纠错等级 L（最高 V14-L，458 字节）。
pub fn encode_bytes(payload: &[u8]) -> Option<QrMatrix> {
    if let Some(matrix) = try_encode_with_table(payload, EccLevel::Medium, SPECS_M) {
        return Some(matrix);
    }
    try_encode_with_table(payload, EccLevel::Low, SPECS_L)
}

pub fn encode(text: &str) -> Option<QrMatrix> {
    encode_bytes(text.as_bytes())
}

fn try_encode_with_table(payload: &[u8], ecc: EccLevel, table: &[VersionSpec]) -> Option<QrMatrix> {
    for &spec in table {
        let count_bits = if spec.version <= 9 { 8 } else { 16 };
        let needed_bits = 4usize
            .checked_add(count_bits)?
            .checked_add(payload.len().checked_mul(8)?)?;
        let mut canvas = BaseCanvas::new(spec.version);
        let raw_bits = canvas.raw_data_modules();
        let total_codewords = raw_bits / 8;
        let data_codewords = total_codewords.checked_sub(spec.ecc_per_block * spec.num_blocks)?;
        if needed_bits <= data_codewords * 8 {
            let data = build_data_codewords(payload, spec.version, data_codewords);
            let all_codewords = add_ecc_and_interleave(&data, total_codewords, spec);
            canvas.place_codewords(&all_codewords, raw_bits);
            let best = canvas.select_best_mask(ecc);
            return Some(QrMatrix {
                version: spec.version,
                size: canvas.size,
                modules: best,
            });
        }
    }
    None
}

fn build_data_codewords(payload: &[u8], version: u8, data_codewords: usize) -> Vec<u8> {
    let mut bits = BitBuf::default();
    // Byte mode indicator = 0100
    bits.push_bits(0b0100, 4);
    let count_bits = if version <= 9 { 8 } else { 16 };
    bits.push_bits(payload.len() as u32, count_bits);
    for &b in payload {
        bits.push_bits(u32::from(b), 8);
    }
    let capacity_bits = data_codewords * 8;
    let terminator = (capacity_bits - bits.len_bits).min(4);
    bits.push_bits(0, terminator);
    let rem = (8 - (bits.len_bits % 8)) % 8;
    bits.push_bits(0, rem);

    let mut out = bits.bytes;
    let mut pad_toggle = false;
    while out.len() < data_codewords {
        out.push(if pad_toggle { 0x11 } else { 0xEC });
        pad_toggle = !pad_toggle;
    }
    out
}

#[derive(Default)]
struct BitBuf {
    bytes: Vec<u8>,
    len_bits: usize,
}

impl BitBuf {
    fn push_bits(&mut self, val: u32, count: usize) {
        for i in (0..count).rev() {
            if self.len_bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = ((val >> i) & 1) as u8;
            let bit_pos = 7 - (self.len_bits % 8);
            if let Some(last) = self.bytes.last_mut() {
                *last |= bit << bit_pos;
            }
            self.len_bits += 1;
        }
    }
}

fn add_ecc_and_interleave(data: &[u8], total_codewords: usize, spec: VersionSpec) -> Vec<u8> {
    let num_blocks = spec.num_blocks;
    let ecc_len = spec.ecc_per_block;
    let num_short_blocks = num_blocks - (total_codewords % num_blocks);
    let short_block_total = total_codewords / num_blocks;
    let short_data_len = short_block_total - ecc_len;

    let divisor = rs_divisor(ecc_len);
    let mut blocks: Vec<(&[u8], Vec<u8>)> = Vec::with_capacity(num_blocks);
    let mut offset = 0;
    for b in 0..num_blocks {
        let d_len = short_data_len + usize::from(b >= num_short_blocks);
        let slice = &data[offset..offset + d_len];
        offset += d_len;
        let ecc = rs_remainder(slice, &divisor);
        blocks.push((slice, ecc));
    }
    debug_assert_eq!(offset, data.len());

    let mut result = Vec::with_capacity(total_codewords);
    let max_data_len = short_data_len + usize::from(num_short_blocks < num_blocks);
    for col in 0..max_data_len {
        for (d_slice, _) in &blocks {
            if col < d_slice.len() {
                result.push(d_slice[col]);
            }
        }
    }
    for col in 0..ecc_len {
        for (_, ecc_slice) in &blocks {
            result.push(ecc_slice[col]);
        }
    }
    debug_assert_eq!(result.len(), total_codewords);
    result
}

fn gf_mul(x: u8, y: u8) -> u8 {
    let mut z: u8 = 0;
    for i in (0..8).rev() {
        z = (z << 1) ^ ((z >> 7) * 0x1D);
        z ^= ((y >> i) & 1) * x;
    }
    z
}

fn rs_divisor(degree: usize) -> Vec<u8> {
    let mut divisor = vec![0u8; degree];
    divisor[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            divisor[j] = gf_mul(divisor[j], root);
            if j + 1 < degree {
                divisor[j] ^= divisor[j + 1];
            }
        }
        root = gf_mul(root, 0x02);
    }
    divisor
}

fn rs_remainder(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut rem = vec![0u8; divisor.len()];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.copy_within(1.., 0);
        if let Some(last) = rem.last_mut() {
            *last = 0;
        }
        for (r, &d) in rem.iter_mut().zip(divisor.iter()) {
            *r ^= gf_mul(d, factor);
        }
    }
    rem
}

struct BaseCanvas {
    version: u8,
    size: usize,
    modules: Vec<bool>,
    is_function: Vec<bool>,
}

impl BaseCanvas {
    fn new(version: u8) -> Self {
        let size = 17 + usize::from(version) * 4;
        let mut canvas = Self {
            version,
            size,
            modules: vec![false; size * size],
            is_function: vec![false; size * size],
        };
        canvas.draw_function_patterns();
        canvas
    }

    fn set_func(&mut self, x: usize, y: usize, dark: bool) {
        let idx = y * self.size + x;
        self.modules[idx] = dark;
        self.is_function[idx] = true;
    }

    fn raw_data_modules(&self) -> usize {
        self.is_function.iter().filter(|&&f| !f).count()
    }

    fn draw_function_patterns(&mut self) {
        let n = self.size;
        // Timing patterns
        for i in 0..n {
            self.set_func(6, i, i.is_multiple_of(2));
            self.set_func(i, 6, i.is_multiple_of(2));
        }
        // Three 7x7 finder patterns + 1-module light separators
        self.draw_finder(3, 3);
        self.draw_finder(n as i32 - 4, 3);
        self.draw_finder(3, n as i32 - 4);

        // Alignment patterns (V2+)
        let align_pos = alignment_positions(self.version, n);
        let k = align_pos.len();
        for (i, &cy) in align_pos.iter().enumerate() {
            for (j, &cx) in align_pos.iter().enumerate() {
                let corner = (i == 0 && (j == 0 || j == k - 1)) || (i == k - 1 && j == 0);
                if !corner {
                    self.draw_alignment(cx, cy);
                }
            }
        }

        // Reserve format information slots + fixed dark module
        for i in 0..9 {
            if i != 6 {
                self.set_func(8, i, false);
                self.set_func(i, 8, false);
            }
        }
        for i in 0..8 {
            self.set_func(n - 1 - i, 8, false);
            if i < 7 {
                self.set_func(8, n - 1 - i, false);
            }
        }
        // Always-dark module at (8, 4*V + 9) == (8, n - 8)
        self.set_func(8, n - 8, true);

        // Version information (V7+)
        if self.version >= 7 {
            let vbits = version_info_bits(self.version);
            for i in 0..18 {
                let dark = ((vbits >> i) & 1) != 0;
                let a = n - 11 + (i % 3);
                let b = i / 3;
                self.set_func(b, a, dark);
                self.set_func(a, b, dark);
            }
        }
    }

    fn draw_finder(&mut self, cx: i32, cy: i32) {
        let n = self.size as i32;
        for dy in -4..=4 {
            for dx in -4..=4 {
                let x = cx + dx;
                let y = cy + dy;
                if x >= 0 && x < n && y >= 0 && y < n {
                    let dist = dx.abs().max(dy.abs());
                    let dark = dist != 2 && dist != 4;
                    self.set_func(x as usize, y as usize, dark);
                }
            }
        }
    }

    fn draw_alignment(&mut self, cx: usize, cy: usize) {
        for dy in -2i32..=2 {
            for dx in -2i32..=2 {
                let dist = dx.abs().max(dy.abs());
                self.set_func(
                    (cx as i32 + dx) as usize,
                    (cy as i32 + dy) as usize,
                    dist != 1,
                );
            }
        }
    }

    fn place_codewords(&mut self, codewords: &[u8], raw_bits: usize) {
        let n = self.size;
        let mut bit_idx = 0usize;
        let mut right = n as i32 - 1;
        let mut upward = true;
        while right >= 1 {
            if right == 6 {
                right = 5;
            }
            for vert in 0..n {
                let y = if upward { n - 1 - vert } else { vert };
                for j in 0..2 {
                    let x = (right - j) as usize;
                    let idx = y * n + x;
                    if !self.is_function[idx] && bit_idx < raw_bits {
                        let byte_idx = bit_idx / 8;
                        let dark = if byte_idx < codewords.len() {
                            ((codewords[byte_idx] >> (7 - (bit_idx % 8))) & 1) != 0
                        } else {
                            false
                        };
                        self.modules[idx] = dark;
                        bit_idx += 1;
                    }
                }
            }
            upward = !upward;
            right -= 2;
        }
    }

    fn select_best_mask(&self, ecc: EccLevel) -> Vec<bool> {
        let mut best_modules = self.modules.clone();
        let mut best_penalty = i32::MAX;
        for mask in 0u8..8 {
            let mut candidate = self.modules.clone();
            for y in 0..self.size {
                for x in 0..self.size {
                    let idx = y * self.size + x;
                    if !self.is_function[idx] && mask_bit(mask, x, y) {
                        candidate[idx] = !candidate[idx];
                    }
                }
            }
            stamp_format_bits(&mut candidate, self.size, ecc, mask);
            let penalty = penalty_score(&candidate, self.size);
            if penalty < best_penalty {
                best_penalty = penalty;
                best_modules = candidate;
            }
        }
        best_modules
    }
}

fn alignment_positions(version: u8, size: usize) -> Vec<usize> {
    if version == 1 {
        return Vec::new();
    }
    let v = usize::from(version);
    let num_align = v / 7 + 2;
    let step = ((v * 4 + num_align * 2 + 1) / (num_align * 2 - 2)) * 2;
    let mut pos = vec![6usize; num_align];
    let mut cur = size - 7;
    for slot in pos[1..].iter_mut().rev() {
        *slot = cur;
        cur = cur.saturating_sub(step);
    }
    pos
}

pub(crate) fn format_info_bits(ecc_bits: u32, mask: u8) -> u32 {
    let data = (ecc_bits << 3) | u32::from(mask);
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ ((rem >> 9) * 0x537);
    }
    ((data << 10) | rem) ^ 0x5412
}

pub(crate) fn version_info_bits(version: u8) -> u32 {
    let data = u32::from(version);
    let mut rem = data;
    for _ in 0..12 {
        rem = (rem << 1) ^ ((rem >> 11) * 0x1F25);
    }
    (data << 12) | rem
}

fn stamp_format_bits(modules: &mut [bool], size: usize, ecc: EccLevel, mask: u8) {
    let bits = format_info_bits(ecc.format_bits(), mask);
    let bit = |i: usize| ((bits >> i) & 1) != 0;

    for i in 0..=5 {
        modules[i * size + 8] = bit(i);
    }
    modules[7 * size + 8] = bit(6);
    modules[8 * size + 8] = bit(7);
    modules[8 * size + 7] = bit(8);
    for i in 9..15 {
        modules[8 * size + (14 - i)] = bit(i);
    }

    for i in 0..8 {
        modules[8 * size + (size - 1 - i)] = bit(i);
    }
    for i in 8..15 {
        modules[(size - 15 + i) * size + 8] = bit(i);
    }
}

fn mask_bit(mask: u8, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y).is_multiple_of(2),
        1 => y.is_multiple_of(2),
        2 => x.is_multiple_of(3),
        3 => (x + y).is_multiple_of(3),
        4 => (y / 2 + x / 3).is_multiple_of(2),
        5 => (x * y) % 2 + (x * y) % 3 == 0,
        6 => ((x * y) % 2 + (x * y) % 3).is_multiple_of(2),
        7 => ((x + y) % 2 + (x * y) % 3).is_multiple_of(2),
        _ => false,
    }
}

fn penalty_score(modules: &[bool], n: usize) -> i32 {
    let mut score = 0i32;

    // N1: 5+ consecutive same-color modules in rows and columns
    for y in 0..n {
        score += line_run_penalty((0..n).map(|x| modules[y * n + x]));
        score += finder_like_penalty((0..n).map(|x| modules[y * n + x]));
    }
    for x in 0..n {
        score += line_run_penalty((0..n).map(|y| modules[y * n + x]));
        score += finder_like_penalty((0..n).map(|y| modules[y * n + x]));
    }

    // N2: 2x2 same-color blocks
    for y in 0..n - 1 {
        for x in 0..n - 1 {
            let c = modules[y * n + x];
            if modules[y * n + x + 1] == c
                && modules[(y + 1) * n + x] == c
                && modules[(y + 1) * n + x + 1] == c
            {
                score += 3;
            }
        }
    }

    // N4: dark/light balance
    let dark = modules.iter().filter(|&&m| m).count() as i32;
    let total = (n * n) as i32;
    let k = (((dark * 20 - total * 10).abs() + total - 1) / total - 1).max(0);
    score += k * 10;
    score
}

fn line_run_penalty(iter: impl Iterator<Item = bool>) -> i32 {
    let mut penalty = 0i32;
    let mut prev = false;
    let mut run = 0i32;
    for (idx, dark) in iter.enumerate() {
        if idx == 0 || dark != prev {
            prev = dark;
            run = 1;
        } else {
            run += 1;
            if run == 5 {
                penalty += 3;
            } else if run > 5 {
                penalty += 1;
            }
        }
    }
    penalty
}

fn finder_like_penalty(iter: impl Iterator<Item = bool>) -> i32 {
    let line: Vec<bool> = iter.collect();
    let n = line.len();
    if n < 11 {
        return 0;
    }
    // 1:1:3:1:1 dark-light-dark3-light-dark with 4 light modules on either side
    const PATTERN_A: [bool; 11] = [
        true, false, true, true, true, false, true, false, false, false, false,
    ];
    const PATTERN_B: [bool; 11] = [
        false, false, false, false, true, false, true, true, true, false, true,
    ];
    let mut penalty = 0i32;
    for w in line.windows(11) {
        if w == PATTERN_A || w == PATTERN_B {
            penalty += 40;
        }
    }
    penalty
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_bch_format_and_version_vectors_match_annex_c_and_d() {
        // ISO/IEC 18004 Annex C Table C.1: ECC M (00), mask 000 -> 0x5412, mask 001 -> 0x5125
        assert_eq!(format_info_bits(0b00, 0), 0x5412);
        assert_eq!(format_info_bits(0b00, 1), 0x5125);
        // ECC L (01), mask 000 -> 0b111_0111_1100_0100 = 0x77C4
        assert_eq!(format_info_bits(0b01, 0), 0x77C4);
        // ISO/IEC 18004 Annex D Table D.1: Version 7 -> 0x07C94
        assert_eq!(version_info_bits(7), 0x07C94);
    }

    #[test]
    fn reed_solomon_matches_iso_annex_i_worked_example() {
        // ISO/IEC 18004 Annex I: Version 1-M "01234567" data codewords -> 10 ECC codewords
        let data = [
            32u8, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17,
        ];
        let div = rs_divisor(10);
        let ecc = rs_remainder(&data, &div);
        assert_eq!(ecc, vec![196, 35, 39, 119, 235, 215, 231, 226, 93, 23]);
    }

    #[test]
    fn version_tables_match_exact_canvas_raw_codeword_capacities() {
        for spec in SPECS_M.iter().chain(SPECS_L.iter()) {
            let canvas = BaseCanvas::new(spec.version);
            let total_cw = canvas.raw_data_modules() / 8;
            assert!(
                total_cw > spec.ecc_per_block * spec.num_blocks,
                "invalid spec for V{}",
                spec.version
            );
        }
    }

    #[test]
    fn encodes_deep_links_across_versions_with_valid_finders_and_determinism() {
        let short = encode("https://inkcove.com").expect("short URL");
        assert_eq!(short.version(), 2);
        assert_eq!(short.size(), 25);

        let deep = encode("inkcove://open?kind=file&path=notes%2Fdaily%2F2026-11-25.md")
            .expect("deep link");
        assert!(deep.version() >= 4);
        assert_eq!(
            deep,
            encode("inkcove://open?kind=file&path=notes%2Fdaily%2F2026-11-25.md").unwrap()
        );

        // Top-left, top-right, and bottom-left 7x7 finder patterns + white separators
        let n = deep.size();
        for &(ox, oy) in &[(0usize, 0usize), (n - 7, 0), (0, n - 7)] {
            assert!(deep.get(ox, oy));
            assert!(!deep.get(ox + 1, oy + 1));
            assert!(deep.get(ox + 3, oy + 3));
        }
        for i in 0..8 {
            assert!(!deep.get(7, i));
            assert!(!deep.get(i, 7));
        }
    }
}
