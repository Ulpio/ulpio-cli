//! Biblioteca do Ulpio: gerenciador de pacotes para Windows baseado no catálogo do winget.

pub mod paths;
pub mod net;
pub mod catalog;
pub mod state;
pub mod config;
pub mod sync;
pub mod version;
pub mod autopin;
pub mod resolve;
pub mod select;
pub mod download;
pub mod exec;
pub mod installed;
pub mod msix;
pub mod selfupdate;
pub mod inuse;
pub mod detect;
pub mod elevate;
pub mod scheduler;
pub mod ui;
pub mod commands;
pub mod cli;
pub mod cancel;
pub mod lock;
pub mod clean;
pub mod shim;
