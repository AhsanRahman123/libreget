pub use libreget_app_core::commands::tools::ai::*;

use serde::Serialize;

use super::err;

// ── Servidor MCP (desktop only) ──

#[derive(Serialize)]
pub struct McpStatus {
    pub enabled: bool,
    pub bridge_enabled: bool,
    pub port: u16,
    pub url: String,
    pub token: String,
    pub tools: Vec<crate::mcp::ToolDef>,
    pub snippets: Vec<(String, String)>,
}

#[tauri::command]
pub fn tool_mcp_status(app: tauri::AppHandle) -> McpStatus {
    let settings = crate::storage::config::load_settings(&app);
    let url = if settings.bridge.port == 0 {
        String::new()
    } else {
        format!("http://127.0.0.1:{}/mcp", settings.bridge.port)
    };
    McpStatus {
        enabled: crate::mcp::enabled(),
        bridge_enabled: settings.bridge.enabled,
        port: settings.bridge.port,
        snippets: crate::mcp::client_snippets(&url, &settings.bridge.token),
        url,
        token: settings.bridge.token,
        tools: crate::mcp::tools(),
    }
}

#[tauri::command]
pub fn tool_mcp_set_enabled(enabled: bool) -> Result<bool, String> {
    crate::mcp::set_enabled(enabled)?;
    Ok(crate::mcp::enabled())
}

/// Faz um `initialize` + `tools/list` de verdade contra o proprio endpoint,
/// para provar que a porta, o token e o servidor respondem.
#[tauri::command]
pub async fn tool_mcp_selftest(app: tauri::AppHandle) -> Result<String, String> {
    let settings = crate::storage::config::load_settings(&app);
    if settings.bridge.port == 0 {
        return Err("bridge sem porta".into());
    }
    let url = format!("http://127.0.0.1:{}/mcp", settings.bridge.port);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(err)?;
    let init = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": crate::mcp::PROTOCOL,
            "capabilities": {},
            "clientInfo": { "name": "libreget-selftest", "version": "1" }
        }
    });
    let r: serde_json::Value = client
        .post(&url)
        .bearer_auth(&settings.bridge.token)
        .json(&init)
        .send()
        .await
        .map_err(err)?
        .error_for_status()
        .map_err(err)?
        .json()
        .await
        .map_err(err)?;
    let version = r["result"]["protocolVersion"]
        .as_str()
        .unwrap_or("?")
        .to_string();
    let list = serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
    let r: serde_json::Value = client
        .post(&url)
        .bearer_auth(&settings.bridge.token)
        .json(&list)
        .send()
        .await
        .map_err(err)?
        .json()
        .await
        .map_err(err)?;
    let n = r["result"]["tools"]
        .as_array()
        .map(|a| a.len())
        .unwrap_or(0);
    Ok(format!("{} · {} tools · {}", version, n, url))
}
