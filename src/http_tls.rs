//! TLS over the sockets of `tcp_compat`, with rustls: node:tls and, on it, node:https.
#[path = "http_tls_certificate.rs"]
mod certificate;
#[path = "http_tls_chain.rs"]
mod chain;
#[path = "http_tls_der.rs"]
mod der;
#[path = "http_tls_errors.rs"]
mod errors;
#[path = "http_tls_names.rs"]
mod names;
#[path = "http_tls_peers.rs"]
mod peers;
#[path = "http_tls_revocation.rs"]
mod revocation;
#[path = "http_tls_signature.rs"]
mod signature;
#[path = "http_tls_verifier.rs"]
mod verifier;
#[path = "http_tls_wire.rs"]
mod wire;
use super::{fail, io_error, Result};
pub(crate) use errors::caused_code;
use peers::terms;
pub(crate) use peers::Judge;
use rustls::crypto::CryptoProvider;
use rustls::server::{Accepted, Acceptor};
use rustls::{
    ClientConfig, ClientConnection, ConnectionCommon, ServerConfig, ServerConnection, SideData,
    StreamOwned, SupportedProtocolVersion,
};
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use verifier::{AnyServer, Clients};
pub(crate) use wire::Wire;

pub(crate) enum Socket {
    Plain(TcpStream),
    /// One of the runner's own three descriptors.
    #[cfg(unix)]
    Stdio(crate::stdio_fds::Stdio),
    Secure(Box<StreamOwned<ClientConnection, Wire>>),
    Accepted(Box<StreamOwned<ServerConnection, Wire>>, Arc<Listening>),
    /// A server whose guest has its say about the certificate once the client has named a host.
    Greeted(Box<Greeted>),
}
pub(crate) struct Greeted {
    acceptor: Acceptor,
    hello: Option<Accepted>,
    wire: Wire,
    options: Value,
}
impl Greeted {
    /// The host the client asks for, once: None before it has, and after.
    fn listen(&mut self) -> Result<Option<Value>> {
        while self.hello.is_none() {
            match self.acceptor.read_tls(&mut self.wire) {
                Ok(0) => return Err(fail("ECONNRESET", HUNG_UP)),
                Ok(_) => {}
                Err(error) => return handshake_error(error).map(|()| None),
            }
            self.hello = self.acceptor.accept().map_err(|(error, mut alert)| {
                let _ = alert.write_all(&mut self.wire);
                let error = std::io::Error::new(std::io::ErrorKind::InvalidData, error);
                handshake_error(error).err().unwrap_or_else(no_certificate)
            })?;
            if let Some(hello) = &self.hello {
                let host = hello.client_hello().server_name().unwrap_or("").to_owned();
                return Ok(Some(serde_json::json!({ "hello": host })));
            }
        }
        Ok(None)
    }
}
/// A server's TLS settings. `clients` judges a client certificate the handshake let through, and
/// `named` does for the hosts of `server.addContext`.
pub(crate) struct Listening {
    config: Arc<ServerConfig>,
    clients: Option<Arc<Clients>>,
    named: Vec<(String, Option<Arc<Clients>>)>,
    /// Without a `tls.Server`, nobody but the guest judges the client.
    unjudged: bool,
}
impl Listening {
    fn handshake(&self, tls: &mut StreamOwned<ServerConnection, Wire>) -> Result<Option<Value>> {
        unanswered(&mut tls.conn, &mut tls.sock)
            .or_else(handshake_error)
            .map_err(hung_up)?;
        if tls.conn.is_handshaking() {
            return Ok(None);
        }
        let agreed = match self.unjudged {
            true => unjudged(&tls.conn),
            false => agreed(&tls.conn, self.judge(tls.conn.server_name()))?,
        };
        sent_or_blocked(push(&mut tls.conn, &mut tls.sock)).map_err(io_error)?;
        Ok(Some(agreed))
    }

