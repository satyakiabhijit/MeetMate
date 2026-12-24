use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::audio::{AudioChunk, AudioSource};
use crate::stt::{SttConfig, SttConnectionState, SttEvent, SttProvider};

/// Gemini Live WebSocket endpoint (v1beta BidiGenerateContent).
const GEMINI_LIVE_WS_BASE: &str =
    "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

/// Rotate proactively at 8m30s, well before the 10-minute continuous streaming limit.
const SESSION_ROTATE_AGE: Duration = Duration::from_secs(510);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(12);
const DRAIN_OLD_SESSION_TIMEOUT: Duration = Duration::from_secs(2);
const KEEPALIVE_PING_INTERVAL: Duration = Duration::from_secs(20);
const SPEECH_RMS_THRESHOLD: f32 = 0.008;
const MAX_BUFFERED_CHUNKS: usize = 50; // ~5s of 100 ms chunks

type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;
type WsSink = SplitSink<WsStream, Message>;
type WsRead = SplitStream<WsStream>;

pub struct GeminiLiveSttProvider;

/// Perform a one-shot WebSocket handshake + `setupComplete` check against Gemini Live API.
pub async fn test_connection(config: &SttConfig) -> Result<(String, u64), String> {
    if config.api_key.trim().is_empty() {
        return Err("Enter a Gemini API key first.".to_string());
    }
    let started = Instant::now();
    let res = connect_and_setup(AudioSource::Me, config, None, true).await;
    let session = match res {
        Ok(s) => s,
        Err((_, WsFailureKind::UnsupportedSetupField)) => {
            connect_and_setup(AudioSource::Me, config, None, false)
                .await
                .map_err(|(msg, _)| msg)?
        }
        Err((msg, WsFailureKind::AuthError)) => {
            return Err(format!("Invalid Gemini API key: {msg}"));
        }
        Err((msg, WsFailureKind::RateLimited)) => {
            return Err(format!("Gemini rate limit hit: {msg}"));
        }
        Err((msg, _)) => return Err(msg),
    };

    let ms = started.elapsed().as_millis() as u64;
    let mut sink = session.sink;
    let _ = sink.close().await;
    Ok((config.model.clone(), ms))
}

