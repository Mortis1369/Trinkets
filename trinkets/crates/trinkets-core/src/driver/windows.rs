// SPDX-License-Identifier: GPL-3.0-or-later
//! Windows WinUSB driver installation (see the parent module for the design).
//!
//! The unprivileged process only asks for elevation and reads a report. The
//! elevated process (this same executable, started with `ELEVATED_ARG`)
//! generates the INF itself, in a directory it creates under
//! `%ProgramData%\Trinkets\driver`, which unprivileged users cannot write to.
//! So nothing a normal user can modify is ever signed.

use std::{
    ffi::OsStr,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use windows_sys::Win32::{
    Devices::DeviceAndDriverInstallation::{INSTALLFLAG_FORCE, UpdateDriverForPlugAndPlayDevicesW},
    Foundation::{CloseHandle, GetLastError, WAIT_OBJECT_0},
    System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
    UI::Shell::{
        IsUserAnAdmin, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    },
};

use nusb::MaybeFuture;

use super::{Binding, CAT_NAME, INF_NAME, TARGETS, binding, generate_inf};
use crate::{Error, Result};

/// First argument of the elevated helper invocation:
/// `<exe> --trinkets-driver-elevated <install|uninstall> <report-file>`.
pub const ELEVATED_ARG: &str = "--trinkets-driver-elevated";

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SW_HIDE: i32 = 0;
const ERROR_CANCELLED: u32 = 1223;

/// Subject prefix of the per-machine signing certificates.
const CERT_SUBJECT: &str = "CN=Trinkets local driver signer";

/// Result of an install/uninstall run.
#[derive(Debug, Clone)]
pub struct DriverReport {
    pub ok: bool,
    pub lines: Vec<String>,
}

/// What the elevated helper should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Install,
    Uninstall,
}

impl Action {
    fn arg(self) -> &'static str {
        match self {
            Action::Install => "install",
            Action::Uninstall => "uninstall",
        }
    }
}