    /// The judge that belongs to the certificate which `ByName` chose.
    fn judge(&self, host: Option<&str>) -> Option<&Clients> {
        let named = chosen(&self.named, host.unwrap_or(""));
        named.unwrap_or(&self.clients).as_deref()
    }
}
impl Socket {
    /// A server's TLS over an accepted connection; the handshake is driven by `handshake`.
    pub fn accepted(listening: Arc<Listening>, wire: Wire) -> Result<Self> {
        if let Some(tcp) = wire.socket() {
            tcp.set_nonblocking(true).map_err(io_error)?;
        }
        let session = ServerConnection::new(Arc::clone(&listening.config)).map_err(config_error)?;
        let stream = Box::new(StreamOwned::new(session, wire));
        Ok(Self::Accepted(stream, listening))
    }
    /// The server's end of `new tls.TLSSocket(stream, { isServer: true })`.
    pub fn serving(options: &Value, wire: Wire) -> Result<Self> {
        // what is wrong with the options is told now, not when a client comes
        let listening = server_config(options)?;
        if options["asks"] != true {
            return Self::accepted(listening, wire);
        }
        Ok(Self::Greeted(Box::new(Greeted {
            acceptor: Acceptor::default(),
            hello: None,
            wire,
            options: options.clone(),
        })))
    }
    /// The answer to a `hello`: go on with the context that the guest chose, or with its own.
    pub fn chosen(self, context: &Value) -> Result<Self> {
        let Self::Greeted(greeted) = self else {
            return Ok(self);
        };
        let Greeted {
            hello: Some(hello),
            mut wire,
            options,
            ..
        } = *greeted
        else {
            return Err(fail("ERR_TLS_HANDSHAKE_FAILED", "No client has come yet"));
        };
        let listening = server_config(&in_context(options, context))?;
        let session = hello
            .into_connection(Arc::clone(&listening.config))
            .map_err(|(error, mut alert)| {
                let _ = alert.write_all(&mut wire);
                let error = std::io::Error::new(std::io::ErrorKind::InvalidData, error);
                handshake_error(error).err().unwrap_or_else(no_certificate)
            })?;
        let stream = Box::new(StreamOwned::new(session, wire));
        Ok(Self::Accepted(stream, listening))
    }
    /// The socket of the system, unless a stream of the guest is in its place.
    pub fn tcp(&self) -> Option<&TcpStream> {
        match self {
            Self::Plain(tcp) => Some(tcp),
            #[cfg(unix)]
            Self::Stdio(stdio) => Some(stdio),
            Self::Secure(tls) => tls.sock.socket(),
            Self::Accepted(tls, _) => tls.sock.socket(),
            Self::Greeted(greeted) => greeted.wire.socket(),
        }
    }
    pub fn wire(&mut self) -> Option<&mut Wire> {
        match self {
            Self::Plain(_) => None,
            #[cfg(unix)]
            Self::Stdio(_) => None,
            Self::Secure(tls) => Some(&mut tls.sock),
            Self::Accepted(tls, _) => Some(&mut tls.sock),
            Self::Greeted(greeted) => Some(&mut greeted.wire),
        }
    }
    /// What the handshake agreed on, or None while it goes on.
    pub fn handshake(&mut self) -> Result<Option<Value>> {
        match self {
            Self::Plain(_) => Ok(Some(Value::Null)),
            #[cfg(unix)]
            Self::Stdio(_) => Ok(Some(Value::Null)),
            Self::Secure(tls) => {
                unanswered(&mut tls.conn, &mut tls.sock).or_else(handshake_error)?;
                Ok((!tls.conn.is_handshaking()).then(|| terms(&tls.conn)))
            }
            Self::Accepted(tls, listening) => listening.handshake(tls),
            Self::Greeted(greeted) => greeted.listen(),
        }
    }
    /// An open connection on which nothing has come, not even an end.
    pub fn is_quiet(&mut self) -> bool {
        if let Some(wire) = self.wire() {
            return wire.is_quiet();
        }
        let peeked = self.tcp().map(pipe::peek);
        matches!(peeked, Some(Err(error)) if error.kind() == std::io::ErrorKind::WouldBlock)
    }
    /// The runner's own descriptors: their flags and their other users stay as they are.
    pub fn is_shared(&self) -> bool {
        #[cfg(unix)]
        return matches!(self, Self::Stdio(_));
        #[cfg(not(unix))]
        return false;
    }
    /// Nothing that has come is left in here, so only the system knows of more.
    #[cfg(unix)]
    pub fn waits_for_peer(&self) -> bool {
        match self {
            Self::Plain(_) => true,
            Self::Secure(tls) => tls.conn.wants_read(),
            Self::Accepted(tls, _) => tls.conn.wants_read(),
            Self::Stdio(_) | Self::Greeted(_) => false,
        }
    }
    pub fn is_secure(&self) -> bool {
        matches!(self, Self::Secure(_) | Self::Accepted(..))
    }
    /// `length` bytes that both ends derive from the session (RFC 5705), once it is agreed.
    pub fn keying_material(
        &self,
        length: usize,
        label: &str,
        context: Option<&[u8]>,
    ) -> Option<Vec<u8>> {
        let place = vec![0; length];
        let label = label.as_bytes();
        let made = match self {
            Self::Secure(tls) => tls.conn.export_keying_material(place, label, context),
            Self::Accepted(tls, _) => tls.conn.export_keying_material(place, label, context),
            _ => return None,
        };
        made.ok()
    }
    /// TLS records still waiting for the peer to read: written here, not yet sent.
    pub fn unsent(&self) -> bool {
        match self {
            Self::Plain(_) => false,
            #[cfg(unix)]
            Self::Stdio(_) => false,
            Self::Secure(tls) => tls.conn.wants_write() || !tls.sock.is_clear(),
            Self::Accepted(tls, _) => tls.conn.wants_write() || !tls.sock.is_clear(),
            Self::Greeted(greeted) => !greeted.wire.is_clear(),
        }
    }
    /// Announce the end of a side's data, so that the peer does not see a truncation: true once
    /// that is out, or can no longer be.
    pub fn close_notify(&mut self) -> bool {
        match self {
            Self::Plain(_) => {}
            #[cfg(unix)]
            Self::Stdio(_) => {}
            Self::Secure(tls) => tls.conn.send_close_notify(),
            Self::Accepted(tls, _) => tls.conn.send_close_notify(),
            Self::Greeted(_) => {}
        }
        !matches!(self.flush(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    }
}
/// Hand every waiting record to the socket: `WouldBlock` once it takes no more. Unlike rustls's
/// own streams, which take in records while they send, so that a side that is blocked on either
/// one stops both.
fn push<S: SideData>(conn: &mut ConnectionCommon<S>, wire: &mut Wire) -> std::io::Result<()> {
    while conn.wants_write() {
        match conn.write_tls(wire) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            step => drop(step?),
        }
    }
    Ok(())
}
fn sent_or_blocked(step: std::io::Result<()>) -> std::io::Result<()> {
    match step {
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
        step => step,
    }
}
/// Encrypt some of `bytes`. rustls takes nothing while its buffer is full, which must not read
/// as a dead socket: the records before these go out first.
fn send<S: SideData>(
    conn: &mut ConnectionCommon<S>,
    wire: &mut Wire,
    bytes: &[u8],
) -> std::io::Result<usize> {
    push(conn, wire)?;
    let taken = conn.writer().write(bytes)?;
    sent_or_blocked(push(conn, wire)).map(|()| taken)
}
/// Decrypted bytes, whether or not this side's own records can go out.
fn receive<S: SideData>(
    conn: &mut ConnectionCommon<S>,
    wire: &mut Wire,
    bytes: &mut [u8],
) -> std::io::Result<usize> {
    loop {
        match conn.reader().read(bytes) {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => take_in(conn, wire)?,
            read => return read,
        };
    }
}
/// Take in what the peer sent; what is wrong with it goes back as an alert.
fn take_in<S: SideData>(conn: &mut ConnectionCommon<S>, wire: &mut Wire) -> std::io::Result<usize> {
    let size = loop {
        match conn.read_tls(wire) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            step => break step?,
        }
    };
    conn.process_new_packets().map_err(|error| {
        let _ = push(conn, wire);
        std::io::Error::new(std::io::ErrorKind::InvalidData, error)
    })?;
    Ok(size)
}
/// A handshake up to this side's last flight, which stays unsent until the peer is judged: a
/// peer that is refused must not take the handshake for done (as in Node). `complete_io` would
/// send it.
fn unanswered<S: SideData>(conn: &mut ConnectionCommon<S>, wire: &mut Wire) -> std::io::Result<()> {
    while conn.is_handshaking() {
        if conn.wants_write() {
            push(conn, wire)?;
        } else if take_in(conn, wire)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
    }
    Ok(())
}
/// A client TLS session over `wire`, which may still be connecting, and its judge. The host
/// matters to `servername` only, which is empty when the client names none.
pub(crate) fn connecting(args: &Value, wire: Wire) -> Result<(Socket, Judge)> {
    let mut open = args.clone();
    open["rejectUnauthorized"] = Value::Bool(false);
    let stream = StreamOwned::new(session(&open, "localhost")?, wire);
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let judge = Judge::new(args, provider)?;
    Ok((Socket::Secure(Box::new(stream)), judge))
}
/// A server's side of a finished handshake; a client that does not count is hung up on.
fn agreed(session: &ServerConnection, clients: Option<&Clients>) -> Result<Value> {
    let refused = clients
        .and_then(|clients| clients.refusal(session.peer_certificates().unwrap_or_default()));
    if refused.is_some() && clients.is_some_and(|clients| clients.required) {
        return Err(fail("ECONNRESET", HUNG_UP));
    }
    let mut agreed = terms(session);
    agreed["servername"] = session.server_name().into();
    agreed["authorized"] = (clients.is_some() && refused.is_none()).into();
    agreed["authorizationError"] = refused.into();
    Ok(agreed)
}
/// The same for a client that nobody has judged: it has shown that its certificate is its own.
fn unjudged(session: &ServerConnection) -> Value {
    let mut agreed = terms(session);
    agreed["servername"] = session.server_name().into();
    agreed["authorized"] = false.into();
    agreed
}
/// The options of a server, with the certificate, the trust and the versions of `context`.
fn in_context(options: Value, context: &Value) -> Value {
    let Some(context) = context.as_object() else {
        return options;
    };
    let mut own = Value::Object(context.clone());
    for name in [
        "requestCert",
        "rejectUnauthorized",
        "extraCa",
        "alpn",
        "unjudged",
    ] {
        own[name] = options[name].clone();
    }
    own
}
const HUNG_UP: &str = "socket hang up";
/// The server's words for a client that left.
fn hung_up(mut failure: super::Failure) -> super::Failure {
    if failure.code == "ECONNRESET" {
        failure.message = HUNG_UP.into();
    }
    failure
}
impl From<TcpStream> for Socket {
    fn from(value: TcpStream) -> Self {
        Self::Plain(value)
    }
}
/// `net.Socket({ fd })` also takes a pipe or a terminal, which refuse a socket's calls.
fn or_pipe(
    done: std::io::Result<usize>,
    pipe: impl FnOnce() -> std::io::Result<usize>,
) -> std::io::Result<usize> {
    match done {
        Err(error) if pipe::refused(&error) => pipe(),
        done => done,
    }
}
#[cfg(unix)]
pub(crate) mod pipe {
    use std::io::{Error, Result};
    use std::net::TcpStream;
    use std::os::fd::AsRawFd;

