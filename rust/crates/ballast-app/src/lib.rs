//! What the app for Linux and Windows decides and says, without a window or a
//! toolkit, so it can be tested. The views only draw what these return.
//!
//! The Mac has the SwiftUI app: there this is empty.
#![cfg(not(target_os = "macos"))]

pub mod apps;
pub mod block;
pub mod cleanup;
pub mod consequences;
pub mod drives;
pub mod due;
pub mod duplicates;
pub mod editing;
pub mod engine;
pub mod explorer;
pub mod findings;
pub mod free_space;
pub mod growth;
pub mod health;
pub mod history;
pub mod home;
pub mod media;
pub mod palette;
pub mod past_load;
pub mod performance;
pub mod phone;
pub mod plan;
pub mod progress;
pub mod projects;
pub mod report;
pub mod saved;
pub mod scale;
pub mod snapshots;
pub mod system_data;
pub mod text;
pub mod tools;
pub mod treemap;
pub mod welcome;
