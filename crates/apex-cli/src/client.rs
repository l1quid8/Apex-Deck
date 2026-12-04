//! One bounded, concurrent protocol session. No mutations are retried here.
use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use tokio::io::{AsyncRead, AsyncWrite};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Cursor {
    pub boot_id: String,
    pub seq: u64,
}
pub type ClientError = String;
type Reply = oneshot::Sender<Result<Value, ClientError>>;
struct Request {
    id: u64,
    frame: Value,
    reply: Reply,
}
struct Inner {
    output: mpsc::Sender<Request>,
    next: AtomicU64,
    task: tokio::task::AbortHandle,
    max_frame: usize,
    ssh: bool,
}
impl Drop for Inner {
    fn drop(&mut self) {
        self.task.abort();
    }
}
#[derive(Clone)]
pub struct Client(Arc<Inner>);

impl Client {
    pub async fn connect(
        data: &Path,
        since: Option<Cursor>,
    ) -> Result<(Self, mpsc::Receiver<Value>, Value), ClientError> {
        let endpoint = apex_daemon::ipc::endpoint(data).map_err(|e| e.to_string())?;
        let stream = tokio::time::timeout(
            Duration::from_secs(10),
            apex_daemon::ipc::connect(&endpoint),
        )
        .await
        .map_err(|_| "Daemon connection timed out".to_string())?
        .map_err(|e| {
            format!(
                "Cannot connect to backend {}: {e}.",
                endpoint.display()
            )
        })?;
        let (r, w) = apex_daemon::ipc::split(stream);
        Self::session(r, w, since, None, Duration::from_secs(10), None).await
    }

    pub(crate) async fn connect_ssh(
        alias: &str,
        command: &str,
        interactive: bool,
        since: Option<Cursor>,
        expected_host: Option<&str>,
    ) -> Result<(Self, mpsc::Receiver<Value>, Value), ClientError> {
        let (process, r, w) = crate::ssh::Process::open(alias, command, interactive, false)?;
        let deadline = if interactive { Duration::from_secs(180) } else { Duration::from_secs(25) };
        Self::session(r, w, since, Some(process), deadline, expected_host).await
    }

    pub(crate) fn is_ssh(&self) -> bool {
        self.0.ssh
    }

