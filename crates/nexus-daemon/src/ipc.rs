//! Authenticated Unix Domain Socket JSON-RPC 2.0 (NDJSON) IPC server for
//! isolated sidecars (`whatsapp-go`, `browser-ts`).

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
#[cfg(unix)]
use std::sync::Arc;

#[cfg(unix)]
use nexus_protocol::{ApprovalDecision, lang};
use nexus_security::Secret;
#[cfg(unix)]
use serde::Deserialize;
#[cfg(unix)]
use serde_json::{Value, json};
#[cfg(unix)]
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;
#[cfg(unix)]
use tokio::sync::{Semaphore, mpsc};

use crate::state::DaemonState;

#[cfg(unix)]
const MAX_IPC_LINE_BYTES: usize = 1024 * 1024;
#[cfg(unix)]
const MAX_CONCURRENT_IPC_REQUESTS: usize = 16;

/// Generates a 256-bit random session token in memory (never written to disk).
pub fn generate_ipc_token() -> Secret {
    let a = uuid::Uuid::new_v4().simple().to_string();
    let b = uuid::Uuid::new_v4().simple().to_string();
    Secret::new(format!("{a}{b}"))
}

fn is_valid_persisted_token(s: &str) -> bool {
    (32..=256).contains(&s.len()) && s.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// Loads a persistent dashboard bearer token from `path` (mode `0600`), or
/// generates and atomically writes a new 256-bit token if missing, insecure,
/// or malformed. Uses `O_NOFOLLOW` + fd-level `fstat`/read to prevent symlink
/// TOCTOU races, rotates tokens that were readable by group/others, and uses
/// exclusive creation on initial boot so concurrent startups adopt the same token.
pub fn load_or_create_dashboard_token(path: &Path) -> anyhow::Result<Secret> {
    use std::io::Read;

    if let Some(parent) = path.parent()
        && !parent.exists()
    {
        std::fs::create_dir_all(parent)?;
    }

    // Serialize concurrent daemon boots/rotations via an advisory lock file.
    #[cfg(unix)]
    let _lock_guard = {
        use std::os::unix::fs::OpenOptionsExt;
        use std::os::unix::io::AsRawFd;
        let lock_path = path.with_file_name(".daemon-token.lock");
        let lock_file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&lock_path)?;
        // SAFETY: `lock_file` owns a valid open fd for the lifetime of `_lock_guard`.
        let rc = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        lock_file
    };

    for attempt in 0..2 {
        let open_res = {
            let mut opts = std::fs::OpenOptions::new();
            opts.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            // The file sits in the user's profile, whose ACL is already per user,
            // so there are no mode bits to check on Windows.
            #[cfg(windows)]
            let opened = nexus_protocol::os::open_nofollow(&mut opts, path);
            #[cfg(not(windows))]
            let opened = opts.open(path);
            opened
        };

        match open_res {
            Ok(file) => {
                let meta = file.metadata()?;
                if !meta.file_type().is_file() {
                    anyhow::bail!(
                        "dashboard token path is not a regular file: {}",
                        path.display()
                    );
                }
                #[cfg(unix)]
                {
                    let mode = meta.permissions().mode() & 0o777;
                    if (mode & 0o077) != 0 {
                        tracing::warn!(
                            path = %path.display(),
                            mode = format!("{mode:04o}"),
                            "dashboard token file had group/world permissions; rotating token"
                        );
                        let rotated = generate_ipc_token();
                        write_private_token_replace(path, rotated.expose())?;
                        return Ok(rotated);
                    }
                    if mode != 0o600 {
                        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
                    }
                }

                if meta.len() <= 4096 {
                    let mut buf = Vec::new();
                    file.take(4097).read_to_end(&mut buf)?;
                    if buf.len() <= 4096
                        && let Ok(raw) = std::str::from_utf8(&buf)
                    {
                        let trimmed = raw.trim();
                        if is_valid_persisted_token(trimmed) {
                            return Ok(Secret::new(trimmed.to_owned()));
                        }
                    }
                }
                tracing::warn!(
                    path = %path.display(),
                    "existing dashboard token file is empty, oversized, invalid UTF-8, or malformed; rotating"
                );
                let rotated = generate_ipc_token();
                write_private_token_replace(path, rotated.expose())?;
                return Ok(rotated);
            }
            #[cfg(unix)]
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                anyhow::bail!(
                    "refusing to read dashboard token from symlink: {}",
                    path.display()
                );
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let token = generate_ipc_token();
                match write_private_token_exclusive(path, token.expose()) {
                    Ok(()) => return Ok(token),
                    Err(e)
                        if attempt == 0
                            && e.downcast_ref::<std::io::Error>().is_some_and(|io| {
                                io.kind() == std::io::ErrorKind::AlreadyExists
                            }) =>
                    {
                        // Concurrent startup created the token first; re-read it.
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e.into()),
        }
    }

    anyhow::bail!(
        "failed to load or create dashboard token at {} after concurrent retry",
        path.display()
    )
}

fn create_private_temp_token(parent: &Path, token: &str) -> anyhow::Result<std::path::PathBuf> {
    use std::io::Write;
    let tmp_name = format!(".daemon-token.tmp.{}", uuid::Uuid::new_v4().simple());
    let tmp_path = parent.join(tmp_name);

    let write_res: anyhow::Result<()> = (|| {
        #[cfg(unix)]
        let mut f = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&tmp_path)?
        };
        #[cfg(not(unix))]
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp_path)?;

        f.write_all(token.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(tmp_path)
}

/// Atomically publishes a newly created token ONLY if `path` does not exist yet.
fn write_private_token_exclusive(path: &Path, token: &str) -> anyhow::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp_path = create_private_temp_token(parent, token)?;
    let link_res = std::fs::hard_link(&tmp_path, path);
    let _ = std::fs::remove_file(&tmp_path);
    link_res.map_err(Into::into)
}

