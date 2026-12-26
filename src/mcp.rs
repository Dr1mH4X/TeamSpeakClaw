pub mod content;
pub mod http_transport;
pub mod naming;
pub mod oauth;
pub mod redact;
pub mod supervisor;

#[cfg(test)]
pub use content::McpCallOutput;
#[cfg(test)]
pub use naming::public_tool_name;
#[cfg(test)]
pub use supervisor::McpServerStatus;
pub use supervisor::{McpCallError, McpManager, McpServerState, McpToolInfo};

#[cfg(test)]
mod tests {
    use super::{
        public_tool_name, McpCallError, McpCallOutput, McpManager, McpServerState, McpServerStatus,
        McpToolInfo,
    };
    use crate::config::McpTransport;
    use serde_json::json;
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn root_reexports_expose_complete_mcp_surface() {
        let name = public_tool_name("demo", "ping");
        let status = McpServerStatus {
            name: "demo".to_string(),
            description: "Demo server".to_string(),
            transport: McpTransport::Stdio,
            state: McpServerState::Connected,
            tool_count: 1,
            last_error: None,
        };
        let tool = McpToolInfo {
            public_name: name.clone(),
            server_name: "demo".to_string(),
            raw_name: "ping".to_string(),
            description: "Ping".to_string(),
            input_schema: json!({"type": "object", "properties": {}}),
        };
        let manager = McpManager::for_mock_servers(
            vec![status],
            vec![tool],
            Arc::new(|public_tool, _, _| {
                Box::pin(async move {
                    Ok(McpCallOutput {
                        server: "demo".to_string(),
                        public_tool,
                        is_error: false,
                        text: "ok".to_string(),
                    })
                })
            }),
        );
        let invalid = manager
            .call_tool(&name, json!("bad"), &CancellationToken::new())
            .await;
        assert!(matches!(
            invalid,
            Err(McpCallError::InvalidArguments { .. })
        ));
    }
}
