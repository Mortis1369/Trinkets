// SPDX-License-Identifier: GPL-3.0-or-later
//! Trinkets CLI, used for hardware bring-up and scripting.
//!
//!   trinkets info
//!   trinkets id      <chip>
//!   trinkets read    <chip> <out.bin>
//!   trinkets blank   <chip>
//!   trinkets erase   <chip>
//!   trinkets write   <chip> <in.bin>     (erase + write + verify)
//!   trinkets verify  <chip> <in.bin>

use std::{io::Write, process::ExitCode};

use trinkets_core::{ChipParams, chip::builtin, xgecu::t48::T48};

fn progress(label: &str) -> impl FnMut(usize, usize) + '_ {
    move |done, total| {
        eprint!("\r{label} {:3}%", done * 100 / total.max(1));
        let _ = std::io::stderr().flush();
        if done >= total {
            eprintln!();
        }
    }
}

fn chip(name: &str) -> Result<&'static ChipParams, String> {
    builtin::find(name).ok_or_else(|| format!("unknown chip '{name}' (built-in list: SST27SF512)"))
}

fn compare(a: &[u8], b: &[u8]) -> Option<(usize, u8, u8)> {
    a.iter().zip(b).enumerate().find(|(_, (x, y))| x != y).map(|(i, (x, y))| (i, *x, *y))
}

fn run(args: &[String]) -> Result<(), String> {
    let e = |x: trinkets_core::Error| x.to_string();
    let cmd = args.first().map(String::as_str).unwrap_or("info");

    let mut p = T48::open_first().map_err(e)?;
    let i = &p.info;
    eprintln!(
        "{} fw {} (0x{:04x}{}) serial {} mfg {} VUSB {:.2} V {}",
        i.model.name(),
        i.firmware_str,
        i.firmware,
        if i.firmware == trinkets_core::xgecu::t48::EXPECTED_FIRMWARE { "" } else { ", untested" },
        i.serial,
        i.mfg_date,
        i.vusb,
        if i.usb_speed == 1 { "high-speed" } else { "full-speed" }
    );
    if cmd == "info" {
        return Ok(());
    }

    let c = chip(args.get(1).ok_or("missing chip name")?)?;
    p.begin(c).map_err(e)?;
    let result = (|| -> Result<(), String> {
        if c.has_chip_id() {
            let (ty, id) = p.read_id(c).map_err(e)?;
            let ok = id == c.chip_id;
            eprintln!("chip id 0x{id:04x} (type {ty}), expected 0x{:04x} {}", c.chip_id, if ok { "OK" } else { "MISMATCH" });
            if !ok && cmd != "id" {
                return Err("chip ID mismatch: check chip orientation/seating".into());
            }
        }
        match cmd {
            "id" => Ok(()),
            "read" => {
                let out = args.get(2).ok_or("missing output file")?;
                let data = p.read_code(c, progress("reading")).map_err(e)?;
                std::fs::write(out, &data).map_err(|x| x.to_string())?;
                eprintln!("wrote {} bytes to {out}", data.len());
                Ok(())
            }
            "blank" => {
                let data = p.read_code(c, progress("blank check")).map_err(e)?;
                match data.iter().position(|&b| b != c.blank_value) {
                    None => { eprintln!("chip is blank"); Ok(()) }
                    Some(a) => Err(format!("not blank: 0x{:02x} at 0x{a:05x}", data[a])),
                }
            }
            "erase" => {
                if !c.can_erase() { return Err("chip is not electrically erasable".into()); }
                p.erase(0, 0).map_err(e)?;
                eprintln!("erased");
                Ok(())
            }
            "write" | "verify" => {
                let f = args.get(2).ok_or("missing input file")?;
                let mut img = std::fs::read(f).map_err(|x| x.to_string())?;
                if img.len() > c.code_memory_size as usize {
                    return Err(format!("file is {} bytes, chip holds {}", img.len(), c.code_memory_size));
                }
                img.resize(c.code_memory_size as usize, c.blank_value);
                if cmd == "write" {
                    if c.can_erase() {
                        p.erase(0, 0).map_err(e)?;
                        eprintln!("erased");
                    }
                    p.write_code(c, &img, progress("writing")).map_err(e)?;
                }
                let back = p.read_code(c, progress("verifying")).map_err(e)?;
                match compare(&img, &back) {
                    None => { eprintln!("verify OK"); Ok(()) }
                    Some((a, x, y)) => Err(format!("verify failed at 0x{a:05x}: file 0x{x:02x}, chip 0x{y:02x}")),
                }
            }
            other => Err(format!("unknown command '{other}'")),
        }
    })();
    let end = p.end().map_err(e);
    result.and(end)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}