    pub fn refused(error: &Error) -> bool {
        error.raw_os_error() == Some(libc::ENOTSOCK)
    }
    fn moved(count: isize) -> Result<usize> {
        usize::try_from(count).map_err(|_| Error::last_os_error())
    }
    /// A child that was given the socket has made it block, and the event loop must not.
    pub fn receive(socket: &TcpStream, bytes: &mut [u8]) -> Result<usize> {
        let (fd, flags) = (socket.as_raw_fd(), libc::MSG_DONTWAIT);
        // SAFETY: the buffer is live and as long as told; `socket` owns the descriptor.
        moved(unsafe { libc::recv(fd, bytes.as_mut_ptr().cast(), bytes.len(), flags) })
    }
    /// Whether something has come, which stays there.
    pub fn peek(socket: &TcpStream) -> Result<usize> {
        let (fd, flags) = (socket.as_raw_fd(), libc::MSG_DONTWAIT | libc::MSG_PEEK);
        let mut byte = 0u8;
        // SAFETY: as in `receive`, for one byte.
        moved(unsafe { libc::recv(fd, std::ptr::from_mut(&mut byte).cast(), 1, flags) })
    }
    pub fn send(socket: &TcpStream, bytes: &[u8]) -> Result<usize> {
        #[cfg(target_os = "linux")]
        const QUIET: i32 = libc::MSG_NOSIGNAL;
        #[cfg(not(target_os = "linux"))]
        const QUIET: i32 = 0; // (std has set SO_NOSIGPIPE)
        let (fd, flags) = (socket.as_raw_fd(), libc::MSG_DONTWAIT | QUIET);
        // SAFETY: as in `receive`.
        moved(unsafe { libc::send(fd, bytes.as_ptr().cast(), bytes.len(), flags) })
    }
    pub fn read(file: &TcpStream, bytes: &mut [u8]) -> Result<usize> {
        // SAFETY: the buffer is live and as long as told; `file` owns the descriptor.
        moved(unsafe { libc::read(file.as_raw_fd(), bytes.as_mut_ptr().cast(), bytes.len()) })
    }
    pub fn write(file: &TcpStream, bytes: &[u8]) -> Result<usize> {
        // SAFETY: as in `read`.
        moved(unsafe { libc::write(file.as_raw_fd(), bytes.as_ptr().cast(), bytes.len()) })
    }
}
#[cfg(not(unix))]
pub(crate) mod pipe {
    use std::io::{Error, Result};
    use std::net::TcpStream;

