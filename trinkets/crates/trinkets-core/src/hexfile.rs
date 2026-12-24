// SPDX-License-Identifier: GPL-3.0-or-later
//! Firmware image loaders/savers: Raw binary, Intel HEX (`.hex`/`.ihx`/`.eep`),
//! and Motorola S-Record (`.srec`/`.s19`/`.s28`/`.s37`/`.mot`).

use std::path::Path;

/// Detected or requested image file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    RawBinary,
    IntelHex,
    MotorolaSrec,
}

impl ImageFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::RawBinary => "Raw Binary",
            Self::IntelHex => "Intel HEX",
            Self::MotorolaSrec => "Motorola S-Record",
        }
    }
}

/// Decoded firmware image along with its detected format.
#[derive(Debug, Clone)]
pub struct LoadedImage {
    pub data: Vec<u8>,
    pub format: ImageFormat,
}

/// Guard against malformed/malicious sparse HEX files with huge address jumps (128 MiB cap).
const MAX_IMAGE_SIZE: usize = 128 * 1024 * 1024;

/// Load raw bytes from disk and decode Intel HEX or Motorola S-Record when appropriate.
///
/// - Files with `.hex` / `.ihx` extensions MUST parse as Intel HEX (returns an error rather than
///   silently loading ASCII text as binary).
/// - Files with `.srec` / `.s19` / `.s28` / `.s37` / `.mot` extensions MUST parse as S-Record.
/// - Files with `.eep` are parsed as Intel HEX if they start with `:` (otherwise raw binary).
/// - Any other extension is loaded as raw binary.
pub fn decode_image(path: &Path, raw: &[u8], fill: u8) -> Result<LoadedImage, String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let first_non_ws = raw
        .iter()
        .copied()
        .find(|b| !b.is_ascii_whitespace() && *b != 0xef && *b != 0xbb && *b != 0xbf);

    match ext.as_str() {
        "hex" | "ihx" => {
            let text = std::str::from_utf8(raw)
                .map_err(|_| "Intel HEX file contains invalid UTF-8".to_string())?;
            let data = parse_intel_hex(text, fill)?;
            Ok(LoadedImage {
                data,
                format: ImageFormat::IntelHex,
            })
        }
        "srec" | "s19" | "s28" | "s37" | "mot" => {
            let text = std::str::from_utf8(raw)
                .map_err(|_| "Motorola S-Record file contains invalid UTF-8".to_string())?;
            let data = parse_srec(text, fill)?;
            Ok(LoadedImage {
                data,
                format: ImageFormat::MotorolaSrec,
            })
        }
        "eep" if first_non_ws == Some(b':') => {
            let text = std::str::from_utf8(raw)
                .map_err(|_| "EEPROM Intel HEX file contains invalid UTF-8".to_string())?;
            let data = parse_intel_hex(text, fill)?;
            Ok(LoadedImage {
                data,
                format: ImageFormat::IntelHex,
            })
        }
        _ => Ok(LoadedImage {
            data: raw.to_vec(),
            format: ImageFormat::RawBinary,
        }),
    }
}

fn parse_hex_byte(s: &str, line_no: usize) -> Result<u8, String> {
    u8::from_str_radix(s, 16)
        .map_err(|_| format!("line {line_no}: invalid hex byte '{s}'"))
}

