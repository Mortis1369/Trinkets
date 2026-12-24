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

/// How addresses inside Intel HEX / Motorola S-Record files map to buffer offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoadAddressMode {
    /// Keep absolute addresses (default; e.g. 0x0000-based ROM images).
    #[default]
    Absolute,
    /// Shift all data down so the lowest record address lands at buffer offset 0
    /// (useful for STM32 `0x08000000`, PIC32 `0x1FC00000`, or offset-linked ROMs).
    RebaseToLowest,
    /// Subtract a fixed base address; records below `base` return an error.
    SubtractBase(u64),
}

/// Decoded firmware image along with its detected format and origin base address.
#[derive(Debug, Clone)]
pub struct LoadedImage {
    pub data: Vec<u8>,
    pub format: ImageFormat,
    /// Base address subtracted from records (`0` for raw binary or `Absolute` mode).
    pub base_address: u64,
}

/// Guard against malformed/malicious sparse HEX files with huge address jumps (128 MiB cap).
const MAX_IMAGE_SIZE: usize = 128 * 1024 * 1024;

/// Load raw bytes from disk using `LoadAddressMode::Absolute`.
pub fn decode_image(path: &Path, raw: &[u8], fill: u8) -> Result<LoadedImage, String> {
    decode_image_with_mode(path, raw, fill, LoadAddressMode::Absolute)
}

/// Load raw bytes from disk and decode Intel HEX or Motorola S-Record when appropriate.
///
/// - Files with `.hex` / `.ihx` extensions MUST parse as Intel HEX (returns an error rather than
///   silently loading ASCII text as binary).
/// - Files with `.srec` / `.s19` / `.s28` / `.s37` / `.mot` extensions MUST parse as S-Record.
/// - Files with `.eep` are parsed as Intel HEX if they start with `:` (otherwise raw binary).
/// - Any other extension is loaded as raw binary.
pub fn decode_image_with_mode(
    path: &Path,
    raw: &[u8],
    fill: u8,
    mode: LoadAddressMode,
) -> Result<LoadedImage, String> {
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
            let (data, base_address) = parse_intel_hex_with_mode(text, fill, mode)?;
            Ok(LoadedImage {
                data,
                format: ImageFormat::IntelHex,
                base_address,
            })
        }
        "srec" | "s19" | "s28" | "s37" | "mot" => {
            let text = std::str::from_utf8(raw)
                .map_err(|_| "Motorola S-Record file contains invalid UTF-8".to_string())?;
            let (data, base_address) = parse_srec_with_mode(text, fill, mode)?;
            Ok(LoadedImage {
                data,
                format: ImageFormat::MotorolaSrec,
                base_address,
            })
        }
        "eep" if first_non_ws == Some(b':') => {
            let text = std::str::from_utf8(raw)
                .map_err(|_| "EEPROM Intel HEX file contains invalid UTF-8".to_string())?;
            let (data, base_address) = parse_intel_hex_with_mode(text, fill, mode)?;
            Ok(LoadedImage {
                data,
                format: ImageFormat::IntelHex,
                base_address,
            })
        }
        _ => Ok(LoadedImage {
            data: raw.to_vec(),
            format: ImageFormat::RawBinary,
            base_address: 0,
        }),
    }
}

fn parse_hex_byte(s: &str, line_no: usize) -> Result<u8, String> {
    u8::from_str_radix(s, 16)
        .map_err(|_| format!("line {line_no}: invalid hex byte '{s}'"))
}

struct Segment {
    addr: u64,
    data: Vec<u8>,
}

fn materialize_segments(
    segments: &[Segment],
    fill: u8,
    mode: LoadAddressMode,
    fmt_name: &str,
) -> Result<(Vec<u8>, u64), String> {
    if segments.is_empty() {
        return Ok((Vec::new(), 0));
    }

    let base = match mode {
        LoadAddressMode::Absolute => 0u64,
        LoadAddressMode::RebaseToLowest => {
            segments.iter().map(|s| s.addr).min().unwrap_or(0)
        }
        LoadAddressMode::SubtractBase(b) => b,
    };

    let mut max_end: usize = 0;
    for seg in segments {
        let rel_start = seg.addr.checked_sub(base).ok_or_else(|| {
            format!(
                "{fmt_name}: record address 0x{:x} is below base offset 0x{base:x}",
                seg.addr
            )
        })?;
        let rel_end = rel_start
            .checked_add(seg.data.len() as u64)
            .ok_or_else(|| format!("{fmt_name}: address overflow"))?;
        if rel_end > MAX_IMAGE_SIZE as u64 {
            let hint = if mode == LoadAddressMode::Absolute {
                " (enable 'Rebase HEX' to shift non-zero MCU/ROM base addresses to 0)"
            } else {
                ""
            };
            return Err(format!(
                "{fmt_name}: image span 0x{rel_end:x} exceeds {} MiB limit{hint}",
                MAX_IMAGE_SIZE / (1024 * 1024)
            ));
        }
        max_end = max_end.max(rel_end as usize);
    }

    let mut out = vec![fill; max_end];
    for seg in segments {
        let start = (seg.addr - base) as usize;
        out[start..start + seg.data.len()].copy_from_slice(&seg.data);
    }
    Ok((out, base))
}

/// Parse an Intel HEX document into a flat byte image using `LoadAddressMode::Absolute`.
pub fn parse_intel_hex(text: &str, fill: u8) -> Result<Vec<u8>, String> {
    parse_intel_hex_with_mode(text, fill, LoadAddressMode::Absolute).map(|(data, _)| data)
}

