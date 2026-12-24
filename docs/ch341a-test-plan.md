# CH341A/B hardware test plan

First real-hardware test of the CH341A driver, the batched SPI transfers and
the Windows WinUSB driver installer. Paste the console output of each step
into `updates.md` (or hand it to the next agent session) afterwards.

## Before you start

- **Binaries:** use the CI build, not one from the laptop with the faulty RAM.
  GitHub → repo → **Actions** → latest green "CI" run on `main` → *Artifacts* →
  download **trinkets-Windows** (zip with `trinkets.exe` and `trinkets-gui.exe`).
  Unzip anywhere; nothing to install. The exes are unsigned, so Windows SmartScreen may say
  "Windows protected your PC": click *More info* → *Run anyway* (or right-click
  the zip → Properties → *Unblock* before unzipping).
- **Admin rights:** step 2 needs one UAC prompt and adds a self-signed
  certificate to the machine's trusted stores (removed again in step 8). On a
  locked-down work PC this may be blocked or against IT policy. If so, run the
  test on your own machine instead.
- **Chip:** any 25-series SPI flash (W25Qxx, MX25Lxx, GD25Qxx, …) in the
  ZIF/clip, pin 1 aligned, **3.3 V** jumper unless the chip is 5 V. Steps 1–4
  only read. Steps 5–6 **erase and rewrite** the chip, so only use a chip whose
  contents you can lose (the backup from step 4 is restored in step 6). An
  SST25VF0xx is a bonus: it exercises the AAI write path.
- Close AsProgrammer/NeoProgrammer: one program at a time can own the CH341A.

Commands below assume PowerShell, in the folder with `trinkets.exe`.

## 1. Driver status (before)

```
.\trinkets driver status
```
Expected: `WCH CH341A/B (SPI/I2C mode) 1a86:5512` followed by
`bound to 'CH341PAR'…` (WCH driver) or `no driver…`.

## 2. Install the WinUSB driver (one UAC prompt)

```
.\trinkets driver install
.\trinkets driver status
```
Expected: `signed catalog … (private key deleted)`,
`driver package added`, `WCH CH341A/B (SPI/I2C mode): WinUSB installed`,
then status says `ready`. If it says `reboot required`, reboot and continue.

## 3. Identify the chip

```
.\trinkets ch341 detect
```
Expected: `SPI JEDEC ID: 0xEF4017` (example) and one or more matching chip
names. Use the exact name it prints as `<chip>` below (or find it with
`.\trinkets search --ch341 w25q64`).

## 4. Read twice and compare (non-destructive)

```
Measure-Command { .\trinkets ch341 read <chip> backup1.bin } | Select TotalSeconds
.\trinkets ch341 read <chip> backup2.bin
Get-FileHash backup1.bin, backup2.bin
```
Expected: identical hashes. Note the read time (an 8 MB chip should take
seconds, not minutes; that measures the batched-SPI change).

## 5. Erase / blank / write / verify (destroys the chip contents)

```
.\trinkets ch341 erase <chip>
.\trinkets ch341 blank <chip>
$n = (Get-Item backup1.bin).Length; $b = New-Object byte[] $n; (New-Object Random 1).NextBytes($b); [IO.File]::WriteAllBytes("$PWD\pattern.bin", $b)
Measure-Command { .\trinkets ch341 write <chip> pattern.bin } | Select TotalSeconds
.\trinkets ch341 verify <chip> pattern.bin
.\trinkets ch341 verify <chip> backup1.bin
```
Expected: `erased`, `chip is blank`, `verify OK` twice (the write verifies
by itself too), and the last command **fails** with a mismatch (proves verify
really compares).

## 6. Restore the original contents

```
.\trinkets ch341 write <chip> backup1.bin
.\trinkets ch341 read <chip> final.bin
Get-FileHash backup1.bin, final.bin
```
Expected: identical hashes.

## 7. GUI quick check

Run `trinkets-gui.exe`, then: Rescan → the CH341A card shows as ready →
search and select the chip → **Read ID** → **Read Chip** → **Verify** against
`backup1.bin` (Load it first). Optional: open *Drivers* to see the
Install/Remove buttons.

## 8. Remove the Trinkets driver (one UAC prompt)

```
.\trinkets driver uninstall
.\trinkets driver status
```
Expected: `removed driver package oemNN.inf`, certificates removed from Root,
TrustedPublisher and CA, and the CH341A back on `CH341PAR` (or `no driver`
if the WCH driver was never installed). Unplug/replug if status still says
WinUSB.

## If something fails

Copy the exact output. Useful extras:
`.\trinkets ch341 id <chip>`, and for I2C EEPROMs (24Cxx, no ID)
`.\trinkets ch341 read 24C02 eeprom.bin` with the chip in the 24xx socket
area.
