// SPDX-License-Identifier: GPL-3.0-or-later
//! `trinkets ch341 …`: CH341A/B commands, through the same driver code the GUI uses.

use std::{io::Write, sync::atomic::AtomicBool};

use trinkets_core::{
    ChipDatabase, ChipEntry, ChipFilter, Programmer,
    ch341a::Ch341a,
    programmer::{Ch341aProgrammer, WriteOptions, WritePhase},
};

static NO_CANCEL: AtomicBool = AtomicBool::new(false);

fn progress(label: &'static str) -> impl FnMut(usize, usize) {
    move |done, total| {
        eprint!("\r{label} {:3}%", done * 100 / total.max(1));
        let _ = std::io::stderr().flush();
        if done >= total {
            eprintln!();
        }
    }
}

/// Exact (case-insensitive) name lookup in the serial (CH341A) chip list.
fn serial_chip(name: &str) -> Result<ChipEntry, String> {
    let db = ChipDatabase::global();
    let hits: Vec<ChipEntry> = db
        .search(name, ChipFilter::Ch341a, 500)
        .into_iter()
        .map(|r| db.resolve(r))
        .filter(|e| matches!(e, ChipEntry::Serial { .. }))
        .collect();
    if let Some(e) = hits.iter().find(|e| e.name().eq_ignore_ascii_case(name)) {
        return Ok(e.clone());
    }
    let near: Vec<&str> = hits.iter().take(8).map(|e| e.name()).collect();
    Err(if near.is_empty() {
        format!("unknown CH341A chip '{name}' (try: trinkets ch341 detect, or trinkets search --ch341 <text>)")
    } else {
        format!("no exact match for '{name}'; similar: {}", near.join(", "))
    })
}

fn describe(e: &ChipEntry) -> String {
    format!(
        "{} ({}, {}, {} bytes)",
        e.name(),
        e.manufacturer(),
        e.family_label(),
        e.capacity_bytes()
    )
}

fn err(e: trinkets_core::Error) -> String {
    match e {
        trinkets_core::Error::NoProgrammer => {
            "no CH341A/B found: is it plugged in? (`trinkets driver status` shows its driver)".into()
        }
        e => e.to_string(),
    }
}

const COMMANDS: [&str; 7] = ["detect", "id", "read", "blank", "erase", "write", "verify"];

/// Read the JEDEC ID of whatever SPI flash is on the clip and list database matches.
fn detect() -> Result<(), String> {
    let mut c = Ch341a::open_first().map_err(err)?;
    eprintln!("CH341A/B open (IC rev 0x{:02x})", c.ic_version);
    c.spi_init().map_err(err)?;
    let id = c.spi25_read_jedec_id();
    let sr = c.spi25_read_sr();
    let _ = c.deinit_pins();
    let id = id.map_err(err)?;
    println!("SPI JEDEC ID: 0x{id:06x}");
    if let Ok(sr) = sr {
        println!("status register: 0x{sr:02x}{}", if sr & 0x3c != 0 { " (block protection set)" } else { "" });
    }
    if id == 0 || id == 0x00ff_ffff {
        return Err("no SPI chip answered (ID 0x000000/0xffffff): check the clip/socket, pin 1 and the 3.3 V/5 V jumper".into());
    }
    let matches = ChipDatabase::global().find_serial_by_id(id);
    if matches.is_empty() {
        println!("no database entry with this ID (I2C EEPROMs have no ID; name the chip directly)");
    }
    for m in &matches {
        println!("  {}", describe(m));
    }
    Ok(())
}

fn id_check(p: &mut dyn Programmer, chip: &ChipEntry, must_match: bool) -> Result<(), String> {
    if !chip.has_chip_id() {
        eprintln!("{} has no readable ID; skipping ID check", chip.name());
        return Ok(());
    }
    let r = p.read_id(chip).map_err(err)?;
    eprintln!(
        "chip id 0x{:06x}, expected 0x{:06x} {}",
        r.id,
        r.expected,
        if r.matches { "OK" } else { "MISMATCH" }
    );
    if must_match && !r.matches {
        return Err("chip ID mismatch: check the chip type, clip orientation and seating".into());
    }
    Ok(())
}

pub fn run(args: &[String], no_erase: bool) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("detect");
    if !COMMANDS.contains(&sub) {
        return Err(format!("unknown ch341 command '{sub}' ({})", COMMANDS.join(", ")));
    }
    if sub == "detect" {
        return detect();
    }
    let name = args.get(1).ok_or("missing chip name (try: trinkets ch341 detect)")?;
    let chip = serial_chip(name)?;
    eprintln!("chip: {}", describe(&chip));
    let mut p = Ch341aProgrammer::open_first().map_err(err)?;
    let file = || args.get(2).ok_or_else(|| "missing file".to_string());
    match sub {
        "id" => id_check(&mut p, &chip, false),
        "read" => {
            let out = file()?;
            id_check(&mut p, &chip, false)?;
            let data = p.read(&chip, &NO_CANCEL, &mut progress("reading")).map_err(err)?;
            std::fs::write(out, &data).map_err(|e| e.to_string())?;
            eprintln!("wrote {} bytes to {out}", data.len());
            Ok(())
        }
        "blank" => {
            id_check(&mut p, &chip, false)?;
            let r = p
                .blank_check(&chip, &NO_CANCEL, &mut progress("blank check"))
                .map_err(err)?;
            match r.first_non_blank {
                None => {
                    eprintln!("chip is blank");
                    Ok(())
                }
                Some((a, b)) => Err(format!("not blank: 0x{b:02x} at 0x{a:06x}")),
            }
        }
        "erase" => {
            if !chip.can_erase() {
                return Err(format!("{} cannot be erased with the CH341A driver", chip.name()));
            }
            id_check(&mut p, &chip, true)?;
            p.erase(&chip, &NO_CANCEL).map_err(err)?;
            eprintln!("erased");
            Ok(())
        }
        "write" | "verify" => {
            let f = file()?;
            let img = std::fs::read(f).map_err(|e| e.to_string())?;
            if img.len() > chip.capacity_bytes() {
                return Err(format!(
                    "file is {} bytes, chip holds {}",
                    img.len(),
                    chip.capacity_bytes()
                ));
            }
            id_check(&mut p, &chip, sub == "write")?;
            if sub == "write" {
                let opts = WriteOptions {
                    erase_first: !no_erase && chip.can_erase(),
                    ..WriteOptions::default()
                };
                let mut w = progress("writing");
                let mut v = progress("verifying");
                let outcome = p
                    .write_with_options(&chip, &img, opts, &NO_CANCEL, &mut |ph, d, t| match ph {
                        WritePhase::Write => w(d, t),
                        WritePhase::Verify => v(d, t),
                    })
                    .map_err(err)?;
                if let Some((diff, _)) = outcome.verify_mismatch {
                    return Err(format!(
                        "verify failed: {} differing bytes, first at 0x{:06x}",
                        diff.diff_bytes,
                        diff.ranges.first().map(|r| r.start).unwrap_or(0)
                    ));
                }
            } else {
                let back = p.read(&chip, &NO_CANCEL, &mut progress("verifying")).map_err(err)?;
                let mut exp = img;
                exp.resize(back.len(), chip.blank_value());
                if let Some(i) = exp.iter().zip(&back).position(|(a, b)| a != b) {
                    return Err(format!(
                        "verify failed at 0x{i:06x}: file 0x{:02x}, chip 0x{:02x}",
                        exp[i], back[i]
                    ));
                }
            }
            eprintln!("verify OK");
            Ok(())
        }
        _ => unreachable!("checked against COMMANDS"),
    }
}
