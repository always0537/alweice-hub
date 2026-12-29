//! The messages of MCP (Streamable HTTP, JSON-RPC 2.0).

use serde_json::{Value, json};

/// The version the Hub asks for.
const VERSION: &str = "2025-06-18";

pub(crate) fn request(id: u64, method: &str, params: Value) -> Vec<u8> {
    let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    message.to_string().into_bytes()
}

pub(crate) fn initialize(id: u64) -> Vec<u8> {
    let params = json!({
        "protocolVersion": VERSION,
        "capabilities": {},
        "clientInfo": { "name": "Alweice Hub", "version": env!("CARGO_PKG_VERSION") },
    });
    request(id, "initialize", params)
}
