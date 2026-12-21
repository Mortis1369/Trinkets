// SPDX-License-Identifier: GPL-3.0-or-later
//! Cross-platform native file open/save dialogs with zero external dependencies.
//!
//! - Windows: direct Win32 `comdlg32.dll` (`GetOpenFileNameW` / `GetSaveFileNameW`).
//! - macOS: `osascript` native file chooser.
//! - Linux: `zenity` or `kdialog` fallback.

use std::path::PathBuf;

pub fn pick_open_file(title: &str) -> Option<PathBuf> {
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

pub fn pick_save_file(title: &str, default_name: &str) -> Option<PathBuf> {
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

#[cfg(target_os = "windows")]
fn win32_dialog(title: &str, save: bool, default_name: Option<&str>) -> Option<PathBuf> {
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

    let filter: Vec<u16> = "Binary / ROM Files (*.bin;*.rom;*.hex;*.eep)\0*.bin;*.rom;*.hex;*.eep\0All Files (*.*)\0*.*\0\0"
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
        return None;
    }
    let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    Some(PathBuf::from(OsString::from_wide(&file_buf[..end])))
}

#[cfg(target_os = "macos")]
fn macos_open_dialog(title: &str) -> Option<PathBuf> {
    let script = format!(
        "POSIX path of (choose file with prompt \"{}\")",
        title.replace('"', "")
    );
    let out = std::process::Command::new("osascript")
        .args(["-e", &script])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then(|| PathBuf::from(s))
}

#[cfg(target_os = "macos")]
fn macos_save_dialog(title: &str, default_name: &str) -> Option<PathBuf> {
    let script = format!(
        "POSIX path of (choose file name with prompt \"{}\" default name \"{}\")",
        title.replace('"', ""),
        default_name.replace('"', "")
    );
    let out = std::process::Command::new("osascript")
        .args(["-e", &script])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then(|| PathBuf::from(s))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_dialog(title: &str, save: bool, default_name: Option<&str>) -> Option<PathBuf> {
    let mut cmd = std::process::Command::new("zenity");
    cmd.arg("--file-selection").arg(format!("--title={title}"));
    if save {
        cmd.arg("--save").arg("--confirm-overwrite");
        if let Some(name) = default_name {
            cmd.arg(format!("--filename={name}"));
        }
    }
    if let Ok(out) = cmd.output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(PathBuf::from(s));
            }
        }
    }
    None
}