/// Parse an Intel HEX document into a flat byte image, filling gaps with `fill`.
pub fn parse_intel_hex(text: &str, fill: u8) -> Result<Vec<u8>, String> {
    let mut upper_base: usize = 0;
    let mut out: Vec<u8> = Vec::new();
    let mut saw_eof = false;
    let mut saw_record = false;

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        let Some(hex) = line.strip_prefix(':') else {
            return Err(format!("Intel HEX line {line_no}: missing leading ':'"));
        };
        if hex.len() < 10 || !hex.len().is_multiple_of(2) {
            return Err(format!("Intel HEX line {line_no}: truncated or odd-length record"));
        }

        let mut bytes = Vec::with_capacity(hex.len() / 2);
        for i in (0..hex.len()).step_by(2) {
            bytes.push(parse_hex_byte(&hex[i..i + 2], line_no)?);
        }

        let count = bytes[0] as usize;
        if bytes.len() != count + 5 {
            return Err(format!(
                "Intel HEX line {line_no}: byte count {count} does not match record length {}",
                bytes.len().saturating_sub(5)
            ));
        }

        let sum = bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        if sum != 0 {
            return Err(format!("Intel HEX line {line_no}: checksum mismatch"));
        }

        let addr = u16::from_be_bytes([bytes[1], bytes[2]]) as usize;
        let rec_type = bytes[3];
        let payload = &bytes[4..4 + count];
        saw_record = true;

        match rec_type {
            0x00 => {
                // Data record
                let start = upper_base
                    .checked_add(addr)
                    .ok_or_else(|| format!("Intel HEX line {line_no}: address overflow"))?;
                let end = start
                    .checked_add(payload.len())
                    .ok_or_else(|| format!("Intel HEX line {line_no}: address overflow"))?;
                if end > MAX_IMAGE_SIZE {
                    return Err(format!(
                        "Intel HEX line {line_no}: address 0x{end:x} exceeds {} MiB limit",
                        MAX_IMAGE_SIZE / (1024 * 1024)
                    ));
                }
                if out.len() < end {
                    out.resize(end, fill);
                }
                out[start..end].copy_from_slice(payload);
            }
            0x01 => {
                // End of File
                saw_eof = true;
                break;
            }
            0x02 => {
                // Extended Segment Address
                if payload.len() != 2 {
                    return Err(format!(
                        "Intel HEX line {line_no}: type 02 record must have 2 bytes"
                    ));
                }
                upper_base = (u16::from_be_bytes([payload[0], payload[1]]) as usize) << 4;
            }
            0x04 => {
                // Extended Linear Address
                if payload.len() != 2 {
                    return Err(format!(
                        "Intel HEX line {line_no}: type 04 record must have 2 bytes"
                    ));
                }
                upper_base = (u16::from_be_bytes([payload[0], payload[1]]) as usize) << 16;
            }
            0x03 | 0x05 => {
                // Start Segment / Linear Address (entry point metadata — ignore)
            }
            other => {
                return Err(format!(
                    "Intel HEX line {line_no}: unsupported record type 0x{other:02x}"
                ));
            }
        }
    }

    if !saw_record {
        return Err("Intel HEX file contains no records".into());
    }
    if !saw_eof {
        return Err("Intel HEX file is missing EOF (:00000001FF) record".into());
    }
    Ok(out)
}

/// Parse a Motorola S-Record (S19/S28/S37) document into a flat byte image, filling gaps with `fill`.
pub fn parse_srec(text: &str, fill: u8) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = Vec::new();
    let mut saw_record = false;

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        let Some(rest) = line.strip_prefix('S') else {
            return Err(format!("S-Record line {line_no}: missing leading 'S'"));
        };
        if rest.len() < 7 {
            return Err(format!("S-Record line {line_no}: record too short"));
        }
        let rec_type = rest.as_bytes()[0];
        let hex = &rest[1..];
        if !hex.len().is_multiple_of(2) {
            return Err(format!("S-Record line {line_no}: odd hex length"));
        }

        let mut bytes = Vec::with_capacity(hex.len() / 2);
        for i in (0..hex.len()).step_by(2) {
            bytes.push(parse_hex_byte(&hex[i..i + 2], line_no)?);
        }

        let count = bytes[0] as usize;
        if bytes.len() != count + 1 || count < 3 {
            return Err(format!("S-Record line {line_no}: byte count mismatch"));
        }

        // Checksum is the one's complement of the sum of count + address + data.
        let sum = bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        if sum != 0xff {
            return Err(format!("S-Record line {line_no}: checksum mismatch"));
        }

        saw_record = true;
        let addr_len = match rec_type {
            b'1' => 2usize,
            b'2' => 3,
            b'3' => 4,
            b'0' | b'5' | b'6' | b'7' | b'8' | b'9' => continue,
            other => {
                return Err(format!(
                    "S-Record line {line_no}: unsupported record type 'S{}'",
                    other as char
                ));
            }
        };

        if count < addr_len + 1 {
            return Err(format!("S-Record line {line_no}: truncated address field"));
        }
        let mut addr = 0usize;
        for &b in &bytes[1..1 + addr_len] {
            addr = (addr << 8) | b as usize;
        }
        let payload = &bytes[1 + addr_len..bytes.len() - 1];
        let end = addr
            .checked_add(payload.len())
            .ok_or_else(|| format!("S-Record line {line_no}: address overflow"))?;
        if end > MAX_IMAGE_SIZE {
            return Err(format!(
                "S-Record line {line_no}: address 0x{end:x} exceeds {} MiB limit",
                MAX_IMAGE_SIZE / (1024 * 1024)
            ));
        }
        if out.len() < end {
            out.resize(end, fill);
        }
        out[addr..end].copy_from_slice(payload);
    }

    if !saw_record {
        return Err("S-Record file contains no records".into());
    }
    Ok(out)
}

