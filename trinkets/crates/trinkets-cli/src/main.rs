// SPDX-License-Identifier: GPL-3.0-or-later
//! Trinkets CLI, used for hardware bring-up and scripting.
//!
//!   trinkets info
//!   trinkets search  <query...>
//!   trinkets id      <chip>
//!   trinkets read    <chip> <out.bin>
//!   trinkets blank   <chip>
//!   trinkets erase   <chip>
//!   trinkets write   <chip> <in.bin>     (erase + write + verify; see --no-erase)
//!   trinkets verify  <chip> <in.bin>
//!   trinkets driver  [status|install|uninstall|udev]
//!   trinkets ch341   detect                  (JEDEC ID + database matches)
//!   trinkets ch341   id|read|blank|erase|write|verify <chip> [file]
//!   trinkets search  --ch341 <query...>      (CH341A/serial chip list)
//!
//! Options (anywhere on the line):
//!   --ovc <0-9>         VCC over-current trip level (0 = firmware default)
//!   --spi-clock <0-3>   T48 SPI clock code: 0=4, 1=8 (default), 2=15, 3=30 MHz
//!   --no-unprotect      don't send PROTECT_OFF before writing
//!   --protect           send PROTECT_ON after writing (chips that support it)
//!   --no-erase          write without erasing first (chip must already be blank)

mod ch341;

use std::{io::Write, process::ExitCode, sync::atomic::AtomicBool};

use trinkets_core::{
    ChipDatabase, ChipEntry, ChipFilter, ChipParams,
    db::ChipRef,
    xgecu::t48::{EXPECTED_FIRMWARE, Options, Phase, T48, Verify, first_mismatch},
};

/// Never set: the CLI has no cancel button (Ctrl+C ends the process).
static NO_CANCEL: AtomicBool = AtomicBool::new(false);

fn progress(label: &str) -> impl FnMut(usize, usize) + '_ {
    move |done, total| {
        eprint!("\r{label} {:3}%", done * 100 / total.max(1));
        let _ = std::io::stderr().flush();
        if done >= total {
            eprintln!();
        }
    }
}

/// Resolve a T48-capable chip from the embedded database.
fn chip(name: &str) -> Result<ChipParams, String> {
    let entry = ChipDatabase::global()
        .find_xgecu(name)
        .ok_or_else(|| format!("unknown chip '{name}' (try: trinkets search {name})"))?;
    let ChipEntry::Xgecu { name, record, .. } = entry else {
        unreachable!()
    };
    if !record.supports_t48() {
        return Err(format!("{name} is not supported by the T48"));
    }
    let mut params = record.to_chip_params();
    params.name = name.into();
    Ok(params)
}

fn search(query: &str, ch341: bool) {
    let db = ChipDatabase::global();
    let filter = if ch341 { ChipFilter::Ch341a } else { ChipFilter::T48 };
    let hits = db.search(query, filter, 50);
    for r in &hits {
        let wanted = match r {
            ChipRef::XgecuAlias(_) => !ch341,
            ChipRef::Serial(_) => ch341,
        };
        if wanted {
            let e = db.resolve(*r);
            println!(
                "{:<32} {:<20} {:<10} {} bytes",
                e.name(),
                e.manufacturer(),
                e.family_label(),
                e.capacity_bytes()
            );
        }
    }
    eprintln!(
        "{} match(es){}",
        hits.len(),
        if hits.len() == 50 { " (first 50)" } else { "" }
    );
}

/// Split `--flag value` options out of the positional arguments.
fn parse_options(args: &[String]) -> Result<(Vec<String>, Options), String> {
    let mut opts = Options::default();
    let mut pos = Vec::new();
    let mut it = args.iter();
    let num = |v: Option<&String>, max: u8, flag: &str| -> Result<u8, String> {
        v.and_then(|s| s.parse::<u8>().ok())
            .filter(|&n| n <= max)
            .ok_or_else(|| format!("{flag} needs a value 0-{max}"))
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--ovc" => opts.ovc_level = num(it.next(), 9, "--ovc")?,
            "--spi-clock" => opts.spi_clock = num(it.next(), 3, "--spi-clock")?,
            "--no-unprotect" => opts.unprotect_before_write = false,
            "--protect" => opts.protect_after_write = true,
            s if s.starts_with("--") => return Err(format!("unknown option '{s}'")),
            _ => pos.push(a.clone()),
        }
    }
    Ok((pos, opts))
}

