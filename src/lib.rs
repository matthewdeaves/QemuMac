//! QemuMac: run classic Macs in QEMU. Pure logic (`config`, `db`, `qemu`, `hfs`,
//! `cli`) is kept apart from the modules that touch files and processes.

pub mod catalog;
pub mod cli;
pub mod config;
pub mod db;
pub mod doctor;
pub mod download;
pub mod fail;
pub mod fetch;
pub mod files;
pub mod hfs;
pub mod host;
pub mod install;
pub mod inuse;
pub mod lock;
pub mod macroman;
pub mod new;
pub mod pram;
pub mod proc;
pub mod qemu;
pub mod run;
pub mod shared;
pub mod ui;
