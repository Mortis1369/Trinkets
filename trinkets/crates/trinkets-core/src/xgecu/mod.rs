// SPDX-License-Identifier: GPL-3.0-or-later
//! XGecu programmers (TL866II+, T48, T56) sharing VID 0xA466 / PID 0x0A53.
//! The T76 (VID 0xA466 / PID 0x1A86) answers the same system-info command
//! but uses different endpoints; it is recognised here only for reporting.
//!
//! USB layout (minipro `usb_nix.c`):
//! - EP 0x01 OUT / 0x81 IN: command and response messages.
//! - EP 0x02 OUT / 0x82 IN: bulk payload. Large payloads on some models are
//!   split across EP2 and EP3 and interleaved in 64-byte blocks. The T48
//!   uses EP2 only for read/write blocks.

pub mod t48;

use std::time::Duration;

use nusb::{
    MaybeFuture,
    transfer::{Buffer, Bulk, In, Out},
};

use crate::{Error, Result};

pub const VID: u16 = 0xa466;
pub const PID: u16 = 0x0a53;

const CMD_TIMEOUT: Duration = Duration::from_secs(5);
/// Long operations (erase, large reads) can take minutes on the device side.
const SLOW_TIMEOUT: Duration = Duration::from_secs(360);

/// Model byte at offset 6 of the system-info reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Tl866iiPlus,
    T56,
    T48,
    T76,
    Unknown(u8),
}

impl Model {
    fn from_byte(b: u8) -> Self {
        match b {
            5 => Model::Tl866iiPlus,
            6 => Model::T56,
            7 => Model::T48,
            8 => Model::T76,
            x => Model::Unknown(x),
        }
    }

    pub fn name(&self) -> String {
        match self {
            Model::Tl866iiPlus => "TL866II+".into(),
            Model::T56 => "T56".into(),
            Model::T48 => "T48".into(),
            Model::T76 => "T76".into(),
            Model::Unknown(x) => format!("unknown ({x})"),
        }
    }
}

/// Parsed system-info reply (command 0x00). Layout per minipro `minipro.c`.
#[derive(Debug, Clone)]
pub struct SystemInfo {
    pub model: Model,
    pub bootloader: bool,
    pub firmware: u16,
    pub firmware_str: String,
    pub mfg_date: String,
    pub device_code: String,
    pub serial: String,
    /// USB supply voltage, volts (T48/T56/T76; 0 on TL866II+).
    pub vusb: f32,
    /// External power supply present (byte 0x3e; T56/T76 only, `None` when
    /// the model has no such byte or the reply is too short).
    pub ext_power: Option<bool>,
    /// 0 = full speed (12 Mbit/s), 1 = high speed (480 Mbit/s).
    pub usb_speed: u8,
}

