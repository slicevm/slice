//! RFC 7541 HPACK header compression & decompression with bounded dynamic table (`<= 4 KiB`)
//! and full RFC 7541 Appendix B Huffman decoding.

use super::frame::{DEFAULT_HEADER_TABLE_SIZE, DEFAULT_MAX_HEADER_LIST_SIZE, error_code};
use std::collections::VecDeque;

/// RFC 7541 Appendix A Static Table (1-indexed: entry 1 is at index 0).
pub const STATIC_TABLE: [(&str, &str); 61] = [
    (":authority", ""),
    (":method", "GET"),
    (":method", "POST"),
    (":path", "/"),
    (":path", "/index.html"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "200"),
    (":status", "204"),
    (":status", "206"),
    (":status", "304"),
    (":status", "400"),
    (":status", "404"),
    (":status", "500"),
    ("accept-charset", ""),
    ("accept-encoding", "gzip, deflate"),
    ("accept-language", ""),
    ("accept-ranges", ""),
    ("accept", ""),
    ("access-control-allow-origin", ""),
    ("age", ""),
    ("allow", ""),
    ("authorization", ""),
    ("cache-control", ""),
    ("content-disposition", ""),
    ("content-encoding", ""),
    ("content-language", ""),
    ("content-length", ""),
    ("content-location", ""),
    ("content-range", ""),
    ("content-type", ""),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("expect", ""),
    ("expires", ""),
    ("from", ""),
    ("host", ""),
    ("if-match", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("if-range", ""),
    ("if-unmodified-since", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("max-forwards", ""),
    ("proxy-authenticate", ""),
    ("proxy-authorization", ""),
    ("range", ""),
    ("referer", ""),
    ("refresh", ""),
    ("retry-after", ""),
    ("server", ""),
    ("set-cookie", ""),
    ("strict-transport-security", ""),
    ("transfer-encoding", ""),
    ("user-agent", ""),
    ("vary", ""),
    ("via", ""),
    ("www-authenticate", ""),
];

/// Bounded HPACK decoder maintaining a dynamic table capped at `max_table_size` (`<= 4,096 B`).
#[derive(Debug, Clone)]
pub struct HpackDecoder {
    dynamic: VecDeque<(String, String)>,
    dynamic_bytes: usize,
    max_table_size: usize,
    hard_max_table_size: usize,
    max_header_list_size: usize,
}

impl Default for HpackDecoder {
    fn default() -> Self {
        Self::new(DEFAULT_HEADER_TABLE_SIZE, DEFAULT_MAX_HEADER_LIST_SIZE)
    }
}

impl HpackDecoder {
    pub fn new(max_table_size: usize, max_header_list_size: usize) -> Self {
        Self {
            dynamic: VecDeque::new(),
            dynamic_bytes: 0,
            max_table_size,
            hard_max_table_size: max_table_size,
            max_header_list_size,
        }
    }

    pub fn set_max_table_size(&mut self, new_max: usize) {
        self.hard_max_table_size = new_max;
        if self.max_table_size > new_max {
            self.max_table_size = new_max;
            self.evict_to_fit();
        }
    }

    fn evict_to_fit(&mut self) {
        while self.dynamic_bytes > self.max_table_size {
            if let Some((k, v)) = self.dynamic.pop_back() {
                self.dynamic_bytes = self.dynamic_bytes.saturating_sub(k.len() + v.len() + 32);
            } else {
                self.dynamic_bytes = 0;
                break;
            }
        }
    }

    fn insert(&mut self, name: String, value: String) {
        let entry_size = name.len() + value.len() + 32;
        if entry_size > self.max_table_size {
            self.dynamic.clear();
            self.dynamic_bytes = 0;
            return;
        }
        while self.dynamic_bytes + entry_size > self.max_table_size {
            if let Some((k, v)) = self.dynamic.pop_back() {
                self.dynamic_bytes = self.dynamic_bytes.saturating_sub(k.len() + v.len() + 32);
            } else {
                break;
            }
        }
        self.dynamic.push_front((name, value));
        self.dynamic_bytes += entry_size;
    }

    fn lookup(&self, idx: usize) -> Result<(&str, &str), u32> {
        if idx == 0 {
            return Err(error_code::COMPRESSION_ERROR);
        }
        if idx <= STATIC_TABLE.len() {
            return Ok(STATIC_TABLE[idx - 1]);
        }
        let dyn_idx = idx - STATIC_TABLE.len() - 1;
        self.dynamic
            .get(dyn_idx)
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .ok_or(error_code::COMPRESSION_ERROR)
    }

    /// Decodes an HPACK header block into `(name, value)` pairs.
    pub fn decode(&mut self, block: &[u8]) -> Result<Vec<(String, String)>, u32> {
        let mut out = Vec::with_capacity(16);
        let mut pos = 0usize;
        let mut total_list_bytes = 0usize;
        let mut allow_size_update = true;

        while pos < block.len() {
            let b = block[pos];
            if (b & 0x80) != 0 {
                // 6.1 Indexed Header Field Representation
                allow_size_update = false;
                let idx = decode_int(block, &mut pos, 7)?;
                let (k, v) = self.lookup(idx)?;
                let (ks, vs) = (k.to_string(), v.to_string());
                total_list_bytes = total_list_bytes.saturating_add(ks.len() + vs.len() + 32);
                if total_list_bytes > self.max_header_list_size {
                    return Err(error_code::COMPRESSION_ERROR);
                }
                out.push((ks, vs));
            } else if (b & 0xC0) == 0x40 {
                // 6.2.1 Literal Header Field with Incremental Indexing
                allow_size_update = false;
                let idx = decode_int(block, &mut pos, 6)?;
                let name = if idx == 0 {
                    decode_string(block, &mut pos, self.max_header_list_size)?
                } else {
                    self.lookup(idx)?.0.to_string()
                };
                let value = decode_string(block, &mut pos, self.max_header_list_size)?;
                total_list_bytes = total_list_bytes.saturating_add(name.len() + value.len() + 32);
                if total_list_bytes > self.max_header_list_size {
                    return Err(error_code::COMPRESSION_ERROR);
                }
                self.insert(name.clone(), value.clone());
                out.push((name, value));
            } else if (b & 0xE0) == 0x20 {
                // 6.3 Dynamic Table Size Update (only allowed at start of header block)
                if !allow_size_update {
                    return Err(error_code::COMPRESSION_ERROR);
                }
                let new_size = decode_int(block, &mut pos, 5)?;
                if new_size > self.hard_max_table_size {
                    return Err(error_code::COMPRESSION_ERROR);
                }
                self.max_table_size = new_size;
                self.evict_to_fit();
            } else {
                // 6.2.2 / 6.2.3 Literal Header Field without Indexing / Never Indexed
                allow_size_update = false;
                let idx = decode_int(block, &mut pos, 4)?;
                let name = if idx == 0 {
                    decode_string(block, &mut pos, self.max_header_list_size)?
                } else {
                    self.lookup(idx)?.0.to_string()
                };
                let value = decode_string(block, &mut pos, self.max_header_list_size)?;
                total_list_bytes = total_list_bytes.saturating_add(name.len() + value.len() + 32);
                if total_list_bytes > self.max_header_list_size {
                    return Err(error_code::COMPRESSION_ERROR);
                }
                out.push((name, value));
            }
        }
        Ok(out)
    }
}

/// Fast stateless HPACK encoder using static-table single-byte opcodes & static name indices.
pub fn encode_headers(headers: &[(&str, &str)], out: &mut Vec<u8>) {
    for &(name, value) in headers {
        // Exact static match -> single-byte indexed opcode (0x80 | idx).
        if let Some(exact_idx) = find_static_exact(name, value) {
            encode_int(out, 0x80, 7, exact_idx);
            continue;
        }
        // Static name match -> literal without indexing (0x00 | idx, 4-bit prefix).
        if let Some(name_idx) = find_static_name(name) {
            encode_int(out, 0x00, 4, name_idx);
            encode_raw_string(out, value.as_bytes());
        } else {
            // Literal without indexing, new name.
            out.push(0x00);
            encode_raw_string(out, name.as_bytes());
            encode_raw_string(out, value.as_bytes());
        }
    }
}

/// Fast response header encoder for HTTP/2 server responses.
pub fn encode_response_headers(status: u16, headers: &[(String, String)], out: &mut Vec<u8>) {
    // Fast single-byte `:status` opcodes for common HTTP status codes.
    match status {
        200 => out.push(0x88),
        204 => out.push(0x89),
        206 => out.push(0x8a),
        304 => out.push(0x8b),
        400 => out.push(0x8c),
        404 => out.push(0x8d),
        500 => out.push(0x8e),
        other => {
            encode_int(out, 0x00, 4, 8); // :status static name index = 8
            let mut tmp = itoa::Buffer::new();
            encode_raw_string(out, tmp.format(other).as_bytes());
        }
    }

    for (k, v) in headers {
        let lower = k.to_ascii_lowercase();
        // Skip HTTP/1.1 connection-specific headers forbidden in HTTP/2 (RFC 9113 Section 8.2.2).
        if matches!(
            lower.as_str(),
            "connection" | "keep-alive" | "proxy-connection" | "transfer-encoding" | "upgrade"
        ) {
            continue;
        }
        if let Some(name_idx) = find_static_name(&lower) {
            encode_int(out, 0x00, 4, name_idx);
            encode_raw_string(out, v.as_bytes());
        } else {
            out.push(0x00);
            encode_raw_string(out, lower.as_bytes());
            encode_raw_string(out, v.as_bytes());
        }
    }
}

#[inline]
fn find_static_exact(name: &str, value: &str) -> Option<usize> {
    match (name, value) {
        (":method", "GET") => Some(2),
        (":method", "POST") => Some(3),
        (":path", "/") => Some(4),
        (":path", "/index.html") => Some(5),
        (":scheme", "http") => Some(6),
        (":scheme", "https") => Some(7),
        (":status", "200") => Some(8),
        (":status", "204") => Some(9),
        (":status", "206") => Some(10),
        (":status", "304") => Some(11),
        (":status", "400") => Some(12),
        (":status", "404") => Some(13),
        (":status", "500") => Some(14),
        ("accept-encoding", "gzip, deflate") => Some(16),
        _ => None,
    }
}

#[inline]
fn find_static_name(name: &str) -> Option<usize> {
    match name {
        ":authority" => Some(1),
        ":method" => Some(2),
        ":path" => Some(4),
        ":scheme" => Some(6),
        ":status" => Some(8),
        "accept-encoding" => Some(16),
        "accept" => Some(19),
        "access-control-allow-origin" => Some(20),
        "authorization" => Some(23),
        "cache-control" => Some(24),
        "content-encoding" => Some(26),
        "content-length" => Some(28),
        "content-type" => Some(31),
        "cookie" => Some(32),
        "date" => Some(33),
        "etag" => Some(34),
        "location" => Some(46),
        "server" => Some(54),
        "set-cookie" => Some(55),
        "user-agent" => Some(58),
        "vary" => Some(59),
        _ => None,
    }
}

fn encode_int(out: &mut Vec<u8>, prefix_bits: u8, n: u8, value: usize) {
    let max_prefix = (1usize << n) - 1;
    if value < max_prefix {
        out.push(prefix_bits | (value as u8));
        return;
    }
    out.push(prefix_bits | (max_prefix as u8));
    let mut rem = value - max_prefix;
    while rem >= 128 {
        out.push(((rem & 0x7F) as u8) | 0x80);
        rem >>= 7;
    }
    out.push(rem as u8);
}

#[inline]
fn encode_raw_string(out: &mut Vec<u8>, bytes: &[u8]) {
    encode_int(out, 0x00, 7, bytes.len());
    out.extend_from_slice(bytes);
}

fn decode_int(buf: &[u8], pos: &mut usize, n: u8) -> Result<usize, u32> {
    if *pos >= buf.len() {
        return Err(error_code::COMPRESSION_ERROR);
    }
    let mask = ((1u16 << n) - 1) as u8;
    let mut val = (buf[*pos] & mask) as usize;
    *pos += 1;
    if val < mask as usize {
        return Ok(val);
    }
    let mut shift = 0u32;
    loop {
        if *pos >= buf.len() || shift >= 28 {
            return Err(error_code::COMPRESSION_ERROR);
        }
        let b = buf[*pos];
        *pos += 1;
        val = val
            .checked_add(((b & 0x7F) as usize) << shift)
            .ok_or(error_code::COMPRESSION_ERROR)?;
        if (b & 0x80) == 0 {
            return Ok(val);
        }
        shift += 7;
    }
}

fn decode_string(buf: &[u8], pos: &mut usize, max_len: usize) -> Result<String, u32> {
    if *pos >= buf.len() {
        return Err(error_code::COMPRESSION_ERROR);
    }
    let huffman = (buf[*pos] & 0x80) != 0;
    let len = decode_int(buf, pos, 7)?;
    if len > max_len || *pos + len > buf.len() {
        return Err(error_code::COMPRESSION_ERROR);
    }
    let raw = &buf[*pos..*pos + len];
    *pos += len;
    let bytes = if huffman {
        huffman_decode(raw, max_len)?
    } else {
        raw.to_vec()
    };
    String::from_utf8(bytes).map_err(|_| error_code::COMPRESSION_ERROR)
}

/// RFC 7541 Appendix B Huffman code table `(code, bit_len)` for symbols `0..=255` (EOS = 256).
const HUFFMAN_TABLE: [(u32, u8); 256] = [
    (0x1ff8, 13),
    (0x7fffd8, 23),
    (0xfffffe2, 28),
    (0xfffffe3, 28),
    (0xfffffe4, 28),
    (0xfffffe5, 28),
    (0xfffffe6, 28),
    (0xfffffe7, 28),
    (0xfffffe8, 28),
    (0xffffea, 24),
    (0x3ffffffc, 30),
    (0xfffffe9, 28),
    (0xfffffea, 28),
    (0x3ffffffd, 30),
    (0xfffffeb, 28),
    (0xfffffec, 28),
    (0xfffffed, 28),
    (0xfffffee, 28),
    (0xfffffef, 28),
    (0xffffff0, 28),
    (0xffffff1, 28),
    (0xffffff2, 28),
    (0x3ffffffe, 30),
    (0xffffff3, 28),
    (0xffffff4, 28),
    (0xffffff5, 28),
    (0xffffff6, 28),
    (0xffffff7, 28),
    (0xffffff8, 28),
    (0xffffff9, 28),
    (0xffffffa, 28),
    (0xffffffb, 28),
    (0x14, 6),
    (0x3f8, 10),
    (0x3f9, 10),
    (0xffa, 12),
    (0x1ff9, 13),
    (0x15, 6),
    (0xf8, 8),
    (0x7fa, 11),
    (0x3fa, 10),
    (0x3fb, 10),
    (0xf9, 8),
    (0x7fb, 11),
    (0xfa, 8),
    (0x16, 6),
    (0x17, 6),
    (0x18, 6),
    (0x0, 5),
    (0x1, 5),
    (0x2, 5),
    (0x19, 6),
    (0x1a, 6),
    (0x1b, 6),
    (0x1c, 6),
    (0x1d, 6),
    (0x1e, 6),
    (0x1f, 6),
    (0x5c, 7),
    (0xfb, 8),
    (0x7ffc, 15),
    (0x20, 6),
    (0xffb, 12),
    (0x3fc, 10),
    (0x1ffa, 13),
    (0x21, 6),
    (0x5d, 7),
    (0x5e, 7),
    (0x5f, 7),
    (0x60, 7),
    (0x61, 7),
    (0x62, 7),
    (0x63, 7),
    (0x64, 7),
    (0x65, 7),
    (0x66, 7),
    (0x67, 7),
    (0x68, 7),
    (0x69, 7),
    (0x6a, 7),
    (0x6b, 7),
    (0x6c, 7),
    (0x6d, 7),
    (0x6e, 7),
    (0x6f, 7),
    (0x70, 7),
    (0x71, 7),
    (0x72, 7),
    (0xfc, 8),
    (0x73, 7),
    (0xfd, 8),
    (0x1ffb, 13),
    (0x7fff0, 19),
    (0x1ffc, 13),
    (0x3ffc, 14),
    (0x22, 6),
    (0x7ffd, 15),
    (0x3, 5),
    (0x23, 6),
    (0x4, 5),
    (0x24, 6),
    (0x5, 5),
    (0x25, 6),
    (0x26, 6),
    (0x27, 6),
    (0x6, 5),
    (0x74, 7),
    (0x75, 7),
    (0x28, 6),
    (0x29, 6),
    (0x2a, 6),
    (0x7, 5),
    (0x2b, 6),
    (0x76, 7),
    (0x2c, 6),
    (0x8, 5),
    (0x9, 5),
    (0x2d, 6),
    (0x77, 7),
    (0x78, 7),
    (0x79, 7),
    (0x7a, 7),
    (0x7b, 7),
    (0x7ffe, 15),
    (0x7fc, 11),
    (0x3ffd, 14),
    (0x1ffd, 13),
    (0xffffffc, 28),
    (0xfffe6, 20),
    (0x3fffd2, 22),
    (0xfffe7, 20),
    (0xfffe8, 20),
    (0x3fffd3, 22),
    (0x3fffd4, 22),
    (0x3fffd5, 22),
    (0x7fffd9, 23),
    (0x3fffd6, 22),
    (0x7fffda, 23),
    (0x7fffdb, 23),
    (0x7fffdc, 23),
    (0x7fffdd, 23),
    (0x7fffde, 23),
    (0xffffeb, 24),
    (0x7fffdf, 23),
    (0xffffec, 24),
    (0xffffed, 24),
    (0x3fffd7, 22),
    (0x7fffe0, 23),
    (0xffffee, 24),
    (0x7fffe1, 23),
    (0x7fffe2, 23),
    (0x7fffe3, 23),
    (0x7fffe4, 23),
    (0x1fffdc, 21),
    (0x3fffd8, 22),
    (0x7fffe5, 23),
    (0x3fffd9, 22),
    (0x7fffe6, 23),
    (0x7fffe7, 23),
    (0xffffef, 24),
    (0x3fffda, 22),
    (0x1fffdd, 21),
    (0xfffe9, 20),
    (0x3fffdb, 22),
    (0x3fffdc, 22),
    (0x7fffe8, 23),
    (0x7fffe9, 23),
    (0x1fffde, 21),
    (0x7fffea, 23),
    (0x3fffdd, 22),
    (0x3fffde, 22),
    (0xfffff0, 24),
    (0x1fffdf, 21),
    (0x3fffdf, 22),
    (0x7fffeb, 23),
    (0x7fffec, 23),
    (0x1fffe0, 21),
    (0x1fffe1, 21),
    (0x3fffe0, 22),
    (0x1fffe2, 21),
    (0x7fffed, 23),
    (0x3fffe1, 22),
    (0x7fffee, 23),
    (0x7fffef, 23),
    (0xfffea, 20),
    (0x3fffe2, 22),
    (0x3fffe3, 22),
    (0x3fffe4, 22),
    (0x7ffff0, 23),
    (0x3fffe5, 22),
    (0x3fffe6, 22),
    (0x7ffff1, 23),
    (0x3ffffe0, 26),
    (0x3ffffe1, 26),
    (0xfffeb, 20),
    (0x7fff1, 19),
    (0x3fffe7, 22),
    (0x7ffff2, 23),
    (0x3fffe8, 22),
    (0x1ffffec, 25),
    (0x3ffffe2, 26),
    (0x3ffffe3, 26),
    (0x3ffffe4, 26),
    (0x7ffffde, 27),
    (0x7ffffdf, 27),
    (0x3ffffe5, 26),
    (0xfffff1, 24),
    (0x1ffffed, 25),
    (0x7fff2, 19),
    (0x1fffe3, 21),
    (0x3ffffe6, 26),
    (0x7ffffe0, 27),
    (0x7ffffe1, 27),
    (0x3ffffe7, 26),
    (0x7ffffe2, 27),
    (0xfffff2, 24),
    (0x1fffe4, 21),
    (0x1fffe5, 21),
    (0x3ffffe8, 26),
    (0x3ffffe9, 26),
    (0xffffffd, 28),
    (0x7ffffe3, 27),
    (0x7ffffe4, 27),
    (0x7ffffe5, 27),
    (0xfffec, 20),
    (0xfffff3, 24),
    (0xfffed, 20),
    (0x1fffe6, 21),
    (0x3fffe9, 22),
    (0x1fffe7, 21),
    (0x1fffe8, 21),
    (0x7ffff3, 23),
    (0x3fffea, 22),
    (0x3fffeb, 22),
    (0x1ffffee, 25),
    (0x1ffffef, 25),
    (0xfffff4, 24),
    (0xfffff5, 24),
    (0x3ffffea, 26),
    (0x7ffff4, 23),
    (0x3ffffeb, 26),
    (0x7ffffe6, 27),
    (0x3ffffec, 26),
    (0x3ffffed, 26),
    (0x7ffffe7, 27),
    (0x7ffffe8, 27),
    (0x7ffffe9, 27),
    (0x7ffffea, 27),
    (0x7ffffeb, 27),
    (0xffffffe, 28),
    (0x7ffffec, 27),
    (0x7ffffed, 27),
    (0x7ffffee, 27),
    (0x7ffffef, 27),
    (0x7fffff0, 27),
    (0x3ffffee, 26),
];

/// Binary trie node for compact RFC 7541 Huffman decoding.
#[derive(Clone, Copy)]
struct HuffNode {
    children: [u16; 2],
    symbol: i16, // -1 if internal node, 0..=255 if leaf
}

fn build_huffman_trie() -> Vec<HuffNode> {
    let mut nodes = Vec::with_capacity(512);
    nodes.push(HuffNode {
        children: [0, 0],
        symbol: -1,
    });
    for (sym, &(code, len)) in HUFFMAN_TABLE.iter().enumerate() {
        let mut cur = 0usize;
        for shift in (0..len).rev() {
            let bit = ((code >> shift) & 1) as usize;
            let next = nodes[cur].children[bit] as usize;
            if next == 0 {
                let new_idx = nodes.len() as u16;
                nodes.push(HuffNode {
                    children: [0, 0],
                    symbol: -1,
                });
                nodes[cur].children[bit] = new_idx;
                cur = new_idx as usize;
            } else {
                cur = next;
            }
        }
        nodes[cur].symbol = sym as i16;
    }
    nodes
}

static HUFFMAN_TRIE: std::sync::OnceLock<Vec<HuffNode>> = std::sync::OnceLock::new();

/// Decodes RFC 7541 Appendix B Huffman-encoded bytes, rejecting invalid padding or EOS.
pub fn huffman_decode(input: &[u8], max_out: usize) -> Result<Vec<u8>, u32> {
    let trie = HUFFMAN_TRIE.get_or_init(build_huffman_trie);
    let mut out = Vec::with_capacity(input.len() * 2);
    let mut cur = 0usize;
    let mut pending_bits = 0u32;
    let mut all_ones = true;

    for &byte in input {
        for shift in (0..8).rev() {
            let bit = ((byte >> shift) & 1) as usize;
            if bit == 0 {
                all_ones = false;
            }
            pending_bits += 1;
            let next = trie[cur].children[bit] as usize;
            if next == 0 {
                // Hit invalid code (or EOS 30-bit all-ones sequence).
                return Err(error_code::COMPRESSION_ERROR);
            }
            cur = next;
            let sym = trie[cur].symbol;
            if sym >= 0 {
                if out.len() >= max_out {
                    return Err(error_code::COMPRESSION_ERROR);
                }
                out.push(sym as u8);
                cur = 0;
                pending_bits = 0;
                all_ones = true;
            }
        }
    }

    // RFC 7541 Section 5.2: trailing padding must be <= 7 bits and all 1s.
    if pending_bits > 7 || !all_ones {
        return Err(error_code::COMPRESSION_ERROR);
    }
    Ok(out)
}