/// Atomically replaces an existing malformed/insecure token file without following symlinks.
fn write_private_token_replace(path: &Path, token: &str) -> anyhow::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp_path = create_private_temp_token(parent, token)?;
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e.into());
    }
    Ok(())
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(unix)]
#[derive(Debug, Deserialize)]
struct RpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

/// Windows has no Unix sockets here, so the sidecars that need this channel
/// (WhatsApp, public browser) are unavailable. The HTTP API does not use it.
#[cfg(not(unix))]
pub async fn serve_ipc(
    _socket_path: &Path,
    _state: DaemonState,
    _shutdown: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    tracing::info!("local sidecar IPC is not available on Windows");
    Ok(())
}

/// Binds `socket_path` with `0600` permissions (parent dir `0700`) and serves
/// authenticated JSON-RPC 2.0 sidecar connections until `shutdown` fires.
#[cfg(unix)]
pub async fn serve_ipc(
    socket_path: &Path,
    state: DaemonState,
    mut shutdown: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    if let Some(parent) = socket_path.parent()
        && !parent.exists()
    {
        tokio::fs::create_dir_all(parent).await?;
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
    }
    if socket_path.exists() {
        let _ = tokio::fs::remove_file(socket_path).await;
    }
    let listener = UnixListener::bind(socket_path)?;
    std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o600))?;
    tracing::info!(socket = %socket_path.display(), "ipc unix socket ready (0600)");

    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                break;
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let st = state.clone();
                        tokio::spawn(async move {
                            if let Err(e) = handle_connection(stream, st).await {
                                tracing::debug!(error = %e, "ipc client disconnected");
                            }
                        });
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "ipc accept failed");
                    }
                }
            }
        }
    }

    let _ = tokio::fs::remove_file(socket_path).await;
    Ok(())
}

