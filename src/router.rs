use std::collections::HashMap;
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::net::TcpStream;
use tokio::sync::{Mutex, RwLock};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use tracing::{debug, error, info, warn};
use uuid::Uuid;

use crate::protocol::{
    AgentInfo, AgentMessage, BridgeStatus, BrowserInfo, BrowserMessage, IncomingMessage,
};

type WsSender = futures_util::stream::SplitSink<WebSocketStream<TcpStream>, Message>;

struct BrowserClient {
    namespace: String,
    label: Option<String>,
    sender: Arc<Mutex<WsSender>>,
}

struct AgentClient {
    label: Option<String>,
    sender: Arc<Mutex<WsSender>>,
}

/// Tracks which agent sent a command so we can route the result back.
struct PendingRequest {
    agent_id: Uuid,
}

pub struct Router {
    /// namespace → browser client
    browsers: RwLock<HashMap<String, BrowserClient>>,
    /// connection_id → agent client
    agents: RwLock<HashMap<Uuid, AgentClient>>,
    /// correlation_id → pending request info
    pending: RwLock<HashMap<String, PendingRequest>>,
    /// Most recently connected browser namespace (default target).
    default_namespace: RwLock<Option<String>>,
    /// Optional shared secret for authentication.
    secret: Option<String>,
}

impl Router {
    pub fn new(secret: Option<String>) -> Self {
        Self {
            browsers: RwLock::new(HashMap::new()),
            agents: RwLock::new(HashMap::new()),
            pending: RwLock::new(HashMap::new()),
            default_namespace: RwLock::new(None),
            secret,
        }
    }

    pub async fn handle_connection(self: &Arc<Self>, stream: TcpStream, addr: std::net::SocketAddr) {
        let ws_stream = match tokio_tungstenite::accept_async(stream).await {
            Ok(ws) => ws,
            Err(e) => {
                error!("WebSocket handshake failed for {addr}: {e}");
                return;
            }
        };

        info!("New WebSocket connection from {addr}");
        let (sender, mut receiver) = ws_stream.split();
        let sender = Arc::new(Mutex::new(sender));

        // Connection is unidentified until first message (register or register_agent).
        let mut conn_type: Option<ConnType> = None;

        while let Some(msg) = receiver.next().await {
            let msg = match msg {
                Ok(Message::Text(text)) => text,
                Ok(Message::Close(_)) => break,
                Ok(Message::Ping(_)) => continue,
                Ok(_) => continue,
                Err(e) => {
                    debug!("WebSocket error from {addr}: {e}");
                    break;
                }
            };

            let parsed: IncomingMessage = match serde_json::from_str(&msg) {
                Ok(m) => m,
                Err(e) => {
                    warn!("Invalid message from {addr}: {e}");
                    continue;
                }
            };

            match parsed {
                IncomingMessage::Register { namespace, label, secret } => {
                    if !self.check_secret(secret.as_deref()) {
                        warn!("Invalid secret from browser at {addr}");
                        let _ = Self::send(&sender, &AgentMessage::Error {
                            id: String::new(),
                            error: "Invalid secret".into(),
                        }).await;
                        break;
                    }

                    info!("Browser registered: namespace={namespace}, label={label:?}, addr={addr}");
                    conn_type = Some(ConnType::Browser(namespace.clone()));

                    let mut browsers = self.browsers.write().await;
                    browsers.insert(namespace.clone(), BrowserClient {
                        namespace: namespace.clone(),
                        label,
                        sender: Arc::clone(&sender),
                    });
                    *self.default_namespace.write().await = Some(namespace);
                }

                IncomingMessage::RegisterAgent { label, secret } => {
                    if !self.check_secret(secret.as_deref()) {
                        warn!("Invalid secret from agent at {addr}");
                        let _ = Self::send(&sender, &AgentMessage::Error {
                            id: String::new(),
                            error: "Invalid secret".into(),
                        }).await;
                        break;
                    }

                    let agent_id = Uuid::new_v4();
                    info!("Agent registered: id={agent_id}, label={label:?}, addr={addr}");
                    conn_type = Some(ConnType::Agent(agent_id));

                    self.agents.write().await.insert(agent_id, AgentClient {
                        label,
                        sender: Arc::clone(&sender),
                    });

                    // Send back current browser namespaces.
                    let browsers = self.browsers.read().await;
                    let namespaces: Vec<String> = browsers.keys().cloned().collect();
                    let _ = Self::send(&sender, &AgentMessage::Registered {
                        namespaces: Some(namespaces),
                    }).await;
                }

                IncomingMessage::Command { id, namespace, command, params } => {
                    if let Some(ConnType::Agent(agent_id)) = &conn_type {
                        self.route_to_browser(&id, *agent_id, namespace, |_ns| {
                            BrowserMessage::Command { id: id.clone(), command: command.clone(), params: params.clone() }
                        }, &sender).await;
                    } else {
                        warn!("Command from non-agent connection {addr}");
                    }
                }

                IncomingMessage::CommandBatch { id, namespace, commands, description } => {
                    if let Some(ConnType::Agent(agent_id)) = &conn_type {
                        self.route_to_browser(&id, *agent_id, namespace, |_ns| {
                            BrowserMessage::CommandBatch { id: id.clone(), commands: commands.clone(), description: description.clone() }
                        }, &sender).await;
                    } else {
                        warn!("CommandBatch from non-agent connection {addr}");
                    }
                }

                IncomingMessage::Query { id, namespace, query, params } => {
                    if let Some(ConnType::Agent(agent_id)) = &conn_type {
                        self.route_to_browser(&id, *agent_id, namespace, |_ns| {
                            BrowserMessage::Query { id: id.clone(), query: query.clone(), params: params.clone() }
                        }, &sender).await;
                    } else {
                        warn!("Query from non-agent connection {addr}");
                    }
                }

                IncomingMessage::Result { id, payload } => {
                    // Result from browser → route back to the originating agent.
                    self.route_result_to_agent(&id, payload).await;
                }
            }
        }

        // Clean up on disconnect.
        match conn_type {
            Some(ConnType::Browser(namespace)) => {
                info!("Browser disconnected: namespace={namespace}, addr={addr}");
                self.browsers.write().await.remove(&namespace);
                let mut default = self.default_namespace.write().await;
                if default.as_deref() == Some(&namespace) {
                    let browsers = self.browsers.read().await;
                    *default = browsers.keys().next().cloned();
                }
            }
            Some(ConnType::Agent(agent_id)) => {
                info!("Agent disconnected: id={agent_id}, addr={addr}");
                self.agents.write().await.remove(&agent_id);
                // Clean up any pending requests from this agent.
                self.pending.write().await.retain(|_, p| p.agent_id != agent_id);
            }
            None => {
                debug!("Unidentified connection disconnected: {addr}");
            }
        }
    }

