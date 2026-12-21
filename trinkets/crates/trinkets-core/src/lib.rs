// SPDX-License-Identifier: GPL-3.0-or-later
//! Trinkets core: programmer drivers and the chip model.
//!
//! Protocol knowledge for the XGecu programmers is derived from minipro
//! (GPLv3, <https://gitlab.com/DavidGriffith/minipro>) and cross-checked
//! against a Ghidra analysis of the vendor software.

pub mod chip;
pub mod error;
pub mod xgecu;

pub use chip::ChipParams;
pub use error::{Error, Result};