/// Parse an Intel HEX document with configurable address mapping, returning `(bytes, base_address)`.
pub fn parse_intel_hex_with_mode(
    text: &str,
    fill: u8,
    mode: LoadAddressMode,
) -> Result<(Vec<u8>, u64), String> {
    let mut upper_base: u64 = 0;
    let mut segments: Vec<Segment> = Vec::new();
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
            return Err(format!(
                "Intel HEX line {line_no}: truncated or odd-length record"
            ));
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

        let addr = u16::from_be_bytes([bytes[1], bytes[2]]) as u64;
        let rec_type = bytes[3];
        let payload = &bytes[4..4 + count];
        saw_record = true;

        match rec_type {
            0x00 => {
                if !payload.is_empty() {
                    let start = upper_base
                        .checked_add(addr)
                        .ok_or_else(|| format!("Intel HEX line {line_no}: address overflow"))?;
                    segments.push(Segment {
                        addr: start,
                        data: payload.to_vec(),
                    });
                }
            }
            0x01 => {
                saw_eof = true;
                break;
            }
            0x02 => {
                if payload.len() != 2 {
                    return Err(format!(
                        "Intel HEX line {line_no}: type 02 record must have 2 bytes"
                    ));
                }
                upper_base = (u16::from_be_bytes([payload[0], payload[1]]) as u64) << 4;
            }
            0x04 => {
                if payload.len() != 2 {
                    return Err(format!(
                        "Intel HEX line {line_no}: type 04 record must have 2 bytes"
                    ));
                }
                upper_base = (u16::from_be_bytes([payload[0], payload[1]]) as u64) << 16;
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
    materialize_segments(&segments, fill, mode, "Intel HEX")
}

/// Parse a Motorola S-Record (S19/S28/S37) document using `LoadAddressMode::Absolute`.
pub fn parse_srec(text: &str, fill: u8) -> Result<Vec<u8>, String> {
    parse_srec_with_mode(text, fill, LoadAddressMode::Absolute).map(|(data, _)| data)
}

/// Parse a Motorola S-Record document with configurable address mapping, returning `(bytes, base_address)`.
pub fn parse_srec_with_mode(
    text: &str,
    fill: u8,
    mode: LoadAddressMode,
) -> Result<(Vec<u8>, u64), String> {
    let mut segments: Vec<Segment> = Vec::new();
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
        let mut addr = 0u64;
        for &b in &bytes[1..1 + addr_len] {
            addr = (addr << 8) | b as u64;
        }
        let payload = &bytes[1 + addr_len..bytes.len() - 1];
        if !payload.is_empty() {
            segments.push(Segment {
                addr,
                data: payload.to_vec(),
            });
        }
    }

    if !saw_record {
        return Err("S-Record file contains no records".into());
    }
    materialize_segments(&segments, fill, mode, "S-Record")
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
    fn intel_hex_mcu_base_address_rebase() {
        // STM32 flash image at 0x0800_0000 (4 bytes) + gap + 0x0800_0008 (2 bytes)
        // :02 0000 04 0800 F2
        // :04 0000 00 11223344 52  (sum=04+11+22+33+44=0xAE -> -0xAE = 0x52)
        // :02 0008 00 AABB 91      (sum=02+08+AA+BB=0x16F -> -0x6F = 0x91)
        let stm32_hex = ":020000040800F2\n:040000001122334452\n:02000800AABB91\n:00000001FF\n";

        // Absolute mode exceeds 128 MiB cap and hints at Rebase HEX
        let err = parse_intel_hex_with_mode(stm32_hex, 0xff, LoadAddressMode::Absolute)
            .expect_err("0x08000000 exceeds 128 MiB in Absolute mode");
        assert!(err.contains("Rebase HEX"));

        // RebaseToLowest shifts 0x0800_0000 -> 0x0000 while keeping internal gaps
        let (data, base) =
            parse_intel_hex_with_mode(stm32_hex, 0xff, LoadAddressMode::RebaseToLowest)
                .expect("rebase should succeed");
        assert_eq!(base, 0x0800_0000);
        assert_eq!(
            data,
            vec![0x11, 0x22, 0x33, 0x44, 0xff, 0xff, 0xff, 0xff, 0xaa, 0xbb]
        );
    }

    #[test]
    fn srec_parse_s1_and_s3_rebase() {
        let srec = "S00600004844521B\nS1070002DEADBEEFBE\nS9030000FC\n";
        let decoded = parse_srec(srec, 0xff).expect("valid srec");
        assert_eq!(decoded, vec![0xff, 0xff, 0xde, 0xad, 0xbe, 0xef]);

        // S3 at PIC32 boot flash 0x1FC0_0000 (4 bytes: 01 02 03 04)
        // count = 9 (4 addr + 4 data + 1 csum)
        // sum = 09 + 1F + C0 + 00 + 00 + 01 + 02 + 03 + 04 = 0xF2 -> ~0xF2 = 0x0D
        let pic32_srec = "S3091FC00000010203040D\nS7051FC000001B\n";
        let (data, base) =
            parse_srec_with_mode(pic32_srec, 0xff, LoadAddressMode::RebaseToLowest)
                .expect("rebased S3 should succeed");
        assert_eq!(base, 0x1fc0_0000);
        assert_eq!(data, vec![0x01, 0x02, 0x03, 0x04]);
    }

    #[test]
    fn decode_image_rejects_raw_garbage_with_hex_extension() {
        let err = decode_image(Path::new("firmware.hex"), b"not a hex file", 0xff);
        assert!(err.is_err());
        let ok = decode_image(Path::new("firmware.bin"), b"raw bytes", 0xff).unwrap();
        assert_eq!(ok.format, ImageFormat::RawBinary);
        assert_eq!(ok.base_address, 0);
        assert_eq!(ok.data, b"raw bytes");
    }
}