    /// Route a command/query from an agent to the target browser tab.
    async fn route_to_browser<F>(
        &self,
        id: &str,
        agent_id: Uuid,
        namespace: Option<String>,
        make_msg: F,
        agent_sender: &Arc<Mutex<WsSender>>,
    ) where
        F: FnOnce(&str) -> BrowserMessage,
    {
        let target_ns = match namespace {
            Some(ns) => ns,
            None => match self.default_namespace.read().await.clone() {
                Some(ns) => ns,
                None => {
                    let _ = Self::send(agent_sender, &AgentMessage::Error {
                        id: id.to_string(),
                        error: "No browser tabs connected".into(),
                    }).await;
                    return;
                }
            },
        };

        let browsers = self.browsers.read().await;
        let browser = match browsers.get(&target_ns) {
            Some(b) => b,
            None => {
                let _ = Self::send(agent_sender, &AgentMessage::Error {
                    id: id.to_string(),
                    error: format!("No browser tab registered for namespace: {target_ns}"),
                }).await;
                return;
            }
        };

        let msg = make_msg(&target_ns);
        debug!("Routing message {id} to browser namespace={target_ns}");

        // Store pending so we can route the result back.
        self.pending.write().await.insert(id.to_string(), PendingRequest { agent_id });

        if let Err(e) = Self::send(&browser.sender, &msg).await {
            error!("Failed to send to browser {target_ns}: {e}");
            self.pending.write().await.remove(id);
            let _ = Self::send(agent_sender, &AgentMessage::Error {
                id: id.to_string(),
                error: format!("Failed to send to browser: {e}"),
            }).await;
        }
    }

    /// Route a result from a browser back to the originating agent.
    async fn route_result_to_agent(&self, id: &str, payload: Value) {
        let pending = self.pending.write().await.remove(id);
        let Some(req) = pending else {
            warn!("Result for unknown correlation id: {id}");
            return;
        };

        let agents = self.agents.read().await;
        let Some(agent) = agents.get(&req.agent_id) else {
            warn!("Result for disconnected agent: {}", req.agent_id);
            return;
        };

        debug!("Routing result {id} back to agent {}", req.agent_id);
        let msg = AgentMessage::Result {
            id: id.to_string(),
            payload,
        };
        if let Err(e) = Self::send(&agent.sender, &msg).await {
            error!("Failed to send result to agent {}: {e}", req.agent_id);
        }
    }

    fn check_secret(&self, provided: Option<&str>) -> bool {
        match &self.secret {
            None => true,
            Some(expected) => provided == Some(expected.as_str()),
        }
    }

    pub async fn status(&self) -> BridgeStatus {
        let browsers = self.browsers.read().await;
        let agents = self.agents.read().await;

        BridgeStatus {
            connected: !browsers.is_empty(),
            browsers: browsers.values().map(|b| BrowserInfo {
                namespace: b.namespace.clone(),
                label: b.label.clone(),
            }).collect(),
            agents: agents.iter().map(|(id, a)| AgentInfo {
                id: id.to_string(),
                label: a.label.clone(),
            }).collect(),
        }
    }

    async fn send<T: serde::Serialize>(sender: &Arc<Mutex<WsSender>>, msg: &T) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let text = serde_json::to_string(msg)?;
        sender.lock().await.send(Message::Text(text.into())).await?;
        Ok(())
    }
}

enum ConnType {
    Browser(String),
    Agent(Uuid),
}
