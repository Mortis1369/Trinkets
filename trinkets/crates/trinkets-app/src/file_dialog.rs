// SPDX-License-Identifier: GPL-3.0-or-later
//! Cross-platform file open/save dialogs with zero external dependencies,
//! plus a built-in egui file browser fallback when no OS dialog tool is present.
//!
//! - Windows: direct Win32 `comdlg32.dll` (`GetOpenFileNameW` / `GetSaveFileNameW`).
//! - macOS: `osascript` native file chooser.
//! - Linux: `zenity` -> `kdialog` -> built-in egui file browser modal.

use std::path::PathBuf;

use eframe::egui::{self, RichText};

use crate::theme;

/// Outcome of requesting a native OS file dialog.
#[derive(Debug, Clone)]
pub enum DialogResult {
    Selected(PathBuf),
    Cancelled,
    /// Native dialog tool unavailable on this host; caller should open `FileBrowserModal`.
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    Unavailable,
}

pub fn pick_open_file(title: &str) -> DialogResult {
    #[cfg(target_os = "windows")]
    {
        win32_dialog(title, false, None)
    }
    #[cfg(target_os = "macos")]
    {
        macos_open_dialog(title)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux_dialog(title, false, None)
    }
}

pub fn pick_save_file(title: &str, default_name: &str) -> DialogResult {
    #[cfg(target_os = "windows")]
    {
        win32_dialog(title, true, Some(default_name))
    }
    #[cfg(target_os = "macos")]
    {
        macos_save_dialog(title, default_name)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux_dialog(title, true, Some(default_name))
    }
}

/// Purpose of an open in-app `FileBrowserModal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserMode {
    Open,
    Save,
}

/// Built-in, zero-dependency egui file browser modal used as a universal fallback
/// when native desktop dialog helpers are absent (e.g. minimal Linux setups).
pub struct FileBrowserModal {
    pub title: String,
    pub mode: BrowserMode,
    pub current_dir: PathBuf,
    pub filename: String,
    pub error: Option<String>,
}

pub enum BrowserOutcome {
    Open,
    Selected(PathBuf),
    Cancelled,
}

impl FileBrowserModal {
    pub fn new(title: impl Into<String>, mode: BrowserMode, default_name: Option<&str>) -> Self {
        let current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self {
            title: title.into(),
            mode,
            current_dir,
            filename: default_name.unwrap_or_default().to_string(),
            error: None,
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> BrowserOutcome {
        let mut outcome = BrowserOutcome::Open;
        egui::Window::new(&self.title)
            .collapsible(false)
            .resizable(true)
            .default_size([520.0, 380.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("⬆ Up").clicked()
                        && let Some(parent) = self.current_dir.parent()
                    {
                        self.current_dir = parent.to_path_buf();
                        self.error = None;
                    }
                    ui.label(
                        RichText::new(self.current_dir.display().to_string())
                            .monospace()
                            .small()
                            .color(theme::TEXT_MUTED),
                    );
                });
                ui.separator();

                let mut dirs = Vec::new();
                let mut files = Vec::new();
                match std::fs::read_dir(&self.current_dir) {
                    Ok(rd) => {
                        for entry in rd.flatten() {
                            let path = entry.path();
                            if path.is_dir() {
                                dirs.push(path);
                            } else {
                                files.push(path);
                            }
                        }
                        dirs.sort();
                        files.sort();
                    }
                    Err(e) => {
                        self.error = Some(format!("Cannot read directory: {e}"));
                    }
                }

                egui::ScrollArea::vertical()
                    .id_salt("builtin_file_browser_scroll")
                    .max_height(240.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for dir in &dirs {
                            let name = dir
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            if ui
                                .selectable_label(
                                    false,
                                    RichText::new(format!("[DIR] {name}")).color(theme::ACCENT_BRIGHT),
                                )
                                .clicked()
                            {
                                self.current_dir = dir.clone();
                                self.error = None;
                            }
                        }
                        for file in &files {
                            let name = file
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            let selected = self.filename == name;
                            let resp = ui.selectable_label(selected, &name);
                            if resp.clicked() {
                                self.filename = name;
                                self.error = None;
                            }
                            if resp.double_clicked() && self.mode == BrowserMode::Open {
                                outcome = BrowserOutcome::Selected(file.clone());
                            }
                        }
                    });

                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("File:").small().color(theme::TEXT_MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.filename)
                            .desired_width(ui.available_width()),
                    );
                });

                if let Some(err) = &self.error {
                    ui.label(RichText::new(err).small().color(theme::ERR_RED));
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        outcome = BrowserOutcome::Cancelled;
                    }
                    let action_label = match self.mode {
                        BrowserMode::Open => "Open",
                        BrowserMode::Save => "Save",
                    };
                    if theme::accent_button(ui, action_label).clicked() {
                        let trimmed = self.filename.trim();
                        if trimmed.is_empty() {
                            self.error = Some("Enter or select a filename.".into());
                        } else {
                            let candidate = PathBuf::from(trimmed);
                            let full = if candidate.is_absolute() {
                                candidate
                            } else {
                                self.current_dir.join(candidate)
                            };
                            if self.mode == BrowserMode::Open && !full.is_file() {
                                self.error = Some("File does not exist.".into());
                            } else {
                                outcome = BrowserOutcome::Selected(full);
                            }
                        }
                    }
                });
            });
        outcome
    }
}

