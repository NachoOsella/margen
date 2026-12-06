use std::time::Duration;

use core_ai::oauth::{CallbackParams, parse_callback_query};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

const CALLBACK_PATH: &str = "/callback";
const MAX_HEADERS: usize = 8192;
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopbackError {
    Bind,
    InvalidPort,
    Listener,
    Cancelled,
    TimedOut,
}

pub struct LoopbackServer {
    listener: TcpListener,
    port: u16,
}

impl LoopbackServer {
    pub async fn bind() -> Result<Self, LoopbackError> {
        let port = match std::env::var("MARGEN_AI_OAUTH_PORT") {
            Ok(value) => value.parse().map_err(|_| LoopbackError::InvalidPort)?,
            Err(std::env::VarError::NotPresent) => 0,
            Err(_) => return Err(LoopbackError::InvalidPort),
        };
        Self::bind_port(port).await
    }

    pub async fn bind_port(port: u16) -> Result<Self, LoopbackError> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .map_err(|_| LoopbackError::Bind)?;
        let port = listener
            .local_addr()
            .map_err(|_| LoopbackError::Bind)?
            .port();
        Ok(Self { listener, port })
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}{CALLBACK_PATH}", self.port)
    }

    pub async fn wait_for_callback(
        self,
        mut cancel: oneshot::Receiver<()>,
        timeout: Duration,
        lang_es: bool,
    ) -> Result<CallbackParams, LoopbackError> {
        tokio::select! {
            biased;
            _ = &mut cancel => Err(LoopbackError::Cancelled),
            result = self.wait_for_state(None, timeout, lang_es) => result,
        }
    }

    /// The actual OAuth flow ignores callbacks from other attempts and unsolicited requests.
    pub(super) async fn wait_for_state(
        self,
        state: Option<&str>,
        timeout: Duration,
        lang_es: bool,
    ) -> Result<CallbackParams, LoopbackError> {
        tokio::time::timeout(timeout, async {
            loop {
                let (stream, _) = self
                    .listener
                    .accept()
                    .await
                    .map_err(|_| LoopbackError::Listener)?;
                if let Ok(Some(callback)) =
                    tokio::time::timeout(CONNECTION_TIMEOUT, handle(stream, state, lang_es)).await
                {
                    return Ok(callback);
                }
            }
        })
        .await
        .map_err(|_| LoopbackError::TimedOut)?
    }
}

async fn handle(
    mut stream: TcpStream,
    state: Option<&str>,
    lang_es: bool,
) -> Option<CallbackParams> {
    let mut headers = [0; MAX_HEADERS];
    let mut len = 0;
    while !headers[..len]
        .windows(4)
        .any(|window| window == b"\r\n\r\n")
    {
        if len == headers.len() {
            return None;
        }
        let read = stream.read(&mut headers[len..]).await.ok()?;
        if read == 0 {
            return None;
        }
        len += read;
    }
    let line = std::str::from_utf8(headers[..len].split(|&b| b == b'\n').next()?).ok()?;
    let mut fields = line.split_ascii_whitespace();
    let method = fields.next()?;
    let target = fields.next()?;
    let version = fields.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let callback =
        if method == "GET" && matches!(version, "HTTP/1.1" | "HTTP/1.0") && path == CALLBACK_PATH {
            parse_callback_query(query).ok().filter(|callback| {
                (callback.code.as_ref().is_some_and(|code| !code.is_empty())
                    || callback.error.is_some())
                    && state.is_none_or(|expected| callback.state.as_deref() == Some(expected))
            })
        } else {
            None
        };

    let (status, message) = match (&callback, path, lang_es) {
        (Some(_), _, true) => ("200 OK", "Puedes cerrar esta pestaña y volver a Margen."),
        (Some(_), _, false) => ("200 OK", "You can close this tab and return to Margen."),
        (None, CALLBACK_PATH, true) => (
            "400 Bad Request",
            "La solicitud no coincide con un inicio de sesión de Margen.",
        ),
        (None, CALLBACK_PATH, false) => (
            "400 Bad Request",
            "This request does not match a Margen sign-in.",
        ),
        (None, _, _) => ("404 Not Found", "Margen"),
    };
    let lang = if lang_es { "es" } else { "en" };
    let body = format!(
        "<!doctype html><html lang=\"{lang}\"><meta charset=\"utf-8\"><title>Margen</title><p>{message}</p></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\nConnection: close\r\n\r\n{body}",
        body.len(),
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
    callback
}