fn ascii(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

impl SystemInfo {
    fn parse(m: &[u8]) -> Result<Self> {
        let need = |n: usize| {
            if m.len() < n {
                Err(Error::Short {
                    expected: n,
                    got: m.len(),
                })
            } else {
                Ok(())
            }
        };
        need(7)?;
        let model = Model::from_byte(m[6]);
        // Highest offset each model's parser reads, +1 (minipro `minipro.c`):
        // TL866II+ hw byte 0x28; T48/T56/T76 USB speed 0x3c.
        need(match model {
            Model::Tl866iiPlus => 41,
            Model::T48 | Model::T56 | Model::T76 => 61,
            Model::Unknown(_) => 7,
        })?;
        let raw_v = if m.len() >= 60 {
            u32::from_le_bytes([m[56], m[57], m[58], m[59]]) as u64
        } else {
            0
        };
        let firmware = u16::from_le_bytes([m[4], m[5]]);
        // (mfg date, device code, serial, VUSB, USB speed, hardware version)
        let (mfg_date, device_code, serial, vusb, usb_speed, hw) = match model {
            Model::T48 | Model::T56 => {
                let v = (raw_v * 0xccf6 / 0x27000) as f32 / 100.0;
                (ascii(&m[8..24]), ascii(&m[24..32]), ascii(&m[32..56]), v, m[60], 0)
            }
            Model::T76 => {
                let v = raw_v as f32 / 1000.0;
                (ascii(&m[8..24]), ascii(&m[24..32]), ascii(&m[32..56]), v, m[60], 0)
            }
            Model::Tl866iiPlus => (String::new(), ascii(&m[8..16]), ascii(&m[16..36]), 0.0, 0, m[40]),
            Model::Unknown(_) => (String::new(), String::new(), String::new(), 0.0, 0, 0),
        };
        Ok(SystemInfo {
            model,
            bootloader: m[4] == 0,
            firmware,
            firmware_str: format!("{:02}.{}.{:02}", hw, m[5], m[4]),
            mfg_date,
            device_code,
            serial,
            vusb,
            usb_speed,
            ext_power: match model {
                Model::T56 | Model::T76 if m.len() > 0x3e => Some(m[0x3e] != 0),
                _ => None,
            },
        })
    }
}

/// Raw USB link to an XGecu programmer.
pub struct Link {
    ep1_out: nusb::Endpoint<Bulk, Out>,
    ep1_in: nusb::Endpoint<Bulk, In>,
    ep2_out: nusb::Endpoint<Bulk, Out>,
    ep2_in: nusb::Endpoint<Bulk, In>,
    _iface: nusb::Interface,
}

/// List connected XGecu programmers (does not open them).
pub fn list() -> Result<Vec<nusb::DeviceInfo>> {
    Ok(nusb::list_devices()
        .wait()?
        .filter(|d| d.vendor_id() == VID && d.product_id() == PID)
        .collect())
}

fn round_up(n: usize, mps: usize) -> usize {
    n.div_ceil(mps).max(1) * mps
}

impl Link {
    pub fn open(info: &nusb::DeviceInfo) -> Result<Self> {
        let dev = info.open().wait()?;
        let iface = dev.claim_interface(0).wait()?;
        Ok(Link {
            ep1_out: iface.endpoint::<Bulk, Out>(0x01)?,
            ep1_in: iface.endpoint::<Bulk, In>(0x81)?,
            ep2_out: iface.endpoint::<Bulk, Out>(0x02)?,
            ep2_in: iface.endpoint::<Bulk, In>(0x82)?,
            _iface: iface,
        })
    }

    /// Send a command message on EP1 OUT.
    pub fn send(&mut self, msg: &[u8]) -> Result<()> {
        let c = self.ep1_out.transfer_blocking(Buffer::from(msg.to_vec()), CMD_TIMEOUT);
        let n = c.actual_len;
        c.status?;
        if n != msg.len() {
            return Err(Error::Short {
                expected: msg.len(),
                got: n,
            });
        }
        Ok(())
    }

    /// Receive a response of up to `len` bytes on EP1 IN. Returns exactly the
    /// bytes the device sent (possibly fewer than `len`).
    pub fn recv(&mut self, len: usize) -> Result<Vec<u8>> {
        self.recv_timeout(len, SLOW_TIMEOUT)
    }

    /// Like `recv`, but fails with `Error::Short` if fewer than `min` bytes
    /// arrive, so fixed-offset parsing never reads a truncated reply.
    pub fn recv_min(&mut self, len: usize, min: usize) -> Result<Vec<u8>> {
        let v = self.recv(len)?;
        if v.len() < min {
            return Err(Error::Short {
                expected: min,
                got: v.len(),
            });
        }
        Ok(v)
    }

    fn recv_timeout(&mut self, len: usize, timeout: Duration) -> Result<Vec<u8>> {
        let req = round_up(len, self.ep1_in.max_packet_size());
        let c = self.ep1_in.transfer_blocking(Buffer::new(req), timeout);
        c.status?;
        Ok(c.buffer.into_vec())
    }

    /// Read exactly `len` payload bytes from EP2 IN.
    pub fn read_payload(&mut self, len: usize) -> Result<Vec<u8>> {
        let req = round_up(len, self.ep2_in.max_packet_size());
        let c = self.ep2_in.transfer_blocking(Buffer::new(req), SLOW_TIMEOUT);
        c.status?;
        let mut v = c.buffer.into_vec();
        if v.len() < len {
            return Err(Error::Short {
                expected: len,
                got: v.len(),
            });
        }
        v.truncate(len);
        Ok(v)
    }

    /// Write a payload on EP2 OUT.
    pub fn write_payload(&mut self, data: &[u8]) -> Result<()> {
        let c = self
            .ep2_out
            .transfer_blocking(Buffer::from(data.to_vec()), SLOW_TIMEOUT);
        let n = c.actual_len;
        c.status?;
        if n != data.len() {
            return Err(Error::Short {
                expected: data.len(),
                got: n,
            });
        }
        Ok(())
    }

    /// Command 0x00: query model, firmware and serial.
    pub fn system_info(&mut self) -> Result<SystemInfo> {
        self.send(&[0u8; 5])?;
        let m = self.recv_timeout(80, CMD_TIMEOUT)?;
        SystemInfo::parse(&m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tl866iiplus_uses_hw_byte() {
        let mut m = [0u8; 64];
        m[4] = 0x56; // minor
        m[5] = 0x04; // major
        m[6] = 5; // TL866II+
        m[40] = 1; // hw
        // Real TL866II+ replies are only 41 bytes (offsets 0x00..=0x28).
        let si = SystemInfo::parse(&m[..41]).unwrap();
        assert_eq!(si.model, Model::Tl866iiPlus);
        assert_eq!(si.firmware_str, "01.4.86");
    }

    #[test]
    fn parse_t76_and_short_reply() {
        let mut m = [0u8; 64];
        m[4] = 1;
        m[6] = 8;
        m[56..60].copy_from_slice(&5000u32.to_le_bytes());
        let si = SystemInfo::parse(&m).unwrap();
        assert_eq!(si.model, Model::T76);
        assert!((si.vusb - 5.0).abs() < 1e-6);
        assert_eq!(si.ext_power, Some(false));
        assert_eq!(SystemInfo::parse(&m[..61]).unwrap().ext_power, None);
        assert!(SystemInfo::parse(&m[..20]).is_err());
        assert!(SystemInfo::parse(&m[..60]).is_err()); // USB speed at 0x3c missing
        assert!(SystemInfo::parse(&m[..61]).is_ok());
        assert!(SystemInfo::parse(&m[..6]).is_err());
    }
}