#[cfg(target_os = "windows")]
fn win32_dialog(title: &str, save: bool, default_name: Option<&str>) -> DialogResult {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::ptr;

    #[repr(C)]
    #[allow(non_snake_case)]
    struct OpenFileNameW {
        lStructSize: u32,
        hwndOwner: *mut core::ffi::c_void,
        hInstance: *mut core::ffi::c_void,
        lpstrFilter: *const u16,
        lpstrCustomFilter: *mut u16,
        nMaxCustFilter: u32,
        nFilterIndex: u32,
        lpstrFile: *mut u16,
        nMaxFile: u32,
        lpstrFileTitle: *mut u16,
        nMaxFileTitle: u32,
        lpstrInitialDir: *const u16,
        lpstrTitle: *const u16,
        Flags: u32,
        nFileOffset: u16,
        nFileExtension: u16,
        lpstrDefExt: *const u16,
        lCustData: usize,
        lpfnHook: *mut core::ffi::c_void,
        lpTemplateName: *const u16,
        pvReserved: *mut core::ffi::c_void,
        dwReserved: u32,
        FlagsEx: u32,
    }

    #[link(name = "comdlg32")]
    unsafe extern "system" {
        fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
        fn GetSaveFileNameW(ofn: *mut OpenFileNameW) -> i32;
    }

    let filter: Vec<u16> = "Firmware Files (*.bin;*.rom;*.hex;*.ihx;*.eep;*.srec;*.s19;*.s28;*.s37;*.mot)\0*.bin;*.rom;*.hex;*.ihx;*.eep;*.srec;*.s19;*.s28;*.s37;*.mot\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title_w: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    let def_ext: Vec<u16> = "bin\0".encode_utf16().collect();

    let mut file_buf = vec![0u16; 4096];
    if let Some(name) = default_name {
        for (i, u) in name.encode_utf16().take(file_buf.len() - 1).enumerate() {
            file_buf[i] = u;
        }
    }

    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;

    let flags = if save {
        OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR
    } else {
        OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR
    };

    let mut ofn = OpenFileNameW {
        lStructSize: std::mem::size_of::<OpenFileNameW>() as u32,
        hwndOwner: ptr::null_mut(),
        hInstance: ptr::null_mut(),
        lpstrFilter: filter.as_ptr(),
        lpstrCustomFilter: ptr::null_mut(),
        nMaxCustFilter: 0,
        nFilterIndex: 1,
        lpstrFile: file_buf.as_mut_ptr(),
        nMaxFile: file_buf.len() as u32,
        lpstrFileTitle: ptr::null_mut(),
        nMaxFileTitle: 0,
        lpstrInitialDir: ptr::null(),
        lpstrTitle: title_w.as_ptr(),
        Flags: flags,
        nFileOffset: 0,
        nFileExtension: 0,
        lpstrDefExt: def_ext.as_ptr(),
        lCustData: 0,
        lpfnHook: ptr::null_mut(),
        lpTemplateName: ptr::null(),
        pvReserved: ptr::null_mut(),
        dwReserved: 0,
        FlagsEx: 0,
    };

    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    };
    if ok == 0 {
        return DialogResult::Cancelled;
    }
    let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    DialogResult::Selected(PathBuf::from(OsString::from_wide(&file_buf[..end])))
}

#[cfg(target_os = "macos")]
fn macos_open_dialog(title: &str) -> DialogResult {
    let script = format!(
        "POSIX path of (choose file with prompt \"{}\")",
        title.replace('"', "")
    );
    match std::process::Command::new("osascript")
        .args(["-e", &script])
        .output()
    {
        Ok(out) if out.status.success() => {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if s.is_empty() {
                DialogResult::Cancelled
            } else {
                DialogResult::Selected(PathBuf::from(s))
            }
        }
        Ok(_) => DialogResult::Cancelled,
        Err(_) => DialogResult::Unavailable,
    }
}

#[cfg(target_os = "macos")]
fn macos_save_dialog(title: &str, default_name: &str) -> DialogResult {
    let script = format!(
        "POSIX path of (choose file name with prompt \"{}\" default name \"{}\")",
        title.replace('"', ""),
        default_name.replace('"', "")
    );
    match std::process::Command::new("osascript")
        .args(["-e", &script])
        .output()
    {
        Ok(out) if out.status.success() => {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if s.is_empty() {
                DialogResult::Cancelled
            } else {
                DialogResult::Selected(PathBuf::from(s))
            }
        }
        Ok(_) => DialogResult::Cancelled,
        Err(_) => DialogResult::Unavailable,
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_dialog(title: &str, save: bool, default_name: Option<&str>) -> DialogResult {
    // 1. Try zenity
    let mut zenity = std::process::Command::new("zenity");
    zenity
        .arg("--file-selection")
        .arg(format!("--title={title}"));
    if save {
        zenity.arg("--save").arg("--confirm-overwrite");
        if let Some(name) = default_name {
            zenity.arg(format!("--filename={name}"));
        }
    }
    match zenity.output() {
        Ok(out) if out.status.success() => {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return if s.is_empty() {
                DialogResult::Cancelled
            } else {
                DialogResult::Selected(PathBuf::from(s))
            };
        }
        Ok(_) => return DialogResult::Cancelled,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {}
    }

    // 2. Fallback to kdialog
    let mut kdialog = std::process::Command::new("kdialog");
    kdialog.arg("--title").arg(title);
    if save {
        kdialog.arg("--getsavefilename");
        kdialog.arg(default_name.unwrap_or("dump.bin"));
    } else {
        kdialog.arg("--getopenfilename").arg(".");
    }
    match kdialog.output() {
        Ok(out) if out.status.success() => {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if s.is_empty() {
                DialogResult::Cancelled
            } else {
                DialogResult::Selected(PathBuf::from(s))
            }
        }
        Ok(_) => DialogResult::Cancelled,
        Err(_) => DialogResult::Unavailable,
    }
}