impl SttProvider for GeminiLiveSttProvider {
    fn name(&self) -> &'static str {
        "gemini-live"
    }

    fn spawn_stream(
        &self,
        source: AudioSource,
        config: SttConfig,
        audio_rx: mpsc::Receiver<AudioChunk>,
        event_tx: mpsc::Sender<SttEvent>,
        shutdown: Arc<AtomicBool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(run_source_loop(source, config, audio_rx, event_tx, shutdown))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum WsFailureKind {
    RateLimited,
    AuthError,
    UnsupportedSetupField,
    Transient,
}

#[derive(Debug, PartialEq, Eq)]
enum ParsedServerMessage {
    SetupComplete,
    Interim(String),
    Final(String),
    TurnComplete,
    GoAway { time_left: Option<String> },
    SessionResumption { handle: Option<String> },
    ServerError { message: String, kind: WsFailureKind },
    Ignore,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawServerEnvelope {
    setup_complete: Option<Value>,
    server_content: Option<RawServerContent>,
    go_away: Option<RawGoAway>,
    session_resumption_update: Option<RawSessionResumptionUpdate>,
    error: Option<RawErrorBody>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawServerContent {
    interim_input_transcription: Option<RawTranscription>,
    input_transcription: Option<RawTranscription>,
    turn_complete: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTranscription {
    text: Option<String>,
    finished: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawGoAway {
    time_left: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSessionResumptionUpdate {
    new_handle: Option<String>,
    resumable: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct RawErrorBody {
    code: Option<i64>,
    status: Option<String>,
    message: Option<String>,
}

fn build_setup_payload(
    config: &SttConfig,
    resumption_handle: Option<&str>,
    include_session_resumption: bool,
) -> String {
    let model = if config.model.starts_with("models/") {
        config.model.clone()
    } else {
        format!("models/{}", config.model)
    };

    let mut transcription_cfg = serde_json::Map::new();
    if let Some(lang) = config
        .language_code
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("auto"))
    {
        transcription_cfg.insert("languageCodes".to_string(), json!([lang]));
    }

    let mut setup = serde_json::Map::new();
    setup.insert("model".to_string(), json!(model));
    setup.insert(
        "generationConfig".to_string(),
        json!({ "responseModalities": ["TEXT"] }),
    );
    setup.insert(
        "inputAudioTranscription".to_string(),
        Value::Object(transcription_cfg),
    );

    if include_session_resumption {
        let mut sr = serde_json::Map::new();
        if let Some(handle) = resumption_handle {
            sr.insert("handle".to_string(), json!(handle));
        }
        setup.insert("sessionResumption".to_string(), Value::Object(sr));
    }

    json!({ "setup": Value::Object(setup) }).to_string()
}

fn encode_pcm_chunk_message(samples: &[i16]) -> String {
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for &sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let encoded = BASE64_STANDARD.encode(&bytes);
    json!({
        "realtimeInput": {
            "audio": {
                "mimeType": "audio/pcm;rate=16000",
                "data": encoded
            }
        }
    })
    .to_string()
}

fn classify_error_text(text: &str) -> WsFailureKind {
    let lower = text.to_ascii_lowercase();
    if lower.contains("429")
        || lower.contains("resource_exhausted")
        || lower.contains("rate limit")
        || lower.contains("quota")
        || lower.contains("too many")
        || lower.contains("concurrent")
    {
        WsFailureKind::RateLimited
    } else if lower.contains("401")
        || lower.contains("403")
        || lower.contains("api_key_invalid")
        || lower.contains("api key not valid")
        || lower.contains("permission_denied")
        || lower.contains("unauthenticated")
    {
        WsFailureKind::AuthError
    } else if lower.contains("sessionresumption")
        || (lower.contains("invalid") && lower.contains("unknown name"))
    {
        WsFailureKind::UnsupportedSetupField
    } else {
        WsFailureKind::Transient
    }
}

fn parse_server_message(raw: &str) -> Vec<ParsedServerMessage> {
    let Ok(env) = serde_json::from_str::<RawServerEnvelope>(raw) else {
        return vec![ParsedServerMessage::Ignore];
    };

    let mut events = Vec::new();

    if let Some(err) = env.error {
        let msg = format!(
            "{} ({}): {}",
            err.status.as_deref().unwrap_or("ERROR"),
            err.code.unwrap_or_default(),
            err.message.as_deref().unwrap_or("Unknown server error")
        );
        let kind = classify_error_text(&msg);
        events.push(ParsedServerMessage::ServerError { message: msg, kind });
        return events;
    }

    if env.setup_complete.is_some() {
        events.push(ParsedServerMessage::SetupComplete);
    }

    if let Some(go_away) = env.go_away {
        events.push(ParsedServerMessage::GoAway {
            time_left: go_away.time_left,
        });
    }

    if let Some(sr) = env.session_resumption_update {
        let handle = if sr.resumable.unwrap_or(true) {
            sr.new_handle
        } else {
            None
        };
        events.push(ParsedServerMessage::SessionResumption { handle });
    }

    if let Some(sc) = env.server_content {
        if let Some(interim) = sc.interim_input_transcription
            && let Some(text) = interim.text
            && !text.trim().is_empty()
        {
            events.push(ParsedServerMessage::Interim(text));
        }

        if let Some(input_tr) = sc.input_transcription
            && let Some(text) = input_tr.text
            && !text.trim().is_empty()
        {
            if input_tr.finished == Some(false) {
                events.push(ParsedServerMessage::Interim(text));
            } else {
                events.push(ParsedServerMessage::Final(text));
            }
        }

        if sc.turn_complete == Some(true) {
            events.push(ParsedServerMessage::TurnComplete);
        }
    }

    if events.is_empty() {
        events.push(ParsedServerMessage::Ignore);
    }
    events
}

struct ConnectedSession {
    sink: WsSink,
    read: WsRead,
    started_at: Instant,
}

async fn connect_and_setup(
    source: AudioSource,
    config: &SttConfig,
    resumption_handle: Option<&str>,
    include_session_resumption: bool,
) -> Result<ConnectedSession, (String, WsFailureKind)> {
    let url = format!("{GEMINI_LIVE_WS_BASE}?key={}", config.api_key.trim());
    tracing::debug!(
        ?source,
        endpoint = GEMINI_LIVE_WS_BASE,
        model = %config.model,
        "Connecting Gemini Live WebSocket"
    );

    let (ws_stream, _resp) = tokio::time::timeout(HANDSHAKE_TIMEOUT, connect_async(&url))
        .await
        .map_err(|_| {
            (
                "WebSocket handshake timed out".to_string(),
                WsFailureKind::Transient,
            )
        })?
        .map_err(|err| {
            // Never include the `?key=` URL in any logged or surfaced error string.
            let msg = sanitize_ws_error(&err);
            let kind = classify_error_text(&msg);
            (msg, kind)
        })?;

    let (mut sink, mut read) = ws_stream.split();
    let setup_json = build_setup_payload(config, resumption_handle, include_session_resumption);

    sink.send(Message::Text(setup_json.into()))
        .await
        .map_err(|e| (format!("Failed sending setup: {e}"), WsFailureKind::Transient))?;

    // Wait for `setupComplete` before streaming audio.
    let deadline = tokio::time::sleep(HANDSHAKE_TIMEOUT);
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            _ = &mut deadline => {
                return Err(("Timed out waiting for setupComplete".to_string(), WsFailureKind::Transient));
            }
            frame = read.next() => {
                match frame {
                    Some(Ok(Message::Text(txt))) => {
                        for parsed in parse_server_message(&txt) {
                            match parsed {
                                ParsedServerMessage::SetupComplete => {
                                    return Ok(ConnectedSession {
                                        sink,
                                        read,
                                        started_at: Instant::now(),
                                    });
                                }
                                ParsedServerMessage::ServerError { message, kind } => {
                                    return Err((message, kind));
                                }
                                _ => {}
                            }
                        }
                    }
                    Some(Ok(Message::Binary(bin))) => {
                        if let Ok(txt) = std::str::from_utf8(&bin) {
                            for parsed in parse_server_message(txt) {
                                match parsed {
                                    ParsedServerMessage::SetupComplete => {
                                        return Ok(ConnectedSession {
                                            sink,
                                            read,
                                            started_at: Instant::now(),
                                        });
                                    }
                                    ParsedServerMessage::ServerError { message, kind } => {
                                        return Err((message, kind));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Close(frame))) => {
                        let reason = frame
                            .map(|f| format!("WS closed ({}): {}", f.code, f.reason))
                            .unwrap_or_else(|| "WS closed during setup".to_string());
                        let kind = classify_error_text(&reason);
                        return Err((reason, kind));
                    }
                    Some(Err(err)) => {
                        let msg = sanitize_ws_error(&err);
                        let kind = classify_error_text(&msg);
                        return Err((msg, kind));
                    }
                    None => {
                        return Err(("WebSocket closed before setupComplete".to_string(), WsFailureKind::Transient));
                    }
                    _ => {}
                }
            }
        }
    }
}

fn sanitize_ws_error(err: &tokio_tungstenite::tungstenite::Error) -> String {
    let raw = err.to_string();
    if let Some(idx) = raw.find("?key=") {
        let prefix = &raw[..idx];
        format!("{prefix}?key=[REDACTED]")
    } else {
        raw
    }
}

async fn run_source_loop(
    source: AudioSource,
    config: SttConfig,
    mut audio_rx: mpsc::Receiver<AudioChunk>,
    event_tx: mpsc::Sender<SttEvent>,
    shutdown: Arc<AtomicBool>,
) {
    let mut attempt: u32 = 0;
    let mut include_session_resumption = true;
    let mut resumption_handle: Option<String> = None;
    let mut buffered_audio: VecDeque<AudioChunk> = VecDeque::with_capacity(MAX_BUFFERED_CHUNKS);
    let mut last_speech_at: Option<Instant> = None;

    while !shutdown.load(Ordering::Acquire) {
        let _ = event_tx.try_send(SttEvent::Status {
            source,
            state: if attempt == 0 {
                SttConnectionState::Connecting
            } else {
                SttConnectionState::Reconnecting {
                    attempt,
                    reason: "Connecting...".to_string(),
                }
            },
        });

        // Buffer incoming audio while connecting so zero audio is lost across reconnects.
        let connect_res = {
            let connect_fut = connect_and_setup(
                source,
                &config,
                resumption_handle.as_deref(),
                include_session_resumption,
            );
            tokio::pin!(connect_fut);

            loop {
                tokio::select! {
                    res = &mut connect_fut => break res,
                    maybe_chunk = audio_rx.recv() => {
                        match maybe_chunk {
                            Some(chunk) => {
                                if chunk.rms >= SPEECH_RMS_THRESHOLD {
                                    last_speech_at = Some(Instant::now());
                                }
                                if buffered_audio.len() >= MAX_BUFFERED_CHUNKS {
                                    buffered_audio.pop_front();
                                }
                                buffered_audio.push_back(chunk);
                            }
                            None => return,
                        }
                    }
                }
            }
        };

        let mut session = match connect_res {
            Ok(s) => {
                attempt = 0;
                let _ = event_tx.try_send(SttEvent::Status {
                    source,
                    state: SttConnectionState::Connected,
                });
                tracing::info!(?source, model = %config.model, "Gemini Live STT session connected");
                s
            }
            Err((err_msg, kind)) => {
                if kind == WsFailureKind::UnsupportedSetupField && include_session_resumption {
                    tracing::warn!(
                        ?source,
                        "Server rejected sessionResumption field; retrying setup without it"
                    );
                    include_session_resumption = false;
                    resumption_handle = None;
                    continue;
                }

                if kind == WsFailureKind::AuthError {
                    tracing::error!(?source, error = %err_msg, "Gemini Live auth error");
                    let _ = event_tx.try_send(SttEvent::Status {
                        source,
                        state: SttConnectionState::AuthError(err_msg),
                    });
                    return;
                }

                attempt = attempt.saturating_add(1);
                let delay = compute_backoff_delay(source, attempt, kind == WsFailureKind::RateLimited);
                if kind == WsFailureKind::RateLimited {
                    tracing::warn!(?source, delay_secs = delay.as_secs_f32(), error = %err_msg, "Gemini Live rate limit hit");
                    let _ = event_tx.try_send(SttEvent::Status {
                        source,
                        state: SttConnectionState::RateLimited(format!(
                            "Rate limit hit ({err_msg}). Retrying in {:.0}s",
                            delay.as_secs_f32()
                        )),
                    });
                } else {
                    tracing::warn!(?source, attempt, delay_secs = delay.as_secs_f32(), error = %err_msg, "Gemini Live connection failed; backing off");
                    let _ = event_tx.try_send(SttEvent::Status {
                        source,
                        state: SttConnectionState::Reconnecting {
                            attempt,
                            reason: err_msg,
                        },
                    });
                }

                // Keep draining audio into bounded buffer while waiting out backoff.
                let sleep = tokio::time::sleep(delay);
                tokio::pin!(sleep);
                loop {
                    if shutdown.load(Ordering::Acquire) {
                        return;
                    }
                    tokio::select! {
                        _ = &mut sleep => break,
                        maybe_chunk = audio_rx.recv() => {
                            match maybe_chunk {
                                Some(chunk) => {
                                    if chunk.rms >= SPEECH_RMS_THRESHOLD {
                                        last_speech_at = Some(Instant::now());
                                    }
                                    if buffered_audio.len() >= MAX_BUFFERED_CHUNKS {
                                        buffered_audio.pop_front();
                                    }
                                    buffered_audio.push_back(chunk);
                                }
                                None => return,
                            }
                        }
                    }
                }
                continue;
            }
        };

        // Flush any buffered audio accumulated during handshake/reconnect.
        let mut send_failed = false;
        while let Some(chunk) = buffered_audio.pop_front() {
            if let Err(err) = send_audio_chunk(&mut session.sink, &chunk).await {
                tracing::warn!(?source, error = %err, "Failed flushing buffered audio chunk");
                send_failed = true;
                break;
            }
        }
        if send_failed {
            attempt = attempt.saturating_add(1);
            continue;
        }

        // Active streaming loop with seamless pre-limit session rotation.
        let mut standby_task: Option<
            tokio::task::JoinHandle<Result<ConnectedSession, (String, WsFailureKind)>>,
        > = None;
        let mut rotation_initiated = false;
        let mut pending_interim = String::new();
        let mut ping_interval = tokio::time::interval(KEEPALIVE_PING_INTERVAL);
        ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let session_end_kind = loop {
            if shutdown.load(Ordering::Acquire) {
                if let Some(handle) = standby_task.take() {
                    handle.abort();
                }
                let _ = session.sink.close().await;
                return;
            }

            // Trigger proactive rotation before the 10-minute session limit.
            if !rotation_initiated && session.started_at.elapsed() >= SESSION_ROTATE_AGE {
                rotation_initiated = true;
                tracing::info!(?source, "Proactively opening next Gemini Live session before time limit");
                let _ = event_tx.try_send(SttEvent::Status {
                    source,
                    state: SttConnectionState::Rotating,
                });
                let cfg_clone = config.clone();
                let handle_clone = resumption_handle.clone();
                standby_task = Some(tokio::spawn(async move {
                    connect_and_setup(
                        source,
                        &cfg_clone,
                        handle_clone.as_deref(),
                        include_session_resumption,
                    )
                    .await
                }));
            }

            tokio::select! {
                maybe_chunk = audio_rx.recv() => {
                    match maybe_chunk {
                        Some(chunk) => {
                            if chunk.rms >= SPEECH_RMS_THRESHOLD {
                                last_speech_at = Some(Instant::now());
                            }
                            if let Err(err) = send_audio_chunk(&mut session.sink, &chunk).await {
                                tracing::warn!(?source, error = %err, "Failed sending audio chunk");
                                if buffered_audio.len() >= MAX_BUFFERED_CHUNKS {
                                    buffered_audio.pop_front();
                                }
                                buffered_audio.push_back(chunk);
                                break WsFailureKind::Transient;
                            }
                        }
                        None => {
                            if let Some(handle) = standby_task.take() {
                                handle.abort();
                            }
                            let _ = session.sink.close().await;
                            return;
                        }
                    }
                }
                frame = session.read.next() => {
                    match frame {
                        Some(Ok(Message::Text(txt))) => {
                            let mut fatal_kind = None;
                            for parsed in parse_server_message(&txt) {
                                match parsed {
                                    ParsedServerMessage::Interim(text) => {
                                        pending_interim = text.clone();
                                        let _ = event_tx.try_send(SttEvent::Interim { source, text });
                                    }
                                    ParsedServerMessage::Final(text) => {
                                        pending_interim.clear();
                                        emit_final_with_delay(
                                            source,
                                            text,
                                            &mut last_speech_at,
                                            &event_tx,
                                        );
                                    }
                                    ParsedServerMessage::TurnComplete => {
                                        if !pending_interim.is_empty() {
                                            let text = std::mem::take(&mut pending_interim);
                                            emit_final_with_delay(
                                                source,
                                                text,
                                                &mut last_speech_at,
                                                &event_tx,
                                            );
                                        }
                                    }
                                    ParsedServerMessage::GoAway { time_left } => {
                                        tracing::info!(?source, ?time_left, "Received GoAway; starting standby session");
                                        if !rotation_initiated {
                                            rotation_initiated = true;
                                            let _ = event_tx.try_send(SttEvent::Status {
                                                source,
                                                state: SttConnectionState::Rotating,
                                            });
                                            let cfg_clone = config.clone();
                                            let handle_clone = resumption_handle.clone();
                                            standby_task = Some(tokio::spawn(async move {
                                                connect_and_setup(
                                                    source,
                                                    &cfg_clone,
                                                    handle_clone.as_deref(),
                                                    include_session_resumption,
                                                )
                                                .await
                                            }));
                                        }
                                    }
                                    ParsedServerMessage::SessionResumption { handle } => {
                                        if let Some(h) = handle {
                                            resumption_handle = Some(h);
                                        }
                                    }
                                    ParsedServerMessage::ServerError { message, kind } => {
                                        tracing::warn!(?source, error = %message, "Gemini Live server error");
                                        fatal_kind = Some(kind);
                                    }
                                    ParsedServerMessage::SetupComplete | ParsedServerMessage::Ignore => {}
                                }
                            }
                            if let Some(kind) = fatal_kind {
                                break kind;
                            }
                        }
                        Some(Ok(Message::Binary(bin))) => {
                            if let Ok(txt) = std::str::from_utf8(&bin) {
                                for parsed in parse_server_message(txt) {
                                    match parsed {
                                        ParsedServerMessage::Interim(text) => {
                                            pending_interim = text.clone();
                                            let _ = event_tx.try_send(SttEvent::Interim { source, text });
                                        }
                                        ParsedServerMessage::Final(text) => {
                                            pending_interim.clear();
                                            emit_final_with_delay(
                                                source,
                                                text,
                                                &mut last_speech_at,
                                                &event_tx,
                                            );
                                        }
                                        ParsedServerMessage::TurnComplete => {
                                            if !pending_interim.is_empty() {
                                                let text = std::mem::take(&mut pending_interim);
                                                emit_final_with_delay(
                                                    source,
                                                    text,
                                                    &mut last_speech_at,
                                                    &event_tx,
                                                );
                                            }
                                        }
                                        ParsedServerMessage::SessionResumption { handle } => {
                                            if let Some(h) = handle {
                                                resumption_handle = Some(h);
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                        Some(Ok(Message::Close(frame))) => {
                            let reason = frame
                                .map(|f| format!("{} {}", f.code, f.reason))
                                .unwrap_or_else(|| "closed".to_string());
                            let kind = classify_error_text(&reason);
                            tracing::warn!(?source, reason = %reason, "Gemini Live WebSocket closed");
                            break kind;
                        }
                        Some(Err(err)) => {
                            let msg = sanitize_ws_error(&err);
                            let kind = classify_error_text(&msg);
                            tracing::warn!(?source, error = %msg, "Gemini Live WebSocket read error");
                            break kind;
                        }
                        None => {
                            tracing::warn!(?source, "Gemini Live WebSocket stream ended");
                            break WsFailureKind::Transient;
                        }
                        _ => {}
                    }
                }
                standby_res = async {
                    match standby_task.as_mut() {
                        Some(handle) => handle.await,
                        None => std::future::pending().await,
                    }
                } => {
                    standby_task = None;
                    match standby_res {
                        Ok(Ok(new_session)) => {
                            let old_sink = std::mem::replace(&mut session.sink, new_session.sink);
                            let old_read = std::mem::replace(&mut session.read, new_session.read);
                            session.started_at = new_session.started_at;
                            rotation_initiated = false;

                            // Drain any remaining final transcript on the old socket before closing it.
                            let drain_tx = event_tx.clone();
                            let drain_speech_at = last_speech_at;
                            tokio::spawn(drain_old_session(source, old_sink, old_read, drain_speech_at, drain_tx));

                            let _ = event_tx.try_send(SttEvent::SessionRotated { source });
                            let _ = event_tx.try_send(SttEvent::Status {
                                source,
                                state: SttConnectionState::Connected,
                            });
                            tracing::info!(?source, "Seamlessly rotated to fresh Gemini Live session");
                        }
                        Ok(Err((err_msg, kind))) => {
                            tracing::warn!(?source, error = %err_msg, "Standby session open failed");
                            if kind == WsFailureKind::RateLimited {
                                let _ = event_tx.try_send(SttEvent::Status {
                                    source,
                                    state: SttConnectionState::RateLimited(err_msg),
                                });
                            }
                            // Reset flag so we can retry rotation before hard timeout if still alive.
                            rotation_initiated = false;
                        }
                        Err(_) => {
                            rotation_initiated = false;
                        }
                    }
                }
                _ = ping_interval.tick() => {
                    let _ = session.sink.send(Message::Ping(Vec::new().into())).await;
                }
            }
        };

        if let Some(handle) = standby_task.take() {
            handle.abort();
        }
        let _ = session.sink.close().await;

        if session_end_kind == WsFailureKind::AuthError {
            let _ = event_tx.try_send(SttEvent::Status {
                source,
                state: SttConnectionState::AuthError("Authentication error — check API key".into()),
            });
            return;
        }

        attempt = attempt.saturating_add(1);
        let delay = compute_backoff_delay(source, attempt, session_end_kind == WsFailureKind::RateLimited);
        if session_end_kind == WsFailureKind::RateLimited {
            let _ = event_tx.try_send(SttEvent::Status {
                source,
                state: SttConnectionState::RateLimited(format!(
                    "Rate limit hit. Reconnecting in {:.0}s",
                    delay.as_secs_f32()
                )),
            });
        } else {
            let _ = event_tx.try_send(SttEvent::Status {
                source,
                state: SttConnectionState::Reconnecting {
                    attempt,
                    reason: "Connection lost".to_string(),
                },
            });
        }
        tokio::time::sleep(delay).await;
    }
}

async fn send_audio_chunk(sink: &mut WsSink, chunk: &AudioChunk) -> Result<(), String> {
    let payload = encode_pcm_chunk_message(&chunk.samples);
    sink.send(Message::Text(payload.into()))
        .await
        .map_err(|e| e.to_string())
}

fn emit_final_with_delay(
    source: AudioSource,
    text: String,
    last_speech_at: &mut Option<Instant>,
    event_tx: &mpsc::Sender<SttEvent>,
) {
    let delay_ms = last_speech_at
        .take()
        .map(|t| t.elapsed().as_millis() as u64);
    tracing::info!(
        ?source,
        delay_ms = ?delay_ms,
        chars = text.len(),
        "Final transcript received after end of speech"
    );
    let _ = event_tx.try_send(SttEvent::Final {
        source,
        text,
        end_of_speech_delay_ms: delay_ms,
    });
}

async fn drain_old_session(
    source: AudioSource,
    mut old_sink: WsSink,
    mut old_read: WsRead,
    mut last_speech_at: Option<Instant>,
    event_tx: mpsc::Sender<SttEvent>,
) {
    let _ = old_sink.close().await;
    let deadline = tokio::time::sleep(DRAIN_OLD_SESSION_TIMEOUT);
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            _ = &mut deadline => break,
            frame = old_read.next() => {
                match frame {
                    Some(Ok(Message::Text(txt))) => {
                        for parsed in parse_server_message(&txt) {
                            if let ParsedServerMessage::Final(text) = parsed {
                                emit_final_with_delay(source, text, &mut last_speech_at, &event_tx);
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    _ => {}
                }
            }
        }
    }
}

fn compute_backoff_delay(source: AudioSource, attempt: u32, rate_limited: bool) -> Duration {
    let base_secs: u64 = if rate_limited { 5 } else { 1 };
    let exp = attempt.saturating_sub(1).min(5);
    let secs = (base_secs.saturating_mul(1u64 << exp)).min(30);
    // Offset `Me` slightly from `Them` so both sessions don't stampede simultaneously.
    let jitter_ms = match source {
        AudioSource::Them => 150,
        AudioSource::Me => 450,
    };
    Duration::from_secs(secs) + Duration::from_millis(jitter_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_payload_formats_gemini_transcribe_live_1_and_language() {
        let cfg = SttConfig {
            api_key: "secret".to_string(),
            model: "gemini-transcribe-live-1".to_string(),
            language_code: Some("en-US".to_string()),
        };
        let payload = build_setup_payload(&cfg, Some("h-123"), true);
        let parsed: Value = serde_json::from_str(&payload).expect("valid json");
        assert_eq!(parsed["setup"]["model"], "models/gemini-transcribe-live-1");
        assert_eq!(
            parsed["setup"]["inputAudioTranscription"]["languageCodes"][0],
            "en-US"
        );
        assert_eq!(parsed["setup"]["sessionResumption"]["handle"], "h-123");
    }

    #[test]
    fn parses_interim_and_final_input_transcription_messages() {
        let interim_json = r#"{"serverContent":{"interimInputTranscription":{"text":"How does"}}}"#;
        assert_eq!(
            parse_server_message(interim_json),
            vec![ParsedServerMessage::Interim("How does".to_string())]
        );

        let final_json = r#"{"serverContent":{"inputTranscription":{"text":"How does caching work?"},"turnComplete":true}}"#;
        assert_eq!(
            parse_server_message(final_json),
            vec![
                ParsedServerMessage::Final("How does caching work?".to_string()),
                ParsedServerMessage::TurnComplete
            ]
        );
    }

    #[test]
    fn classifies_rate_limit_and_auth_errors() {
        let rate_json = r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED","message":"Quota exceeded"}}"#;
        let parsed = parse_server_message(rate_json);
        assert!(matches!(
            parsed.first(),
            Some(ParsedServerMessage::ServerError {
                kind: WsFailureKind::RateLimited,
                ..
            })
        ));

        let auth_json = r#"{"error":{"code":400,"status":"INVALID_ARGUMENT","message":"API key not valid"}}"#;
        let parsed_auth = parse_server_message(auth_json);
        assert!(matches!(
            parsed_auth.first(),
            Some(ParsedServerMessage::ServerError {
                kind: WsFailureKind::AuthError,
                ..
            })
        ));
    }

    #[test]
    fn pcm_chunk_encodes_little_endian_16khz_base64() {
        let samples = vec![0i16, 1000, -1000];
        let msg = encode_pcm_chunk_message(&samples);
        let v: Value = serde_json::from_str(&msg).expect("json");
        assert_eq!(
            v["realtimeInput"]["audio"]["mimeType"],
            "audio/pcm;rate=16000"
        );
        let b64 = v["realtimeInput"]["audio"]["data"].as_str().unwrap();
        let decoded = BASE64_STANDARD.decode(b64).unwrap();
        assert_eq!(decoded, vec![0, 0, 0xe8, 0x03, 0x18, 0xfc]);
    }
}
