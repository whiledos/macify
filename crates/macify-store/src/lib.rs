//! Macify's data (PLAN.md section 13). Settings stay in `%APPDATA%\Macify`, local state in `%LOCALAPPDATA%\Macify`;
//! each app keeps its data in a folder of its own with a format version.

pub mod database;
pub mod files;
pub mod secrets;
pub mod upgrade;

pub use database::Database;