const SIGN_SCRIPT: &str = r#"
param([Parameter(Mandatory=$true)][string]$Pkg, [Parameter(Mandatory=$true)][string]$Subject)
$ErrorActionPreference = 'Stop'
try {
  $inf = Join-Path $Pkg 'trinkets_winusb.inf'
  $cat = Join-Path $Pkg 'trinkets_winusb.cat'
  New-FileCatalog -Path $inf -CatalogFilePath $cat -CatalogVersion 2 | Out-Null
  $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject "$Subject $env:COMPUTERNAME $(Get-Date -Format yyyy-MM-dd)" `
      -CertStoreLocation Cert:\LocalMachine\My -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 `
      -KeyExportPolicy NonExportable -NotAfter (Get-Date).AddYears(30)
  try {
    $pub = Join-Path $Pkg 'trinkets_signer.cer'
    Export-Certificate -Cert $cert -FilePath $pub | Out-Null
    Import-Certificate -FilePath $pub -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
    Import-Certificate -FilePath $pub -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null
    $sig = Set-AuthenticodeSignature -FilePath $cat -Certificate $cert -HashAlgorithm SHA256
    if ($sig.Status -ne 'Valid') { throw "catalog signature status: $($sig.Status) $($sig.StatusMessage)" }
  } finally {
    # The private key is never needed again: delete it so this certificate
    # cannot sign anything else.
    Remove-Item -Path ("Cert:\LocalMachine\My\" + $cert.Thumbprint) -DeleteKey
  }
  "signed catalog with certificate $($cert.Thumbprint) (private key deleted)"
  exit 0
} catch { "ERROR: $_"; exit 1 }
"#;

const UNINSTALL_SCRIPT: &str = r#"
param([Parameter(Mandatory=$true)][string]$Subject)
$ErrorActionPreference = 'Continue'
$failed = $false
$pnputil = Join-Path $env:SystemRoot 'System32\pnputil.exe'
$found = Get-ChildItem (Join-Path $env:SystemRoot 'INF') -Filter 'oem*.inf' |
  Where-Object { Select-String -Path $_.FullName -Pattern 'CatalogFile\s*=\s*trinkets_winusb\.cat' -Quiet }
foreach ($f in $found) {
  & $pnputil /delete-driver $f.Name /uninstall /force | Out-Null
  if ($LASTEXITCODE -eq 0) { "removed driver package $($f.Name)" } else { "ERROR: pnputil could not remove $($f.Name) (exit $LASTEXITCODE)"; $failed = $true }
}
if (-not $found) { "no Trinkets driver packages installed" }
# Match with or without the quotes Windows adds around names with commas.
$name = $Subject -replace '^CN=', ''
foreach ($store in 'Root','TrustedPublisher','CA','My') {
  Get-ChildItem "Cert:\LocalMachine\$store" | Where-Object { $_.Subject -like "CN=$name*" -or $_.Subject -like "CN=`"$name*" } | ForEach-Object {
    Remove-Item -Path $_.PSPath
    "removed certificate $($_.Thumbprint) from $store"
  }
}
if ($failed) { exit 1 } else { exit 0 }
"#;

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

fn system32(exe: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    Path::new(&root).join("System32").join(exe)
}

fn powershell() -> PathBuf {
    system32("WindowsPowerShell\\v1.0\\powershell.exe")
}

/// True when this process already has administrator rights.
pub fn is_elevated() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// Install (or uninstall) the Trinkets WinUSB driver package. Shows one UAC
/// prompt unless already elevated. Blocks until the helper finishes.
pub fn run(action: Action) -> Result<DriverReport> {
    let report = std::env::temp_dir().join(format!(
        "trinkets-driver-{}-{}.txt",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_file(&report);
    let code = if is_elevated() {
        elevated_main(action, &report)
    } else {
        spawn_elevated(action, &report)?
    };
    let text = std::fs::read_to_string(&report).unwrap_or_default();
    let _ = std::fs::remove_file(&report);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if lines.is_empty() {
        lines.push(format!("driver helper exited with code {code} and wrote no report"));
    }
    Ok(DriverReport { ok: code == 0, lines })
}

fn spawn_elevated(action: Action, report: &Path) -> Result<i32> {
    let exe = std::env::current_exe().map_err(|e| Error::Device(format!("current_exe: {e}")))?;
    let params = format!("{ELEVATED_ARG} {} \"{}\"", action.arg(), report.display());
    let file = wide(exe.as_os_str());
    let params = wide(OsStr::new(&params));
    let verb = wide(OsStr::new("runas"));
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file.as_ptr();
    sei.lpParameters = params.as_ptr();
    sei.nShow = SW_HIDE;
    if unsafe { ShellExecuteExW(&mut sei) } == 0 {
        let err = unsafe { GetLastError() };
        return Err(Error::Device(if err == ERROR_CANCELLED {
            "administrator permission was declined (UAC prompt cancelled)".into()
        } else {
            format!("could not start the elevated driver helper (Win32 error {err})")
        }));
    }
    if sei.hProcess.is_null() {
        return Err(Error::Device("elevated driver helper did not return a process handle".into()));
    }
    let mut code: u32 = 1;
    unsafe {
        if WaitForSingleObject(sei.hProcess, INFINITE) == WAIT_OBJECT_0 {
            GetExitCodeProcess(sei.hProcess, &mut code);
        }
        CloseHandle(sei.hProcess);
    }
    Ok(code as i32)
}

/// Run a script with Windows PowerShell 5.1 (inbox on Windows 10/11).
fn run_script(dir: &Path, name: &str, body: &str, args: &[&OsStr], log: &mut Vec<String>) -> bool {
    let path = dir.join(name);
    if let Err(e) = std::fs::write(&path, body) {
        log.push(format!("ERROR: cannot write {}: {e}", path.display()));
        return false;
    }
    let out = Command::new(powershell())
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&path)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let _ = std::fs::remove_file(&path);
    match out {
        Ok(o) => {
            for l in String::from_utf8_lossy(&o.stdout)
                .lines()
                .chain(String::from_utf8_lossy(&o.stderr).lines())
            {
                if !l.trim().is_empty() {
                    log.push(l.trim_end().to_string());
                }
            }
            o.status.success()
        }
        Err(e) => {
            log.push(format!("ERROR: cannot run PowerShell: {e}"));
            false
        }
    }
}

/// Entry point of the elevated helper. Writes a line-based report to
/// `report` and returns the process exit code (0 = success).
pub fn elevated_main(action: Action, report: &Path) -> i32 {
    let mut log = Vec::new();
    let ok = if !is_elevated() {
        log.push("ERROR: the driver helper needs administrator rights".into());
        false
    } else {
        match action {
            Action::Install => install(&mut log),
            Action::Uninstall => uninstall(&mut log),
        }
    };
    let _ = std::fs::write(report, log.join("\n"));
    if ok { 0 } else { 1 }
}

fn work_dir(log: &mut Vec<String>) -> Option<PathBuf> {
    let base = std::env::var_os("ProgramData").unwrap_or_else(|| "C:\\ProgramData".into());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let dir = Path::new(&base)
        .join("Trinkets")
        .join("driver")
        .join(format!("pkg-{stamp}"));
    match std::fs::create_dir_all(&dir) {
        Ok(()) => Some(dir),
        Err(e) => {
            log.push(format!("ERROR: cannot create {}: {e}", dir.display()));
            None
        }
    }
}

fn install(log: &mut Vec<String>) -> bool {
    let Some(dir) = work_dir(log) else { return false };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let inf = dir.join(INF_NAME);
    if let Err(e) = std::fs::write(&inf, generate_inf(TARGETS, now)) {
        log.push(format!("ERROR: cannot write {}: {e}", inf.display()));
        return false;
    }
    let _ = std::fs::remove_file(dir.join(CAT_NAME));

    if !run_script(
        &dir,
        "sign.ps1",
        SIGN_SCRIPT,
        &[
            OsStr::new("-Pkg"),
            dir.as_os_str(),
            OsStr::new("-Subject"),
            OsStr::new(CERT_SUBJECT),
        ],
        log,
    ) {
        log.push("ERROR: signing the driver package failed".into());
        return false;
    }

    // Stage in the driver store (also validates the signature), so devices
    // plugged in later pick the package up when no better driver exists.
    match Command::new(system32("pnputil.exe"))
        .arg("/add-driver")
        .arg(&inf)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(o) if o.status.success() => log.push("driver package added to the driver store".into()),
        Ok(o) => {
            log.push(format!(
                "ERROR: pnputil rejected the package (exit {}): {}",
                o.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&o.stdout).trim()
            ));
            return false;
        }
        Err(e) => {
            log.push(format!("ERROR: cannot run pnputil: {e}"));
            return false;
        }
    }

    // Force WinUSB onto attached devices that are on another driver.
    let mut ok = true;
    let devices: Vec<nusb::DeviceInfo> = match nusb::list_devices().wait() {
        Ok(it) => it.collect(),
        Err(e) => {
            log.push(format!("warning: cannot enumerate USB devices: {e}"));
            Vec::new()
        }
    };
    let inf_w = wide(inf.as_os_str());
    for t in TARGETS {
        let attached: Vec<_> = devices
            .iter()
            .filter(|d| d.vendor_id() == t.vid && d.product_id() == t.pid)
            .collect();
        if attached.is_empty() {
            log.push(format!("{}: not attached (staged for next plug-in)", t.name));
            continue;
        }
        if attached.iter().all(|d| binding(d) == Binding::Ready) {
            log.push(format!("{}: already on WinUSB, left unchanged", t.name));
            continue;
        }
        let hwid = wide(OsStr::new(&t.hardware_id()));
        let mut reboot = 0;
        let res = unsafe {
            UpdateDriverForPlugAndPlayDevicesW(
                std::ptr::null_mut(),
                hwid.as_ptr(),
                inf_w.as_ptr(),
                INSTALLFLAG_FORCE,
                &mut reboot,
            )
        };
        if res != 0 {
            log.push(format!(
                "{}: WinUSB installed{}",
                t.name,
                if reboot != 0 { " (reboot required)" } else { "" }
            ));
        } else {
            let err = unsafe { GetLastError() };
            log.push(format!("ERROR: {}: driver update failed (Win32 error 0x{err:08x})", t.name));
            ok = false;
        }
    }
    // The driver store holds its own copy now; drop the staging folder.
    let _ = std::fs::remove_dir_all(&dir);
    ok
}

fn uninstall(log: &mut Vec<String>) -> bool {
    let Some(dir) = work_dir(log) else { return false };
    let ok = run_script(
        &dir,
        "uninstall.ps1",
        UNINSTALL_SCRIPT,
        &[OsStr::new("-Subject"), OsStr::new(CERT_SUBJECT)],
        log,
    );
    // Remove all staging folders (only ever created by the elevated helper).
    if let Some(base) = dir.parent() {
        let _ = std::fs::remove_dir_all(base);
    }
    ok
}
