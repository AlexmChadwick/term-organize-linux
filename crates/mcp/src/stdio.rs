// SPDX-License-Identifier: AGPL-3.0-only
//! Keep the SDK's typed requests and dispatcher, but answer malformed lines
//! with JSON-RPC errors before rmcp can drop the line or lose its request ID.

use rmcp::model::{ClientJsonRpcMessage, ClientRequest, RequestId, ServerJsonRpcMessage};
use rmcp::transport::{
    async_rw::DEFAULT_MAX_LINE_LENGTH, stdio_pipes, StdioReader, StdioWriter, Transport,
};
use rmcp::RoleServer;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::future::Future;
use std::io;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, Mutex};

type Output = Arc<Mutex<StdioWriter>>;

pub struct Stdio {
    incoming: mpsc::Receiver<ClientJsonRpcMessage>,
    output: Output,
}

impl Stdio {
    pub fn new() -> Self {
        let (input, output) = stdio_pipes();
        let output = Arc::new(Mutex::new(output));
        let (tx, incoming) = mpsc::channel(1);
        // rmcp can cancel receive() while sending another reply. Keep partial
        // lines and protocol error writes in a separate, bounded reader task.
        let writer = output.clone();
        tokio::spawn(async move {
            if let Err(error) = read_lines(input, tx, writer).await {
                eprintln!("term-organize-mcp: stdio error ({})", error.kind());
            }
        });
        Self { incoming, output }
    }
}

impl Transport<RoleServer> for Stdio {
    type Error = io::Error;

    fn send(
        &mut self,
        message: ServerJsonRpcMessage,
    ) -> impl Future<Output = io::Result<()>> + Send + 'static {
        write_line(self.output.clone(), message)
    }

    async fn receive(&mut self) -> Option<ClientJsonRpcMessage> {
        self.incoming.recv().await
    }

    async fn close(&mut self) -> io::Result<()> {
        self.incoming.close();
        self.output.lock().await.flush().await
    }
}

async fn write_line(output: Output, message: impl Serialize) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(&message)?;
    bytes.push(b'\n');
    let mut writer = output.lock().await;
    writer.write_all(&bytes).await?;
    writer.flush().await
}

async fn read_lines(
    input: StdioReader,
    tx: mpsc::Sender<ClientJsonRpcMessage>,
    output: Output,
) -> io::Result<()> {
    let mut reader = BufReader::new(input);
    let mut line = Vec::new();
    let mut initialized = false;
    let mut discarding = false;
    loop {
        line.clear();
        let count = (&mut reader)
            .take(DEFAULT_MAX_LINE_LENGTH as u64)
            .read_until(b'\n', &mut line)
            .await?;
        if !line.ends_with(b"\n") {
            if count < DEFAULT_MAX_LINE_LENGTH {
                // EOF without a delimiter does not commit a partial request.
                return Ok(());
            }
            discarding = true;
            continue;
        }
        if discarding {
            discarding = false;
            write_line(
                output.clone(),
                rpc_error(&Value::Null, -32600, "Request too large"),
            )
            .await?;
            continue;
        }
        let bytes = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&line);
        if bytes.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match decode(bytes, &mut initialized) {
            Ok(Some(message)) => {
                if tx.send(message).await.is_err() {
                    return Ok(());
                }
            }
            Ok(None) => {}
            Err(error) => write_line(output.clone(), error).await?,
        }
    }
}

fn rpc_error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code,"message":message}})
}

fn decode(bytes: &[u8], initialized: &mut bool) -> Result<Option<ClientJsonRpcMessage>, Value> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| rpc_error(&Value::Null, -32700, "Parse error"))?;
    // This server makes no requests of the client. Never answer a reply,
    // including a parse error with a null ID.
    let reply = value.get("result").is_some() || value.get("error").is_some();
    if reply && value.get("method").is_none() {
        return Ok(None);
    }
    let id = &value["id"];
    if value.get("id").is_some() && RequestId::deserialize(id).is_err() {
        return Err(rpc_error(&Value::Null, -32600, "Invalid request"));
    }
    let invalid = || rpc_error(id, -32600, "Invalid request");
    if value["jsonrpc"] != "2.0" || reply {
        return Err(invalid());
    }
    let method = value["method"].as_str().ok_or_else(invalid)?;
    if value.get("id").is_none() {
        return Ok(serde_json::from_slice(bytes).ok().filter(|_| *initialized));
    }
    if (method == "initialize" && *initialized)
        || (!*initialized && !matches!(method, "initialize" | "ping"))
    {
        return Err(invalid());
    }
    let bad_params = || rpc_error(id, -32602, "Invalid params");
    if let Some(params) = value.get("params") {
        if !params.is_object()
            || (method == "tools/call" && params.get("arguments").is_some_and(|v| !v.is_object()))
            || (method == "tools/list" && params.get("cursor").is_some_and(|v| !v.is_string()))
        {
            return Err(bad_params());
        }
    }
    let message = serde_json::from_slice(bytes).map_err(|_| bad_params())?;
    let ClientJsonRpcMessage::Request(request) = &message else {
        return Err(invalid());
    };
    // The SDK's catch-all also matches known methods with invalid parameters.
    if let ClientRequest::CustomRequest(_) = request.request {
        return Err(match method {
            "initialize" | "tools/call" | "tools/list" | "ping" => bad_params(),
            _ => rpc_error(id, -32601, "Method not found"),
        });
    }
    if method == "initialize" {
        *initialized = true;
    }
    Ok(Some(message))
}
