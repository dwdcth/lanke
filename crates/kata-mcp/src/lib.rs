//! Model Context Protocol (MCP) server for `kata_rs`.
//!
//! Exposes a clean JSON-RPC 2.0 stdio interface over `kata-core`,
//! `kata-engine`, and `kata-ai` (zero GUI/CPUI dependency) so external AI
//! agents can start Go games, inspect boards, play legal moves, invoke KataGo
//! analysis, play against any of the 17 KaTrain AI strategies, navigate
//! variations, import/export SGFs, and generate KaTrain game reports.

pub mod error;
pub mod protocol;
pub mod resources;
pub mod server;
pub mod session;
pub mod tools;
pub mod tools_coach;
pub mod tools_learn;
pub mod tools_rating;
pub mod tools_records;

pub use error::McpError;
pub use server::McpServer;
pub use session::{CreateGameSpec, EngineMode, McpConfig, McpGameSession};