    async fn session<R, W>(
        r: R,
        w: W,
        since: Option<Cursor>,
        mut process: Option<crate::ssh::Process>,
        deadline: Duration,
        expected_host: Option<&str>,
    ) -> Result<(Self, mpsc::Receiver<Value>, Value), ClientError>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (mut input, mut output) = apex_daemon::protocol::lines(r, w);
        let handshake = async {
            output
                .send(json!({"id":0,"cmd":"hello","args":{"protocol":1,"since":since}}).to_string())
                .await
                .map_err(|e| e.to_string())?;
            let line = input.next().await.ok_or("Daemon closed before hello")?.map_err(|e| e.to_string())?;
            serde_json::from_str::<Value>(&line).map_err(|e| e.to_string())
        };
        let frame = match tokio::time::timeout(deadline, handshake).await {
            Ok(Ok(frame)) => frame,
            failure => {
                let error = failure.unwrap_or_else(|_| Err("Daemon hello timed out".into())).unwrap_err();
                return Err(match process.as_mut() {
                    Some(process) => process.explain(error).await,
                    None => error,
                });
            }
        };
        let hello = frame
            .get("ok")
            .filter(|v| {
                frame["id"] == 0
                    && frame.get("err").is_none()
                    && v["protocol"] == 1
                    && v["boot_id"].as_str().is_some_and(|s| !s.is_empty())
                    && v["host_id"].as_str().is_some_and(|s| !s.is_empty())
                    && v["last_seq"].is_u64()
                    && v["resumed"].is_boolean()
                    && v["capabilities"]
                        .as_array()
                        .is_some_and(|a| a.iter().all(Value::is_string))
                    && v["max_frame_bytes"]
                        .as_u64()
                        .is_some_and(|n| n > 0 && n <= apex_daemon::protocol::MAX_FRAME as u64)
            })
            .cloned()
            .ok_or_else(|| {
                format!(
                    "Daemon refused protocol 1 or sent an invalid hello: {}",
                    frame.get("err").unwrap_or(&frame)
                )
            })?;
        if expected_host.is_some_and(|expected| hello["host_id"].as_str() != Some(expected)) {
            return Err("Reached a different Apex store. Restore the original store to reconnect.".into());
        }
        if hello["resumed"] == true
            && !since.as_ref().is_some_and(|cursor| {
                hello["boot_id"].as_str() == Some(cursor.boot_id.as_str())
                    && hello["last_seq"].as_u64().is_some_and(|last| last >= cursor.seq)
            })
        {
            return Err("Daemon returned an invalid resume cursor.".into());
        }
        let max_frame = hello["max_frame_bytes"].as_u64().unwrap() as usize;
        let (tx, mut requests) = mpsc::channel::<Request>(128);
        let (events, rx) = mpsc::channel(2048);
        let ssh = process.is_some();
        let task = tokio::spawn(async move {
            let _process = process;
            let mut pending: HashMap<u64, Reply> = HashMap::new();
            let failure = loop {
                tokio::select! {
                    _=events.closed()=>break "Client closed".to_string(),
                    request=requests.recv()=> {
                        let Some(request)=request else {break "Client closed".to_string()};
                        if pending.len()>=128 {let _=request.reply.send(Err("Too many pending requests".into()));continue;}
                        pending.insert(request.id,request.reply);
                        if let Err(e)=output.send(request.frame.to_string()).await {break e.to_string();}
                    },
                    line=input.next()=> {
                        let line=match line {Some(Ok(v))=>v,Some(Err(e))=>break e.to_string(),None=>break "Daemon disconnected; outcome unknown; refresh before retrying".to_string()};
                        if line.len()>max_frame { break "Daemon response exceeds negotiated frame limit".into(); }
                        let frame:Value=match serde_json::from_str(&line) {Ok(v)=>v,Err(e)=>break format!("Malformed daemon frame: {e}")};
                        if let Some(id)=frame["id"].as_u64() {
                            let Some(reply)=pending.remove(&id) else {break "Unexpected daemon reply ID".into()};
                            let result=if let Some(err)=frame.get("err") {Err(err.as_str().unwrap_or("Daemon refused").to_string())}
                                else if let Some(ok)=frame.get("ok") {Ok(ok.clone())} else {Err("Malformed daemon reply".into())};
                            let _=reply.send(result);
                        } else if frame["seq"].is_u64() && frame["event"].is_string() {
                            // A slow renderer reconnects and snapshots rather than silently losing events.
                            if events.try_send(frame).is_err(){break "Event buffer overflow; reload required".into();}
                        } else {break "Malformed daemon event".into();}
                    }
                }
            };
            for (_, reply) in pending {
                let _ = reply.send(Err(failure.clone()));
            }
            while let Ok(request) = requests.try_recv() {
                let _ = request.reply.send(Err(failure.clone()));
            }
        });
        Ok((
            Self(Arc::new(Inner {
                output: tx,
                next: AtomicU64::new(1),
                task: task.abort_handle(),
                max_frame,
                ssh,
            })),
            rx,
            hello,
        ))
    }
    pub async fn request(&self, cmd: &str, args: Value) -> Result<Value, ClientError> {
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        let frame = json!({"id":id,"cmd":cmd,"args":args});
        if frame.to_string().len() > self.0.max_frame {
            return Err("Request exceeds daemon frame limit".into());
        }
        let (reply, rx) = oneshot::channel();
        self.0
            .output
            .send(Request { id, frame, reply })
            .await
            .map_err(|_| "Daemon disconnected; refresh before retrying")?;
        rx.await.map_err(|_| {
            "Daemon disconnected; outcome unknown; refresh before retrying".to_string()
        })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello(host: &str, boot: &str, last: u64, resumed: bool) -> Value {
        json!({"id":0,"ok":{
            "protocol":1, "host_id":host, "boot_id":boot, "last_seq":last,
            "resumed":resumed, "capabilities":[],
            "max_frame_bytes":apex_daemon::protocol::MAX_FRAME
        }})
    }

    #[tokio::test]
    async fn reconnect_resumes_events_without_resending_an_unacknowledged_prompt() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let (r, w) = tokio::io::split(client_io);
        let server = tokio::spawn(async move {
            let (r, w) = tokio::io::split(server_io);
            let (mut input, mut output) = apex_daemon::protocol::lines(r, w);
            let request: Value =
                serde_json::from_str(&input.next().await.unwrap().unwrap()).unwrap();
            assert!(request["args"]["since"].is_null());
            output.send(hello("host", "boot", 4, false).to_string()).await.unwrap();
            let request: Value =
                serde_json::from_str(&input.next().await.unwrap().unwrap()).unwrap();
            assert_eq!(request["cmd"], "room_post");
        });
        let deadline = Duration::from_secs(2);
        let (client, mut events, _) =
            Client::session(r, w, None, None, deadline, Some("host")).await.unwrap();
        let result = client.request("room_post", json!({"id":"thread","text":"prompt"})).await;
        assert!(result.unwrap_err().contains("outcome unknown"));
        assert!(events.recv().await.is_none());
        server.await.unwrap();

        let cursor = Cursor { boot_id: "boot".into(), seq: 4 };
        let (client_io, server_io) = tokio::io::duplex(8192);
        let (r, w) = tokio::io::split(client_io);
        let server = tokio::spawn(async move {
            let (r, w) = tokio::io::split(server_io);
            let (mut input, mut output) = apex_daemon::protocol::lines(r, w);
            let request: Value =
                serde_json::from_str(&input.next().await.unwrap().unwrap()).unwrap();
            assert_eq!(request["args"]["since"], json!({"boot_id":"boot","seq":4}));
            output.send(hello("host", "boot", 5, true).to_string()).await.unwrap();
            output.send(json!({"seq":5,"event":"room-event","payload":{"room":"thread"}}).to_string()).await.unwrap();
            let request: Value =
                serde_json::from_str(&input.next().await.unwrap().unwrap()).unwrap();
            assert_eq!(request["cmd"], "room_state");
            output.send(json!({"id":request["id"],"ok":{"id":"thread"}}).to_string()).await.unwrap();
        });
        let (client, mut events, _) =
            Client::session(r, w, Some(cursor), None, deadline, Some("host")).await.unwrap();
        assert_eq!(events.recv().await.unwrap()["seq"], 5);
        assert_eq!(client.request("room_state", json!({"id":"thread"})).await.unwrap()["id"], "thread");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn reconnect_rejects_a_different_store_or_inconsistent_resume() {
        for (frame, expected_error) in [
            (hello("other", "boot", 5, true), "different Apex store"),
            (hello("host", "other", 5, true), "invalid resume cursor"),
            (hello("host", "boot", 3, true), "invalid resume cursor"),
        ] {
            let (client_io, server_io) = tokio::io::duplex(8192);
            let (r, w) = tokio::io::split(client_io);
            let server = tokio::spawn(async move {
                let (r, w) = tokio::io::split(server_io);
                let (mut input, mut output) = apex_daemon::protocol::lines(r, w);
                input.next().await.unwrap().unwrap();
                output.send(frame.to_string()).await.unwrap();
            });
            let cursor = Cursor { boot_id: "boot".into(), seq: 4 };
            let result =
                Client::session(r, w, Some(cursor), None, Duration::from_secs(2), Some("host")).await;
            assert!(matches!(result, Err(error) if error.contains(expected_error)));
            server.await.unwrap();
        }
    }
}
