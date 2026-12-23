// SPDX-License-Identifier: GPL-3.0-or-later
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("no supported programmer found")]
    NoProgrammer,
    #[error("USB error: {0}")]
    Usb(#[from] nusb::Error),
    #[error("USB transfer error: {0}")]
    Transfer(#[from] nusb::transfer::TransferError),
    #[error("short transfer: expected {expected} bytes, got {got}")]
    Short { expected: usize, got: usize },
    #[error("unexpected programmer type {0} (not supported yet)")]
    UnsupportedModel(u8),
    #[error("programmer is in bootloader mode")]
    Bootloader,
    #[error("over-current protection tripped")]
    OverCurrent,
    #[error("operation cancelled")]
    Cancelled,
    #[error("invalid chip parameters: {0}")]
    BadChip(String),
    #[error("device reported error: {0}")]
    Device(String),
}

pub type Result<T> = std::result::Result<T, Error>;