    pub fn refused(_: &Error) -> bool {
        false
    }
    pub fn receive(mut socket: &TcpStream, bytes: &mut [u8]) -> Result<usize> {
        std::io::Read::read(&mut socket, bytes)
    }
    pub fn peek(socket: &TcpStream) -> Result<usize> {
        socket.peek(&mut [0])
    }
    pub fn send(mut socket: &TcpStream, bytes: &[u8]) -> Result<usize> {
        std::io::Write::write(&mut socket, bytes)
    }
    pub fn read(_: &TcpStream, _: &mut [u8]) -> Result<usize> {
        Ok(0)
    }
    pub fn write(_: &TcpStream, _: &[u8]) -> Result<usize> {
        Ok(0)
    }
}
impl Read for Socket {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(tcp) => or_pipe(pipe::receive(tcp, bytes), || pipe::read(tcp, bytes)),
            #[cfg(unix)]
            Self::Stdio(stdio) => stdio.read(bytes),
            Self::Secure(tls) => receive(&mut tls.conn, &mut tls.sock, bytes),
            Self::Greeted(_) => Err(std::io::ErrorKind::WouldBlock.into()),
            // a client that closes without close_notify has still closed
            Self::Accepted(tls, _) => match receive(&mut tls.conn, &mut tls.sock, bytes) {
                Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(0),
                result => result,
            },
        }
    }
}
impl Write for Socket {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(tcp) => or_pipe(pipe::send(tcp, bytes), || pipe::write(tcp, bytes)),
            #[cfg(unix)]
            Self::Stdio(stdio) => stdio.write(bytes),
            Self::Secure(tls) => send(&mut tls.conn, &mut tls.sock, bytes),
            Self::Accepted(tls, _) => send(&mut tls.conn, &mut tls.sock, bytes),
            Self::Greeted(_) => Err(std::io::ErrorKind::WouldBlock.into()),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(tcp) => tcp.flush(),
            #[cfg(unix)]
            Self::Stdio(stdio) => stdio.flush(),
            Self::Secure(tls) => {
                push(&mut tls.conn, &mut tls.sock)?;
                tls.sock.flush()
            }
            Self::Accepted(tls, _) => {
                push(&mut tls.conn, &mut tls.sock)?;
                tls.sock.flush()
            }
            Self::Greeted(greeted) => greeted.wire.flush(),
        }
    }
}
fn server_name(args: &Value, host: &str) -> Result<rustls::pki_types::ServerName<'static>> {
    let name = args["servername"]
        .as_str()
        .filter(|name| !name.is_empty())
        .unwrap_or(host)
        .trim_matches(['[', ']'])
        .to_owned();
    rustls::pki_types::ServerName::try_from(name)
        .map_err(|_| fail("ERR_TLS_INVALID_SERVER_NAME", "Invalid TLS server name"))
}
fn session(args: &Value, host: &str) -> Result<ClientConnection> {
    let name = server_name(args, host)?;
    ClientConnection::new(config(args)?, name)
        .map_err(|e| fail("ERR_TLS_HANDSHAKE_FAILED", &e.to_string()))
}
fn handshake_error(error: std::io::Error) -> Result<()> {
    if matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    ) {
        return Ok(());
    }
    let code = errors::handshake_code(&error);
    let message = match code.as_str() {
        "ECONNRESET" => {
            "Client network socket disconnected before secure TLS connection was established".into()
        }
        _ => error.to_string(),
    };
    Err(fail(&code, &message))
}
fn config_error(error: impl std::fmt::Display) -> super::Failure {
    fail("ERR_TLS_CONFIG", &error.to_string())
}
/// The position of a `minVersion` / `maxVersion` name among Node's four.
fn version_rank(value: &Value, fallback: usize) -> Result<usize> {
    let Some(name) = value.as_str() else {
        return Ok(fallback);
    };
    ["TLSv1", "TLSv1.1", "TLSv1.2", "TLSv1.3"]
        .iter()
        .position(|known| *known == name)
        .ok_or_else(|| {
            fail(
                "ERR_TLS_INVALID_PROTOCOL_VERSION",
                &format!("{name:?} is not a valid TLS protocol version"),
            )
        })
}
/// TLS 1.2 and 1.3, cut to the asked range; older versions do not exist here.
fn versions(args: &Value) -> Result<Vec<&'static SupportedProtocolVersion>> {
    let minimum = version_rank(&args["minVersion"], 2)?;
    let maximum = version_rank(&args["maxVersion"], 3)?;
    let allowed: Vec<_> = [(2, &rustls::version::TLS12), (3, &rustls::version::TLS13)]
        .into_iter()
        .filter(|(rank, _)| (minimum..=maximum).contains(rank))
        .map(|(_, version)| version)
        .collect();
    if allowed.is_empty() {
        return Err(fail(
            "ERR_TLS_PROTOCOL_VERSION_CONFLICT",
            "Only TLSv1.2 and TLSv1.3 are supported",
        ));
    }
    Ok(allowed)
}
type Certificate = rustls::pki_types::CertificateDer<'static>;
type Certificates = Vec<Certificate>;
fn strings(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}
fn certificates(value: &Value) -> Result<Certificates> {
    let pem = strings(value).collect::<Vec<_>>().join("\n");
    rustls_pemfile::certs(&mut pem.as_bytes())
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(io_error)
}
/// The certificates of a text up to one that cannot be read, by either label they have.
fn pem_certificates(text: &str) -> Certificates {
    let text = text.replace("X509 CERTIFICATE-----", "CERTIFICATE-----");
    rustls_pemfile::certs(&mut text.as_bytes())
        .map_while(std::result::Result::ok)
        .take_while(|one| certificate::Certificate::read(one).is_some())
        .collect()
}
fn private_key(value: &Value) -> Result<rustls::pki_types::PrivateKeyDer<'static>> {
    let pem = strings(value).next().unwrap_or("");
    let read = rustls_pemfile::private_key(&mut pem.as_bytes());
    read.ok().flatten().ok_or_else(|| {
        fail(
            "ERR_OSSL_UNSUPPORTED",
            "error:1E08010C:DECODER routines::unsupported",
        )
    })
}
/// The certificates to send: a single one gets its issuers from `ca`, as OpenSSL does.
fn own_chain(args: &Value) -> Result<Certificates> {
    let mut chain = certificates(&args["cert"])?;
    match chain.pop() {
        Some(leaf) if chain.is_empty() && args.get("ca").is_some() => {
            Ok(verifier::with_issuers(leaf, &peers::store(args)?))
        }
        last => {
            chain.extend(last);
            Ok(chain)
        }
    }
}
/// A certificate and its key. OpenSSL compares only the keys, so a certificate that no peer will
/// accept can still be sent.
fn certified(args: &Value) -> Result<Arc<rustls::sign::CertifiedKey>> {
    let chain = own_chain(args)?;
    let own = chain
        .first()
        .and_then(|own| certificate::Certificate::read(own))
        .ok_or_else(no_certificate)?;
    if !own.is_strong_key() {
        return Err(fail(
            "ERR_SSL_EE_KEY_TOO_SMALL",
            "error:0A00018F:SSL routines::ee key too small",
        ));
    }
    let key = rustls::crypto::ring::default_provider()
        .key_provider
        .load_private_key(private_key(&args["key"])?)
        .map_err(config_error)?;
    if key.public_key().is_some_and(|key| key != own.key()) {
        return Err(fail(
            "ERR_OSSL_X509_KEY_VALUES_MISMATCH",
            "error:05800074:x509 certificate routines::key values mismatch",
        ));
    }
    Ok(Arc::new(rustls::sign::CertifiedKey::new(chain, key)))
}
fn no_certificate() -> super::Failure {
    fail(
        "ERR_OSSL_PEM_NO_START_LINE",
        "error:0480006C:PEM routines::no start line",
    )
}
/// What `createSecureContext` can tell about its options: a certificate or a key may be alone.
pub(crate) fn check_context(args: &Value) -> Result<()> {
    check_credentials(args)?;
    if has_identity(args) {
        certified(args)?;
    }
    versions(args)?;
    peers::revocation_lists(args).map(drop)
}
fn check_credentials(args: &Value) -> Result<()> {
    if args.get("cert").is_some() && certificates(&args["cert"])?.is_empty() {
        return Err(no_certificate());
    }
    if let Some(key) = args.get("key") {
        private_key(key)?;
    }
    Ok(())
}