#[cfg(unix)]
async fn handle_connection(stream: UnixStream, state: DaemonState) -> anyhow::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line_buf = Vec::new();

    // Mandatory `ipc.hello` authentication handshake as the very first frame.
    let Some(first_line) = read_bounded_line(&mut reader, &mut line_buf).await? else {
        return Ok(());
    };
    let hello: RpcRequest = match serde_json::from_str(&first_line) {
        Ok(r) => r,
        Err(_) => {
            write_line(
                &mut write_half,
                &rpc_error(Value::Null, -32700, "invalid json"),
            )
            .await?;
            return Ok(());
        }
    };
    let provided = hello
        .params
        .get("token")
        .and_then(Value::as_str)
        .unwrap_or("");
    if hello.method != "ipc.hello"
        || !constant_time_eq(provided.as_bytes(), state.ipc_token.expose().as_bytes())
    {
        write_line(
            &mut write_half,
            &rpc_error(hello.id.unwrap_or(Value::Null), -32001, "unauthorized"),
        )
        .await?;
        return Ok(());
    }
    let client_name = hello
        .params
        .get("client")
        .and_then(Value::as_str)
        .unwrap_or("sidecar")
        .to_owned();
    tracing::info!(client = %client_name, "ipc sidecar authenticated");
    // Subscribed before the reply, so a language change right after it still arrives.
    let mut outbound_rx = state.outbound_tx.subscribe();
    write_line(
        &mut write_half,
        &rpc_ok(
            hello.id.unwrap_or(Value::Null),
            json!({ "ok": true, "client": client_name, "language": lang::current() }),
        ),
    )
    .await?;

    let (resp_tx, mut resp_rx) = mpsc::channel::<String>(64);
    let inflight = Arc::new(Semaphore::new(MAX_CONCURRENT_IPC_REQUESTS));

    // Dedicated FIFO queue for conversational WhatsApp prose turns so two rapid
    // messages on the same thread execute strictly in arrival order (preserving
    // conversation history), while 0-token slash commands, pings, approvals and
    // outbound push notifications stay completely non-blocking.
    let (chat_tx, mut chat_rx) = mpsc::channel::<(RpcRequest, tokio::sync::OwnedSemaphorePermit)>(
        MAX_CONCURRENT_IPC_REQUESTS,
    );
    let mut chat_tx = Some(chat_tx);
    let chat_state = state.clone();
    let chat_resp_tx = resp_tx.clone();
    // Turns queued or running in the FIFO. While the only one has started, new prose
    // messages skip the queue so the handler can steer them into it and ack at once.
    // A message that comes before that, or behind a waiting one, keeps its place.
    let chat_pending = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let chat_pending_worker = Arc::clone(&chat_pending);
    let chat_started = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let chat_started_worker = Arc::clone(&chat_started);
    tokio::spawn(async move {
        while let Some((req, _permit)) = chat_rx.recv().await {
            let id = req.id.clone();
            let st = chat_state.clone();
            let started = Arc::clone(&chat_started_worker);
            // In its own task, so a turn that panics does not stop the queue.
            let turn = tokio::spawn(
                crate::agent::TURN_STARTED
                    .scope(started, async move { dispatch_rpc(&st, req).await }),
            );
            let out = turn.await.unwrap_or_else(|e| {
                tracing::error!(error = %e, "chat turn stopped unexpectedly");
                id.map(|id| rpc_error(id, -32000, "the turn stopped unexpectedly"))
            });
            chat_started_worker.store(false, std::sync::atomic::Ordering::SeqCst);
            if let Some(out) = out {
                let _ = chat_resp_tx.send(out).await;
            }
            chat_pending_worker.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    // Keep one sender copy for fast-path spawned tasks; drop both our local
    // `resp_tx` and `chat_tx` on reader EOF so `resp_rx` drains every pending
    // reply (supporting half-closed clients) and never aborts in-flight ledger writes.
    let mut fast_resp_tx = Some(resp_tx);
    let mut reader_eof = false;

    loop {
        tokio::select! {
            maybe_line = read_bounded_line(&mut reader, &mut line_buf), if !reader_eof => {
                let Some(line) = maybe_line? else {
                    reader_eof = true;
                    chat_tx.take();
                    fast_resp_tx.take();
                    continue;
                };
                if line.trim().is_empty() {
                    continue;
                }
                let req: RpcRequest = match serde_json::from_str(&line) {
                    Ok(r) => r,
                    Err(_) => {
                        write_line(&mut write_half, &rpc_error(Value::Null, -32700, "invalid json")).await?;
                        continue;
                    }
                };
                match Arc::clone(&inflight).try_acquire_owned() {
                    Ok(permit) => {
                        let joins_turn = chat_pending.load(std::sync::atomic::Ordering::SeqCst) == 1
                            && chat_started.load(std::sync::atomic::Ordering::SeqCst);
                        if is_serialized_whatsapp_chat(&req) && !joins_turn {
                            if let Some(ref tx) = chat_tx {
                                chat_pending.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                if tx.try_send((req, permit)).is_err() {
                                    // Bounded by `inflight`, so `try_send` only fails if closed.
                                    break;
                                }
                            }
                        } else if let Some(ref tx) = fast_resp_tx {
                            let st = state.clone();
                            let tx = tx.clone();
                            tokio::spawn(async move {
                                let _permit = permit;
                                if let Some(out) = dispatch_rpc(&st, req).await {
                                    let _ = tx.send(out).await;
                                }
                            });
                        }
                    }
                    Err(_) => {
                        if let Some(id) = req.id {
                            write_line(
                                &mut write_half,
                                &rpc_error(id, -32002, "too many concurrent ipc requests"),
                            )
                            .await?;
                        }
                    }
                }
            }
            maybe_out = resp_rx.recv() => {
                match maybe_out {
                    Some(out) => {
                        write_line(&mut write_half, &out).await?;
                    }
                    None => break,
                }
            }
            notif = outbound_rx.recv(), if !reader_eof => {
                match notif {
                    Ok(json_line) => {
                        write_line(&mut write_half, &json_line).await?;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(lagged = n, client = %client_name, "ipc outbound notification lagged");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn is_serialized_whatsapp_chat(req: &RpcRequest) -> bool {
    if req.method != "whatsapp.incoming" {
        return false;
    }
    let text = req
        .params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    !text.is_empty() && !text.starts_with('/')
}

#[cfg(unix)]
async fn dispatch_rpc(state: &DaemonState, req: RpcRequest) -> Option<String> {
    let id = req.id.clone()?;
    match req.method.as_str() {
        "ipc.ping" => Some(rpc_ok(id, json!({ "pong": true }))),
        "whatsapp.incoming" => {
            let text = req.params.get("text").and_then(Value::as_str).unwrap_or("");
            let attachment_path = req.params.get("attachment_path").and_then(Value::as_str);
            let attachment_mime = req.params.get("attachment_mime").and_then(Value::as_str);
            let quoted_text = req.params.get("quoted_text").and_then(Value::as_str);
            let is_audio = req
                .params
                .get("is_audio")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match state
                .handle_whatsapp_incoming(
                    text,
                    attachment_path,
                    attachment_mime,
                    quoted_text,
                    is_audio,
                )
                .await
            {
                Ok(reply) => Some(rpc_ok(
                    id,
                    serde_json::to_value(reply).unwrap_or(Value::Null),
                )),
                Err(e) => Some(rpc_error(id, -32000, &e.to_string())),
            }
        }
        "approval.decide" => {
            let approval_id = req
                .params
                .get("approval_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            let decision_str = req
                .params
                .get("decision")
                .and_then(Value::as_str)
                .unwrap_or("");
            let via = req
                .params
                .get("via")
                .and_then(Value::as_str)
                .unwrap_or("whatsapp");
            let Ok(decision) = decision_str.parse::<ApprovalDecision>() else {
                return Some(rpc_error(id, -32602, "invalid decision"));
            };
            match crate::agent::decide_and_execute_approval(state, approval_id, decision, via).await
            {
                Ok((changed, msg)) => {
                    Some(rpc_ok(id, json!({ "updated": changed, "message": msg })))
                }
                Err(e) => Some(rpc_error(id, -32000, &e.to_string())),
            }
        }
        other => Some(rpc_error(id, -32601, &format!("unknown method `{other}`"))),
    }
}

/// Cancel-safe bounded line reader: accumulates partial bytes in caller-owned
/// `buf` so `tokio::select!` cancellation never drops a partial JSON-RPC frame.
#[cfg(unix)]
async fn read_bounded_line<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    buf: &mut Vec<u8>,
) -> anyhow::Result<Option<String>> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            let out = String::from_utf8_lossy(buf).into_owned();
            buf.clear();
            return Ok(Some(out));
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            if buf.len() + pos > MAX_IPC_LINE_BYTES {
                buf.clear();
                anyhow::bail!("ipc frame exceeded {MAX_IPC_LINE_BYTES} bytes");
            }
            buf.extend_from_slice(&available[..pos]);
            reader.consume(pos + 1);
            let out = String::from_utf8_lossy(buf).into_owned();
            buf.clear();
            return Ok(Some(out));
        }
        let len = available.len();
        if buf.len() + len > MAX_IPC_LINE_BYTES {
            buf.clear();
            anyhow::bail!("ipc frame exceeded {MAX_IPC_LINE_BYTES} bytes");
        }
        buf.extend_from_slice(available);
        reader.consume(len);
    }
}

#[cfg(unix)]
async fn write_line<W: AsyncWriteExt + Unpin>(writer: &mut W, line: &str) -> anyhow::Result<()> {
    writer.write_all(line.as_bytes()).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(unix)]
fn rpc_ok(id: Value, result: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
    .to_string()
}

#[cfg(unix)]
fn rpc_error(id: Value, code: i32, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
    .to_string()
}
