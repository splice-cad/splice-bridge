use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Incoming message from any WebSocket client (browser tab or MCP agent).
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IncomingMessage {
    /// Browser tab registering with a namespace.
    Register {
        namespace: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        secret: Option<String>,
    },
    /// MCP agent registering as a command source.
    RegisterAgent {
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        secret: Option<String>,
    },
    /// Single command from agent → browser.
    Command {
        id: String,
        #[serde(default)]
        namespace: Option<String>,
        command: String,
        #[serde(default)]
        params: Value,
    },
    /// Batch of commands from agent → browser.
    CommandBatch {
        id: String,
        #[serde(default)]
        namespace: Option<String>,
        commands: Vec<BatchCommand>,
        #[serde(default)]
        description: Option<String>,
    },
    /// State query from agent → browser.
    Query {
        id: String,
        #[serde(default)]
        namespace: Option<String>,
        query: String,
        #[serde(default)]
        params: Value,
    },
    /// Result from browser → agent (response to command/query).
    Result {
        id: String,
        #[serde(flatten)]
        payload: Value,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchCommand {
    pub command: String,
    #[serde(default)]
    pub params: Value,
}

/// Outgoing message forwarded to a browser tab.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BrowserMessage {
    Command {
        id: String,
        command: String,
        params: Value,
    },
    CommandBatch {
        id: String,
        commands: Vec<BatchCommand>,
        #[serde(skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
    Query {
        id: String,
        query: String,
        params: Value,
    },
}

/// Outgoing message forwarded back to an MCP agent.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentMessage {
    Result {
        id: String,
        #[serde(flatten)]
        payload: Value,
    },
    Error {
        id: String,
        error: String,
    },
    /// Acknowledgement of registration.
    Registered {
        #[serde(skip_serializing_if = "Option::is_none")]
        namespaces: Option<Vec<String>>,
    },
}

/// Response to `is_bridge_connected`-style queries.
#[derive(Debug, Serialize)]
pub struct BridgeStatus {
    pub connected: bool,
    pub browsers: Vec<BrowserInfo>,
    pub agents: Vec<AgentInfo>,
}

#[derive(Debug, Serialize)]
pub struct BrowserInfo {
    pub namespace: String,
    pub label: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AgentInfo {
    pub id: String,
    pub label: Option<String>,
}