fn run(args: &[String]) -> Result<(), String> {
    let e = |x: trinkets_core::Error| x.to_string();
    let no_erase = args.iter().any(|a| a == "--no-erase");
    let ch341_search = args.iter().any(|a| a == "--ch341");
    let args: Vec<String> = args
        .iter()
        .filter(|a| *a != "--no-erase" && *a != "--ch341")
        .cloned()
        .collect();
    let (args, options) = parse_options(&args)?;
    let cmd = args.first().map(String::as_str).unwrap_or("info");

    if cmd == "search" {
        search(&args[1..].join(" "), ch341_search);
        return Ok(());
    }
    if cmd == "ch341" {
        return ch341::run(&args[1..], no_erase);
    }
    if cmd == "driver" {
        return driver(args.get(1).map(String::as_str).unwrap_or("status"));
    }
    // Resolve the chip before touching the hardware.
    let c = if cmd == "info" {
        None
    } else {
        Some(chip(args.get(1).ok_or("missing chip name")?)?)
    };

    let mut p = T48::open_first().map_err(e)?;
    p.options = options;
    let i = &p.info;
    eprintln!(
        "{} fw {} (0x{:04x}{}) serial {} mfg {} VUSB {:.2} V {}",
        i.model.name(),
        i.firmware_str,
        i.firmware,
        if i.firmware == EXPECTED_FIRMWARE {
            ""
        } else {
            ", untested"
        },
        i.serial,
        i.mfg_date,
        i.vusb,
        if i.usb_speed == 1 { "high-speed" } else { "full-speed" }
    );
    let Some(c) = c else { return Ok(()) };

    // The session sends END_TRANS when dropped, so every early return below
    // powers the socket down.
    let mut s = p.session(&c).map_err(e)?;
    if c.has_chip_id() {
        let (ty, id) = s.read_id(&c).map_err(e)?;
        let ok = id == c.chip_id;
        eprintln!(
            "chip id 0x{id:04x} (type {ty}), expected 0x{:04x} {}",
            c.chip_id,
            if ok { "OK" } else { "MISMATCH" }
        );
        if !ok && cmd != "id" {
            return Err("chip ID mismatch: check chip orientation/seating".into());
        }
    }
    match cmd {
        "id" => {}
        "read" => {
            let out = args.get(2).ok_or("missing output file")?;
            let data = s.read_code(&c, &NO_CANCEL, progress("reading")).map_err(e)?;
            std::fs::write(out, &data).map_err(|x| x.to_string())?;
            eprintln!("wrote {} bytes to {out}", data.len());
        }
        "blank" => {
            let data = s.read_code(&c, &NO_CANCEL, progress("blank check")).map_err(e)?;
            if let Some(a) = data.iter().position(|&b| b != c.blank_value) {
                return Err(format!("not blank: 0x{:02x} at 0x{a:05x}", data[a]));
            }
            eprintln!("chip is blank");
        }
        "erase" => {
            if !c.can_erase() {
                return Err("chip is not electrically erasable".into());
            }
            s.erase(0, 0).map_err(e)?;
            eprintln!("erased");
        }
        "write" | "verify" => {
            let f = args.get(2).ok_or("missing input file")?;
            let mut img = std::fs::read(f).map_err(|x| x.to_string())?;
            if img.len() > c.code_memory_size as usize {
                return Err(format!(
                    "file is {} bytes, chip holds {}",
                    img.len(),
                    c.code_memory_size
                ));
            }
            img.resize(c.code_memory_size as usize, c.blank_value);
            if cmd == "write" {
                // erase → restart → unprotect → write → restart → verify → protect
                let mut w = progress("writing");
                let mut v = progress("verifying");
                let verdict = s
                    .program_verified(&img, !no_erase, &NO_CANCEL, |ph, d, t| match ph {
                        Phase::Write => w(d, t),
                        Phase::Verify => v(d, t),
                    })
                    .map_err(e)?;
                if let Verify::Mismatch {
                    offset,
                    expected,
                    actual,
                    ..
                } = verdict
                {
                    return Err(format!(
                        "verify failed at 0x{offset:05x}: file 0x{expected:02x}, chip 0x{actual:02x}"
                    ));
                }
            } else {
                let back = s.read_code(&c, &NO_CANCEL, progress("verifying")).map_err(e)?;
                if let Some((a, x, y)) = first_mismatch(&img, &back) {
                    return Err(format!("verify failed at 0x{a:05x}: file 0x{x:02x}, chip 0x{y:02x}"));
                }
            }
            eprintln!("verify OK");
        }
        other => return Err(format!("unknown command '{other}'")),
    }
    s.finish().map_err(e)
}

/// `trinkets driver …`: USB driver status and provisioning.
fn driver(sub: &str) -> Result<(), String> {
    use trinkets_core::driver::{self, Binding, TARGETS};
    match sub {
        "status" => {
            let devices: Vec<_> = trinkets_core::list_usb_devices().map_err(|e| e.to_string())?;
            let mut any = false;
            for d in &devices {
                let Some(t) = driver::target_for(d.vendor_id(), d.product_id()) else { continue };
                any = true;
                let state = match driver::binding(d) {
                    Binding::Ready => "ready".to_string(),
                    Binding::NeedsDriver(Some(s)) => format!("bound to '{s}', needs WinUSB: run `trinkets driver install`"),
                    Binding::NeedsDriver(None) => "no driver: run `trinkets driver install`".to_string(),
                };
                println!("{:<30} {:04x}:{:04x}  {state}", t.name, t.vid, t.pid);
            }
            if !any {
                println!("no supported programmer attached");
            }
            println!("\nsupported: {}", TARGETS.iter().map(|t| t.name).collect::<Vec<_>>().join(", "));
            Ok(())
        }
        "udev" => {
            print!("{}", driver::udev_rules());
            Ok(())
        }
        #[cfg(windows)]
        "install" | "uninstall" => {
            use driver::windows::{Action, run};
            let action = if sub == "install" { Action::Install } else { Action::Uninstall };
            eprintln!("requesting administrator rights (UAC prompt)...");
            let r = run(action).map_err(|e| e.to_string())?;
            for l in &r.lines {
                println!("{l}");
            }
            if r.ok { Ok(()) } else { Err(format!("driver {sub} failed")) }
        }
        #[cfg(not(windows))]
        "install" | "uninstall" => Err(if cfg!(target_os = "linux") {
            "on Linux, install the udev rule: trinkets driver udev | sudo tee /etc/udev/rules.d/60-trinkets.rules && sudo udevadm control --reload-rules && sudo udevadm trigger".into()
        } else {
            "no driver is needed on this platform".into()
        }),
        other => Err(format!("unknown driver command '{other}' (status, install, uninstall, udev)")),
    }
}

fn main() -> ExitCode {
    if let Some(code) = trinkets_core::driver::elevated_entry() {
        return ExitCode::from(code.clamp(0, 255) as u8);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}