/// Encode raw bytes as Intel HEX (16 bytes per record, using type 04 for > 64 KiB).
pub fn encode_intel_hex(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len() * 3 + 32);
    let mut current_upper: u16 = 0;

    for (chunk_idx, chunk) in data.chunks(16).enumerate() {
        let addr = chunk_idx * 16;
        let upper = (addr >> 16) as u16;
        if upper != current_upper {
            current_upper = upper;
            let hi = (upper >> 8) as u8;
            let lo = upper as u8;
            let csum = 0u8
                .wrapping_sub(2u8.wrapping_add(0x04).wrapping_add(hi).wrapping_add(lo));
            out.push_str(&format!(":02000004{upper:04X}{csum:02X}\n"));
        }
        let low = (addr & 0xffff) as u16;
        let len = chunk.len() as u8;
        let mut sum = len
            .wrapping_add((low >> 8) as u8)
            .wrapping_add(low as u8);
        out.push_str(&format!(":{len:02X}{low:04X}00"));
        for &b in chunk {
            sum = sum.wrapping_add(b);
            out.push_str(&format!("{b:02X}"));
        }
        let csum = 0u8.wrapping_sub(sum);
        out.push_str(&format!("{csum:02X}\n"));
    }
    out.push_str(":00000001FF\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intel_hex_roundtrip_and_extended_linear() {
        let mut img = vec![0xffu8; 0x10020];
        img[0..4].copy_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
        img[0x10010..0x10014].copy_from_slice(&[0x12, 0x34, 0x56, 0x78]);
        let hex = encode_intel_hex(&img);
        assert!(hex.contains(":020000040001F9"));
        let decoded = parse_intel_hex(&hex, 0xff).expect("valid hex");
        assert_eq!(decoded, img);
    }

    #[test]
    fn intel_hex_fills_gaps_and_rejects_bad_checksum() {
        let hex = ":02000400ABCD82\n:00000001FF\n";
        let decoded = parse_intel_hex(hex, 0xff).expect("valid sparse hex");
        assert_eq!(decoded, vec![0xff, 0xff, 0xff, 0xff, 0xab, 0xcd]);

        let bad = ":02000400ABCD00\n:00000001FF\n";
        assert!(parse_intel_hex(bad, 0xff).is_err());
    }

    #[test]
    fn srec_parse_s1_and_s3() {
        // S1: count=7 (2 addr + 4 data + 1 csum), addr=0x0002, data=DE AD BE EF
        // sum = 07+00+02+DE+AD+BE+EF = 0x341 -> ~0x41 = 0xBE
        let srec = "S00600004844521B\nS1070002DEADBEEFBE\nS9030000FC\n";
        let decoded = parse_srec(srec, 0xff).expect("valid srec");
        assert_eq!(decoded, vec![0xff, 0xff, 0xde, 0xad, 0xbe, 0xef]);
    }

    #[test]
    fn decode_image_rejects_raw_garbage_with_hex_extension() {
        let err = decode_image(Path::new("firmware.hex"), b"not a hex file", 0xff);
        assert!(err.is_err());
        let ok = decode_image(Path::new("firmware.bin"), b"raw bytes", 0xff).unwrap();
        assert_eq!(ok.format, ImageFormat::RawBinary);
        assert_eq!(ok.data, b"raw bytes");
    }
}
