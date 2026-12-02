//! Stage 4 §16.3 (核-14, 核-15): everything that differs between the systems the kernel runs on. Nothing outside this
//! folder calls the system directly (`pnpm lint`, except the worker's Unix socket in `transport.rs`):
//!
//! - [`sys`]: the POSIX calls and constants the kernel uses (the same on macOS, iOS and Linux);
//! - one file per system for what is not the same: the keychain, opening a file or link, the Trash, renaming without
//!   replacing, a process's start time.
//!
//! | | macOS | iOS | Linux |
//! |---|---|---|---|
//! | keychain | the keychain | none yet (stage 9) | none (stage 7's host brings one) |
//! | open a file or link | `/usr/bin/open` | `unsupported` (the shell does it) | `xdg-open` |
//! | Trash | `NSFileManager` | `unsupported` (stage 9) | `unsupported` |
//! | rename without replacing | `renameatx_np` | `renameatx_np` | `renameat2` |
//! | a process's start time | `proc_pidinfo` | none (no programs) | `/proc/<pid>/stat` |

pub mod sys;
// Stage 4.5 §6 (网-10): the key store of a multi-person host, an encrypted file (no system call; any Unix).
pub mod file_store;
// Stage 4.5 §7.2: Landlock on Linux (nothing elsewhere).
pub mod confine;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
pub use ios::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