fn has_identity(args: &Value) -> bool {
    ["cert", "key"].iter().all(|name| args.get(*name).is_some())
}
/// The default certificate and the ones `server.addContext` names.
#[derive(Debug)]
struct ByName {
    /// None fails each handshake that no name answers, as in Node.
    default: Option<Arc<rustls::sign::CertifiedKey>>,
    names: Vec<(String, Arc<rustls::sign::CertifiedKey>)>,
}
/// `*` stands for any part of one label.
fn matches_label(pattern: &str, label: &str) -> bool {
    let Some((start, rest)) = pattern.split_once('*') else {
        return pattern == label;
    };
    let ends = |at: usize| label.is_char_boundary(at) && matches_label(rest, &label[at..]);
    label.starts_with(start) && (start.len()..=label.len()).any(ends)
}
fn matches_name(pattern: &str, name: &str) -> bool {
    let (pattern, name) = (pattern.to_ascii_lowercase(), name.to_ascii_lowercase());
    let labels: Vec<_> = name.split('.').collect();
    let patterns: Vec<_> = pattern.split('.').collect();
    let mut pairs = patterns.iter().zip(&labels);
    !name.is_empty()
        && patterns.len() == labels.len()
        && pairs.all(|(pattern, label)| matches_label(pattern, label))
}
/// Of the contexts for the host, the one added last, as in Node.
fn chosen<'n, T>(names: &'n [(String, T)], host: &str) -> Option<&'n T> {
    let mut named = names.iter().rev();
    named
        .find(|(pattern, _)| matches_name(pattern, host))
        .map(|(_, context)| context)
}
impl rustls::server::ResolvesServerCert for ByName {
    fn resolve(
        &self,
        hello: rustls::server::ClientHello<'_>,
    ) -> Option<Arc<rustls::sign::CertifiedKey>> {
        let named = chosen(&self.names, hello.server_name().unwrap_or(""));
        named.or(self.default.as_ref()).cloned()
    }
}
/// What `read` makes of each context of `server.addContext`, with its name.
fn named<T>(args: &Value, read: impl Fn(&Value) -> Result<T>) -> Result<Vec<(String, T)>> {
    let contexts = args["contexts"].as_array().into_iter().flatten();
    contexts
        .map(|context| {
            let name = context["name"].as_str().unwrap_or("").to_owned();
            Ok((name, read(context)?))
        })
        .collect()
}
fn by_name(args: &Value) -> Result<Arc<ByName>> {
    Ok(Arc::new(ByName {
        default: has_identity(args).then(|| certified(args)).transpose()?,
        names: named(args, certified)?,
    }))
}
/// The crypto of one context: `ciphers`, when given, names the suites that count, in order.
fn provider(args: &Value) -> Arc<CryptoProvider> {
    let mut provider = rustls::crypto::ring::default_provider();
    if args["ciphers"].is_array() {
        let known = std::mem::take(&mut provider.cipher_suites);
        provider.cipher_suites = strings(&args["ciphers"])
            .filter_map(|name| {
                known
                    .iter()
                    .find(|suite| suite_name(suite) == name)
                    .copied()
            })
            .collect();
    }
    Arc::new(provider)
}
fn suite_name(suite: &rustls::SupportedCipherSuite) -> String {
    format!("{:?}", suite.suite())
}
pub(crate) fn server_config(args: &Value) -> Result<Arc<Listening>> {
    let provider = provider(args);
    let clients = peers::clients(args, &provider)?;
    let named = named(args, |context| {
        peers::named_clients(args, context, &provider)
    })?;
    let verifier = match &clients {
        None => rustls::server::WebPkiClientVerifier::no_client_auth(),
        Some(clients) => Arc::clone(clients) as Arc<dyn rustls::server::danger::ClientCertVerifier>,
    };
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&versions(args)?)
        .map_err(config_error)?
        .with_client_cert_verifier(verifier)
        .with_cert_resolver(by_name(args)?);
    config.alpn_protocols = peers::protocols(&args["alpn"]);
    Ok(Arc::new(Listening {
        config: Arc::new(config),
        clients,
        named,
        unjudged: args["unjudged"] == true,
    }))
}
/// The client's own certificate, when it has one.
fn identified(
    builder: rustls::ConfigBuilder<ClientConfig, rustls::client::WantsClientCert>,
    args: &Value,
) -> Result<ClientConfig> {
    if !has_identity(args) {
        return Ok(builder.with_no_client_auth());
    }
    let own = rustls::sign::SingleCertAndKey::from(certified(args)?);
    Ok(builder.with_client_cert_resolver(Arc::new(own)))
}
/// How a client checks the server.
fn server_check(
    args: &Value,
    provider: Arc<rustls::crypto::CryptoProvider>,
) -> Result<Arc<dyn rustls::client::danger::ServerCertVerifier>> {
    if args["rejectUnauthorized"] == false {
        return Ok(Arc::new(AnyServer(provider)));
    }
    Ok(Arc::new(peers::server_certificates(args, provider)?))
}
fn config(args: &Value) -> Result<Arc<ClientConfig>> {
    let provider = provider(args);
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_protocol_versions(&versions(args)?)
        .map_err(config_error)?
        .dangerous()
        .with_custom_certificate_verifier(server_check(args, provider)?);
    let mut config = identified(builder, args)?;
    // HTTPS requests speak HTTP/1.1; `tls.connect` names its own protocols
    config.alpn_protocols = match args["alpn"].as_array() {
        Some(_) => peers::protocols(&args["alpn"]),
        None => vec![b"http/1.1".to_vec()],
    };
    config.enable_sni = args["servername"] != "";
    Ok(Arc::new(config))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn certificate_errors_keep_node_codes_without_parsing_display_messages() {
        use rustls::CertificateError::*;
        let cases = [
            (NotValidForName, "ERR_TLS_CERT_ALTNAME_INVALID"),
            (BadEncoding, "ERR_TLS_HANDSHAKE_FAILED"),
        ];
        for (error, code) in cases {
            let error = std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                rustls::Error::InvalidCertificate(error),
            );
            assert_eq!(handshake_error(error).unwrap_err().code, code);
        }
        assert!(handshake_error(std::io::ErrorKind::TimedOut.into()).is_ok());
        assert!(handshake_error(std::io::ErrorKind::WouldBlock.into()).is_ok());
        let other = std::io::Error::other("peer broke the TLS exchange");
        let error = handshake_error(other).unwrap_err();
        assert_eq!(error.code, "ERR_TLS_HANDSHAKE_FAILED");
        assert_eq!(error.message, "peer broke the TLS exchange");
    }
    #[test]
    fn server_settings_outside_what_exists_are_refused() {
        assert_eq!(
            versions(&json!({"minVersion":"SSLv3"})).unwrap_err().code,
            "ERR_TLS_INVALID_PROTOCOL_VERSION"
        );
        assert_eq!(
            versions(&json!({"maxVersion":"TLSv1.1"})).unwrap_err().code,
            "ERR_TLS_PROTOCOL_VERSION_CONFLICT"
        );
        let nothing = certified(&json!({"cert":[],"key":[]})).unwrap_err();
        assert_eq!(nothing.code, "ERR_OSSL_PEM_NO_START_LINE");
        assert!(matches_name("*.example.test", "a.example.test"));
        assert!(!matches_name("*.example.test", "example.test"));
        assert!(matches_name("*", "LOCALHOST"));
        assert!(!matches_name("*", ""));
        assert!(!matches_name("*", "a.test"));
        assert!(matches_name("q*x*.test", "qaxb.test"));
        assert!(!matches_name("q*x*.test", "qab.test"));
    }
    #[test]
    fn named_ciphers_narrow_the_suites_and_keep_their_order() {
        let names = ["TLS13_AES_256_GCM_SHA384", "TLS13_AES_128_GCM_SHA256"];
        let chosen = provider(&json!({"ciphers":[names[0],"UNKNOWN",names[1]]}));
        let kept: Vec<_> = chosen.cipher_suites.iter().map(suite_name).collect();
        assert_eq!(kept, names);
        assert!(provider(&json!({})).cipher_suites.len() > 2);
    }
    #[test]
    fn a_plain_socket_has_no_handshake_to_wait_for() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let mut socket = Socket::from(tcp);
        assert_eq!(socket.handshake().unwrap(), Some(Value::Null));
        assert!(!socket.unsent());
    }
}
