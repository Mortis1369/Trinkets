// SPDX-License-Identifier: GPL-3.0-or-later
//! Trinkets core: programmer drivers and the chip model.
//!
//! Protocol knowledge for the XGecu programmers is derived from minipro
//! (GPLv3, <https://gitlab.com/DavidGriffith/minipro>) and cross-checked
//! against a Ghidra analysis of the vendor software.

pub mod ch341a;
pub mod chip;
pub mod db;
pub mod diff;
pub mod error;
pub mod hexfile;
pub mod programmer;
pub mod xgecu;

pub use chip::ChipParams;
pub use db::{ChipDatabase, ChipEntry, ChipFilter};
pub use diff::{BinaryBuffer, DiffSummary};
pub use error::{Error, Result};
pub use programmer::{DetectedProgrammer, Programmer, ProgrammerKind};
