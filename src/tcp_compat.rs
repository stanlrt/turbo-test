//! Owned TCP handles, and the datagram sockets of `udp_compat`. No guest callbacks or V8 handles
//! enter the transport.
use base64::Engine;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, SocketAddrV6, TcpListener, TcpStream};
use std::time::{Duration, Instant};

#[derive(Debug)]
struct Failure {
    code: String,
    message: String,
    /// The system's number, negative as in Node.
    errno: Option<i32>,
    /// Of a connect that failed at once: which call it was, and the socket's own end.
    connect: Option<(&'static str, Option<SocketAddr>)>,
}
type Result<T> = std::result::Result<T, Failure>;
fn fail(code: &'static str, message: impl Into<String>) -> Failure {
    Failure {
        code: code.into(),
        message: message.into(),
        errno: None,
        connect: None,
    }
}
use crate::http_compat::tls;
use crate::udp_compat::address_value;
fn tls_error(error: crate::http_compat::Failure) -> Failure {
    Failure {
        code: error.code,
        message: error.message,
        errno: None,
        connect: None,
    }
}
fn io_error(error: std::io::Error) -> Failure {
    Failure {
        code: tls::caused_code(&error).unwrap_or_else(|| system_code(&error).into()),
        message: error.to_string(),
        errno: error.raw_os_error().map(|number| -number),
        connect: None,
    }
}
fn system_code(error: &std::io::Error) -> &'static str {
    // EIO: a terminal whose last program has gone
    match kind_code(error.kind()) {
        "ERR_TCP_IO" => {
            crate::runner::errno_name(error).map_or_else(|| network_code(error), |(code, _)| code)
        }
        known => known,
    }
}
fn network_code(error: &std::io::Error) -> &'static str {
    match crate::udp_options::errno(error) {
        (_, "ENOTSUP" | "UNKNOWN") => "ERR_TCP_IO",
        (_, known) => known,
    }
}
fn kind_code(kind: std::io::ErrorKind) -> &'static str {
    use std::io::ErrorKind::*;
    match kind {
        NotFound => "ENOENT",
        PermissionDenied => "EACCES",
        AddrInUse => "EADDRINUSE",
        AddrNotAvailable => "EADDRNOTAVAIL",
        HostUnreachable => "EHOSTUNREACH",
        NetworkUnreachable => "ENETUNREACH",
        ConnectionRefused => "ECONNREFUSED",
        ConnectionReset => "ECONNRESET",
        BrokenPipe => "EPIPE",
        TimedOut => "ETIMEDOUT",
        _ => "ERR_TCP_IO",
    }
}
fn error_value(error: Failure) -> Value {
    let (syscall, local) = error.connect.unzip();
    let local = local.flatten().map(address_value);
    json!({"code":error.code,"message":error.message,"errno":error.errno,"syscall":syscall,"local":local})
}
fn invalid() -> Failure {
    fail("ERR_INVALID_ARG_VALUE", "Invalid TCP arguments")
}
fn number(args: &Value, key: &str) -> Result<u64> {
    args[key].as_u64().ok_or_else(invalid)
}
fn flag(args: &Value, key: &str) -> Result<bool> {
    args[key].as_bool().ok_or_else(invalid)
}
/// The names are looked up in JavaScript, so `host` is an address, which can have a zone.
fn socket_address(args: &Value) -> Result<SocketAddr> {
    let port = u16::try_from(number(args, "port")?).map_err(|_| invalid())?;
    address_of(args["host"].as_str().ok_or_else(invalid)?, port).map_err(io_error)
}
fn address_of(host: &str, port: u16) -> std::io::Result<SocketAddr> {
    let (ip, scope) = crate::udp_compat::zoned(host)?;
    Ok(match ip {
        IpAddr::V4(ip) => SocketAddr::from((ip, port)),
        IpAddr::V6(ip) => SocketAddrV6::new(ip, port, 0, scope).into(),
    })
}
/// `localAddress` and `localPort`: where a client's own end is bound.
fn local_address(args: &Value, remote: SocketAddr) -> std::io::Result<Option<SocketAddr>> {
    let port = args["localPort"].as_u64().unwrap_or(0);
    let host = match args["localAddress"].as_str() {
        Some(host) => host,
        None if port == 0 => return Ok(None),
        None if remote.is_ipv4() => "0.0.0.0",
        None => "::",
    };
    let port = u16::try_from(port).map_err(|_| crate::udp_options::invalid())?;
    let local = address_of(host, port)?;
    if local.is_ipv4() != remote.is_ipv4() {
        return Err(crate::udp_options::invalid());
    }
    Ok(Some(local))
}
fn connection_address(socket: &TcpStream) -> Result<Value> {
    if crate::unix_socket::is_unix(socket) {
        return Ok(json!({}));
    }
    let local = address_value(socket.local_addr().map_err(io_error)?);
    let remote = address_value(socket.peer_addr().map_err(io_error)?);
    Ok(
        json!({"localAddress":local["address"],"localPort":local["port"],"localFamily":local["family"],"remoteAddress":remote["address"],"remotePort":remote["port"],"remoteFamily":remote["family"]}),
    )
}
fn decoded_write(args: &Value) -> Result<Vec<u8>> {
    let text = args["data"].as_str().ok_or_else(invalid)?;
    // Reject oversized encoded payloads before allocating the decoded byte buffer.
    if text.len() > (32usize * 1024 * 1024).div_ceil(3) * 4 {
        return Err(fail("ERR_OUT_OF_RANGE", "TCP write exceeds 32 MiB"));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| invalid())?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err(fail("ERR_OUT_OF_RANGE", "TCP write exceeds 32 MiB"));
    }
    Ok(bytes)
}
fn listening_socket(args: &Value) -> Result<(TcpListener, Value)> {
    let socket = match args["path"].as_str() {
        Some(path) => crate::unix_socket::bind(path).map_err(io_error),
        None => bind_listener(socket_address(args)?, args["ipv6Only"] == true),
    }?;
    socket.set_nonblocking(true).map_err(io_error)?;
    crate::http_compat::raise_backlog(&socket);
    let address = match args["path"].as_str() {
        Some(path) => json!(path),
        None => address_value(socket.local_addr().map_err(io_error)?),
    };
    Ok((socket, address))
}
struct Listener {
    socket: TcpListener,
    /// Set for a `tls.Server`.
    secure: Option<std::sync::Arc<tls::Listening>>,
    referenced: bool,
    _path: Option<crate::unix_socket::BoundPath>,
}
struct Connection {
    socket: tls::Socket,
    /// A TLS connection whose handshake is not over.
    handshaking: bool,
    /// Nothing goes on until the guest has seen the connection (a server's), or has accepted the
    /// other end's certificate (a client's).
    held: bool,
    judge: Option<tls::Judge>,
    connecting: bool,
    read_closed: bool,
    write_closed: bool,
    paused: bool,
    referenced: bool,
    output: Vec<u8>,
    sent: usize,
    ack: bool,
    finishing: bool,
    /// Why a write failed at once, or a connect was refused at once; the next poll reports it.
    failed: Option<Failure>,
    /// Why a read failed right behind some data; the next read reports it.
    broken: Option<Failure>,
    /// The last read took a full piece, so there can be more.
    more: bool,
    /// The pieces read in this round.
    pieces: u8,
    /// Nothing had come when this round began.
    quiet: bool,
}
/// The size of libuv's read buffer, and how many it fills before the other connections' turn.
const READ_PIECE: usize = 65536;
const ROUND_PIECES: u8 = 32;
impl Connection {
    fn new(socket: impl Into<tls::Socket>, connecting: bool) -> Result<Self> {
        let socket = socket.into();
        if let Some(tcp) = socket.tcp().filter(|_| !socket.is_shared()) {
            tcp.set_nonblocking(true).map_err(io_error)?;
        }
        Ok(Self {
            socket,
            handshaking: false,
            held: false,
            judge: None,
            connecting,
            read_closed: false,
            write_closed: false,
            paused: false,
            referenced: true,
            output: Vec::new(),
            sent: 0,
            ack: false,
            finishing: false,
            failed: None,
            broken: None,
            more: false,
            pieces: 0,
            quiet: false,
        })
    }
    /// The socket of the system, which a connection over a stream of the guest has not.
    fn tcp(&self) -> Result<&TcpStream> {
        self.socket
            .tcp()
            .ok_or_else(|| fail("ERR_INVALID_HANDLE_TYPE", "This handle type cannot be sent"))
    }
    fn check_connect_error(&mut self) -> Result<()> {
        if let Some(error) = self.failed.take() {
            return Err(error);
        }
        if let Some(error) = self.tcp()?.take_error().map_err(io_error)? {
            return Err(io_error(error));
        }
        Ok(())
    }
    fn connected(&mut self, id: u64, events: &mut Vec<Value>) -> Result<bool> {
        if !self.connecting {
            return Ok(true);
        }
        self.check_connect_error()?;
        match crate::unix_socket::peer_ready(self.tcp()?) {
            Ok(_) => {
                self.connecting = false;
                let address = connection_address(self.tcp()?)?;
                events.push(json!({"id":id,"kind":"connect","address":address}));
                Ok(true)
            }
            Err(error) => self.connect_failure(error),
        }
    }
    /// Connected, and through the TLS handshake if there is one.
    fn ready(&mut self, id: u64, events: &mut Vec<Value>) -> Result<bool> {
        Ok(self.connected(id, events)? && self.secured(id, events)?)
    }
    /// True once there is no handshake left to wait for.
    fn secured(&mut self, id: u64, events: &mut Vec<Value>) -> Result<bool> {
        if self.held || !self.handshaking {
            return Ok(!self.held);
        }
        let Some(mut terms) = self.socket.handshake().map_err(tls_error)? else {
            return Ok(false);
        };
        if let Some(host) = terms.get("hello") {
            events.push(json!({"id":id,"kind":"hello","host":host}));
            return Ok(false);
        }
        if let Some(judge) = &self.judge {
            judge.complete(&self.socket, &mut terms);
            self.held = true;
        }
        self.handshaking = false;
        events.push(json!({"id":id,"kind":"secure","tls":terms}));
        Ok(!self.held)
    }
    fn connect_failure(&self, peer_error: std::io::Error) -> Result<bool> {
        // The handshake can fail between SO_ERROR and getpeername. Preserve the
        // kernel's connection error instead of reporting that peer-state race.
        if let Some(error) = self.tcp()?.take_error().map_err(io_error)? {
            return Err(io_error(error));
        }
        if pending(&peer_error) {
            return Ok(false);
        }
        Err(io_error(peer_error))
    }
    fn flush(&mut self, id: u64, events: &mut Vec<Value>) -> Result<()> {
        while self.sent < self.output.len() {
            match write_result(self.socket.write(&self.output[self.sent..]))? {
                Some(size) => self.sent += size,
                None => return Ok(()),
            }
        }
        if !self.sent_on()? {
            return Ok(());
        }
        self.output.clear();
        self.sent = 0;
        if self.ack {
            self.ack = false;
            events.push(json!({"id":id,"kind":"write"}));
        }
        self.finish(id, events)
    }
    /// Whether the test file waits for it. A stream of the guest does that itself.
    fn holds_open(&self) -> bool {
        self.referenced && self.socket.tcp().is_some()
    }
    fn opening(&self) -> bool {
        self.connecting || self.handshaking || self.held
    }
    fn is_plain_and_idle(&self) -> bool {
        matches!(self.socket, tls::Socket::Plain(_))
            && !(self.connecting || self.finishing || self.ack || self.write_closed)
    }
    /// All that it has not given yet is still in the system.
    #[cfg(unix)]
    fn reads_from_system(&self) -> bool {
        self.broken.is_none() && !self.opening() && self.socket.waits_for_peer()
    }
    fn owes(&self) -> bool {
        self.sent < self.output.len() || self.socket.unsent()
    }
    /// A write to report, or an end to send, waits for nothing but the connection to be up.
    fn due(&self) -> bool {
        (self.ack || (self.finishing && !self.write_closed)) && !self.opening()
    }
    /// As libuv, a write is tried at once: true when the kernel took all of it.
    fn write_now(&mut self) -> bool {
        if !self.opening() {
            self.failed = self.flush(0, &mut Vec::new()).err();
        }
        !self.ack
    }
    /// A socket destroyed right after its writes: Node gave them to the kernel when they were
    /// made, so what the kernel takes at once still reaches the peer.
    fn last_write(&mut self) {
        if !self.opening() && !self.write_closed && self.sent < self.output.len() {
            let _ = self.flush(0, &mut Vec::new());
        }
    }
    /// True once no TLS record is left waiting for the peer to read.
    fn sent_on(&mut self) -> Result<bool> {
        if !self.socket.unsent() {
            return Ok(true);
        }
        io_result(self.socket.flush())?;
        Ok(!self.socket.unsent())
    }
    fn finish(&mut self, id: u64, events: &mut Vec<Value>) -> Result<()> {
        if self.finishing && !self.write_closed && self.socket.close_notify() {
            shut_down(&self.socket).map_err(io_error)?;
            self.write_closed = true;
            events.push(json!({"id":id,"kind":"finish"}));
        }
        Ok(())
    }
    fn read(&mut self, id: u64, events: &mut Vec<Value>) -> Result<()> {
        self.more = false;
        if self.paused || self.read_closed || self.quiet {
            return Ok(());
        }
        if let Some(error) = self.broken.take() {
            return Err(error);
        }
        self.read_piece(id, events)
    }
    fn read_piece(&mut self, id: u64, events: &mut Vec<Value>) -> Result<()> {
        // As libuv: one piece, and the next one, or the end, only after the guest has had this one,
        // as it may refuse more. An abort drops what a server has not read, so the end of a
        // connection must not come together with its last bytes.
        let mut bytes = [0u8; READ_PIECE];
        let mut left = READ_PIECE;
        while left > 0 {
            match io_result(closed_is_end(self.socket.read(&mut bytes[..left]))) {
                Ok(None) => return Ok(()),
                Ok(Some(0)) if left == READ_PIECE => {
                    self.read_closed = true;
                    events.push(json!({"id":id,"kind":"end"}));
                    return Ok(());
                }
                Err(error) if left == READ_PIECE => return Err(error),
                // (an end is read again; an error is told only once)
                Ok(Some(0)) => return Ok(()),
                Err(error) => {
                    self.broken = Some(error);
                    return Ok(());
                }
                Ok(Some(size)) => {
                    events.push(json!({"id":id,"kind":"data","data":base64::engine::general_purpose::STANDARD.encode(&bytes[..size])}));
                    left -= size;
                    // a TLS socket gives a record at a time
                    if !self.socket.is_secure() && left > 0 {
                        return Ok(());
                    }
                }
            }
        }
        self.more = true;
        Ok(())
    }
    fn flush_or_error(&mut self, id: u64, events: &mut Vec<Value>) -> Result<()> {
        match self.failed.take() {
            Some(error) => Err(error),
            None => self.flush(id, events),
        }
    }
    fn poll(&mut self, id: u64, events: &mut Vec<Value>) -> Result<bool> {
        if !self.ready(id, events)? {
            return Ok(false);
        }
        // what the peer sent before it refused more is still delivered, ahead of the failure
        let flushed = self.flush_or_error(id, events);
        // (a peer that is gone sends no more, so nothing of it is for a later round)
        self.quiet &= flushed.is_ok();
        self.read(id, events)?;
        match flushed {
            // it comes after the last piece
            Err(error) if self.more => {
                self.failed = Some(error);
                return Ok(false);
            }
            flushed => flushed?,
        }
        Ok(self.read_closed && self.write_closed)
    }
}
/// End the writable side; a peer that is gone has ended it already (libuv overlooks this too).
fn shut_down(socket: &tls::Socket) -> std::io::Result<()> {
    if socket.is_shared() {
        return Ok(());
    }
    let Some(tcp) = socket.tcp() else {
        return Ok(());
    };
    match tcp.shutdown(Shutdown::Write) {
        Err(error) if error.kind() == std::io::ErrorKind::NotConnected => Ok(()),
        // a pipe has one direction, which ends when it is closed
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(libc::ENOTSOCK) => Ok(()),
        done => done,
    }
}
/// A TLS peer that closes without close_notify has still ended its data.
fn closed_is_end(read: std::io::Result<usize>) -> std::io::Result<usize> {
    match read {
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(0),
        read => read,
    }
}
fn io_result<T>(result: std::io::Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if retryable(&error) => Ok(None),
        Err(error) => Err(io_error(error)),
    }
}
fn write_result(result: std::io::Result<usize>) -> Result<Option<usize>> {
    match io_result(result)? {
        Some(0) => Err(fail("EPIPE", "TCP write returned zero")),
        value => Ok(value),
    }
}
fn retryable(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
    )
}
fn pending(error: &std::io::Error) -> bool {
    retryable(error) || error.raw_os_error() == Some(libc::ENOTCONN)
}
fn allocate_id(next: &mut u64, handles: usize) -> Result<u64> {
    if handles >= 4096 {
        return Err(fail("EMFILE", "TCP handle limit reached"));
    }
    *next = next
        .checked_add(1)
        .ok_or_else(|| fail("EMFILE", "TCP handle ids exhausted"))?;
    Ok(*next)
}
/// How long a server reads what a client still sends after the whole answer is out.
const LINGER: Duration = Duration::from_secs(2);
/// A connection the guest is done with, read on until the peer closes: closing it with bytes
/// unread would reset it, and the peer could lose the answer.
struct Lingering {
    socket: TcpStream,
    deadline: Instant,
}
impl Lingering {
    /// True while there is something to wait for.
    fn drain(&mut self) -> bool {
        let mut bytes = [0; 16384];
        for _ in 0..64 {
            match tls::pipe::receive(&self.socket, &mut bytes) {
                Ok(0) => return false,
                Ok(_) => {}
                Err(error) => return retryable(&error) && Instant::now() < self.deadline,
            }
        }
        Instant::now() < self.deadline
    }
}
#[derive(Default)]
struct Transport {
    next: u64,
    listeners: HashMap<u64, Listener>,
    connections: HashMap<u64, Connection>,
    /// These hold nothing open: they are read as long as something else keeps the poll going.
    lingering: Vec<Lingering>,
    /// The connections that the present round has not come to.
    round: std::collections::VecDeque<u64>,
    /// The guest has had something of this round, and those left in it are marked, see `quiet`.
    judged: bool,
    ready: crate::ready_order::ReadyOrder,
    datagrams: crate::udp_compat::Datagrams,
}
impl Transport {
    fn id(&mut self) -> Result<u64> {
        allocate_id(
            &mut self.next,
            self.listeners.len() + self.connections.len() + self.datagrams.len(),
        )
    }

    fn connection(&mut self, args: &Value) -> Result<&mut Connection> {
        self.connections
            .get_mut(&number(args, "id")?)
            .ok_or_else(|| fail("ERR_SOCKET_CLOSED", "TCP socket is closed"))
    }
    fn listen(&mut self, args: &Value) -> Result<Value> {
        let secure = match args.get("tls") {
            Some(options) => Some(tls::server_config(options).map_err(tls_error)?),
            None => None,
        };
        let (socket, address) = listening_socket(args)?;
        let id = self.id()?;
        self.listeners.insert(
            id,
            Listener {
                socket,
                secure,
                referenced: true,
                _path: crate::unix_socket::BoundPath::of(args["path"].as_str()),
            },
        );
        Ok(json!({"id":id,"address":address}))
    }
    fn add(&mut self, id: u64, connection: Connection) {
        if let Some(socket) = connection.socket.tcp() {
            self.ready.watch(id, socket, connection.connecting);
        }
        self.connections.insert(id, connection);
    }
    fn connect(&mut self, args: &Value) -> Result<Value> {
        let (tcp, refused) = client_socket(args)?;
        let mut connection = client_connection(args, tcp)?;
        connection.failed = refused;
        let id = self.id()?;
        self.add(id, connection);
        Ok(json!({"id":id}))
    }
    /// `net.Socket({ fd })`: a descriptor of this process, which the socket owns from now on.
    fn open(&mut self, args: &Value) -> Result<Value> {
        let mut connection = Connection::new(descriptor(args)?, false)?;
        connection.read_closed = !flag(args, "readable")?;
        connection.write_closed = !flag(args, "writable")?;
        let id = self.id()?;
        self.add(id, connection);
        Ok(json!({"id":id}))
    }
    /// The descriptor, for a child to use as one of its own. Null for one that carries TLS.
    #[cfg(unix)]
    fn lend(&mut self, args: &Value) -> Result<Value> {
        let connection = self.connection(args)?;
        let tls::Socket::Plain(tcp) = &connection.socket else {
            return Ok(Value::Null);
        };
        let blocking = flag(args, "blocking")?;
        crate::child_stdio::lend(tcp, blocking).map_err(io_error)
    }
    #[cfg(not(unix))]
    fn lend(&mut self, _: &Value) -> Result<Value> {
        Ok(Value::Null)
    }
    fn send(&mut self, args: &Value) -> Result<Value> {
        let bytes = decoded_write(args)?;
        self.send_bytes(args, bytes)
    }
    /// The bytes go out at once as far as the kernel takes them; the poll sends the rest, and
    /// reports the write or its failure.
    fn send_bytes(&mut self, args: &Value, bytes: Vec<u8>) -> Result<Value> {
        let connection = self.connection(args)?;
        if connection.write_closed {
            return Err(fail("EPIPE", "TCP writable side is closed"));
        }
        if connection.ack {
            return Err(fail("ERR_TCP_WRITE_PENDING", "TCP write already pending"));
        }
        connection.output = bytes;
        connection.sent = 0;
        connection.ack = true;
        Ok(Value::Bool(connection.write_now()))
    }
    /// Whether the peer has closed or sent something nobody asked for: an idle connection that
    /// can carry no further request.
    fn spent(&mut self, args: &Value) -> Result<Value> {
        let Some(connection) = self.connections.get_mut(&number(args, "id")?) else {
            return Ok(Value::Bool(true));
        };
        let quiet = connection.socket.is_quiet();
        Ok(Value::Bool(connection.read_closed || !quiet))
    }
    /// TLS over a stream of the guest: `feed` brings what it reads, and `step` gives the events and
    /// what to write, whose end `written` tells.
    fn over(&mut self, args: &Value) -> Result<Value> {
        let connection = secured_over(&args["tls"], tls::Wire::of_stream())?;
        let id = self.id()?;
        self.connections.insert(id, connection);
        Ok(json!({"id":id}))
    }
    fn wire(&mut self, args: &Value) -> Result<&mut tls::Wire> {
        self.connection(args)?.socket.wire().ok_or_else(invalid)
    }
    fn feed(&mut self, args: &Value, bytes: &[u8]) -> Result<Value> {
        self.wire(args)?.feed(bytes);
        Ok(Value::Null)
    }
    fn feed_end(&mut self, args: &Value) -> Result<Value> {
        self.wire(args)?.end();
        Ok(Value::Null)
    }
    fn written(&mut self, args: &Value) -> Result<Value> {
        self.wire(args)?.written();
        Ok(Value::Null)
    }
    fn step(&mut self, args: &Value) -> Result<Value> {
        let mut events = Vec::new();
        self.poll_connection(number(args, "id")?, &mut events);
        Ok(Value::Array(events))
    }
    /// The guest's answer to a `hello`.
    fn choose(&mut self, args: &Value) -> Result<Value> {
        let id = number(args, "id")?;
        self.connection(args)?;
        if let Some(mut connection) = self.connections.remove(&id) {
            connection.socket = connection.socket.chosen(&args["tls"]).map_err(tls_error)?;
            self.connections.insert(id, connection);
        }
        Ok(Value::Null)
    }
    /// `tls.connect({ socket })` and `new tls.TLSSocket(socket)`: a plain connection goes on as one
    /// end of a TLS one, with what the guest had read of it already.
    fn wrap(&mut self, args: &Value, ahead: &[u8]) -> Result<Value> {
        let id = number(args, "id")?;
        if !self.connection(args)?.is_plain_and_idle() {
            return Err(fail(
                "ERR_TLS_UNSUPPORTED_OPTION",
                "TLS option socket is not supported for a socket that still writes, or has ended",
            ));
        }
        let plain = self.connections.remove(&id);
        if let Some(tls::Socket::Plain(tcp)) = plain.map(|connection| connection.socket) {
            let mut wire = tls::Wire::from(tcp);
            wire.feed(ahead);
            self.connections
                .insert(id, secured_over(&args["tls"], wire)?);
        }
        Ok(Value::Null)
    }
    /// The guest lets a held connection go on.
    fn proceed(&mut self, args: &Value) -> Result<Value> {
        self.connection(args)?.held = false;
        Ok(Value::Null)
    }
    /// `exportKeyingMaterial`: null where there is no session.
    fn export(&mut self, args: &Value) -> Result<Value> {
        let engine = base64::engine::general_purpose::STANDARD;
        let length = usize::try_from(number(args, "length")?).map_err(|_| invalid())?;
        let label = args["label"].as_str().ok_or_else(invalid)?;
        let context = args["context"].as_str().map(|text| engine.decode(text));
        let context = context.transpose().map_err(|_| invalid())?;
        let socket = &self.connection(args)?.socket;
        let made = socket.keying_material(length, label, context.as_deref());
        Ok(made.map(|bytes| engine.encode(bytes)).into())
    }
    /// `addContext` / `setSecureContext` on a listening `tls.Server`.
    fn secure(&mut self, args: &Value) -> Result<Value> {
        let settings = tls::server_config(&args["tls"]).map_err(tls_error)?;
        let id = number(args, "id")?;
        let listener = self.listeners.get_mut(&id).ok_or_else(invalid)?;
        listener.secure = Some(settings);
        Ok(Value::Null)
    }
    fn end(&mut self, args: &Value) -> Result<Value> {
        self.connection(args)?.finishing = true;
        Ok(Value::Null)
    }
    /// The end of a connection that has nothing else to send, before the next poll.
    fn send_off(&mut self, args: &Value) -> Result<Value> {
        let id = number(args, "id")?;
        let connection = self.connection(args)?;
        let mut events = Vec::new();
        if connection.due() && !connection.owes() {
            connection.flush(id, &mut events)?;
        }
        Ok(events.into())
    }
    fn pause(&mut self, args: &Value) -> Result<Value> {
        let paused = flag(args, "enabled")?;
        self.connection(args)?.paused = paused;
        Ok(Value::Null)
    }
    fn nodelay(&mut self, args: &Value) -> Result<Value> {
        let enabled = flag(args, "enabled")?;
        if let Some(tcp) = self.connection(args)?.socket.tcp() {
            crate::unix_socket::set_nodelay(tcp, enabled).map_err(io_error)?;
        }
        Ok(Value::Null)
    }
    fn keepalive(&mut self, args: &Value) -> Result<Value> {
        let enabled = flag(args, "enabled")?;
        let delay = u32::try_from(number(args, "delay")?).map_err(|_| invalid())?;
        let tcp = self.connection(args)?.socket.tcp();
        if let Some(tcp) = tcp.filter(|tcp: &&TcpStream| !crate::unix_socket::is_unix(*tcp)) {
            set_keepalive(tcp, enabled, delay)?;
        }
        Ok(Value::Null)
    }
    fn reference(&mut self, args: &Value) -> Result<Value> {
        let id = number(args, "id")?;
        let enabled = flag(args, "enabled")?;
        if let Some(listener) = self.listeners.get_mut(&id) {
            listener.referenced = enabled;
            return Ok(Value::Null);
        }
        if self.datagrams.reference(id, enabled) {
            return Ok(Value::Null);
        }
        self.connection(args)?.referenced = enabled;
        Ok(Value::Null)
    }
    /// `socket.resetAndDestroy()`: the close that follows sends a RST.
    fn reset_on_close(&mut self, args: &Value) -> Result<Value> {
        let socket = self.connection(args)?.tcp()?;
        if crate::unix_socket::is_unix(socket) {
            return Err(fail(
                "ERR_INVALID_HANDLE_TYPE",
                "This handle type cannot be sent",
            ));
        }
        crate::socket_reset::arm(socket).map_err(io_error)?;
        Ok(Value::Null)
    }
    fn close(&mut self, args: &Value) -> Result<Value> {
        let id = number(args, "id")?;
        self.listeners.remove(&id);
        if let Some(mut connection) = self.connections.remove(&id) {
            connection.last_write();
            if args["linger"] == true {
                self.lingering.extend(lingering(connection));
            }
        }
        self.datagrams.close(id);
        Ok(Value::Null)
    }
    /// node:dgram's operations. Only `bind` makes a handle, so only it needs a free id.
    fn datagram(&mut self, args: &Value, bytes: &[u8]) -> Value {
        if args["op"] != "bind" {
            return self.datagrams.call(0, args, bytes);
        }
        match self.id() {
            Ok(id) => self.datagrams.call(id, args, bytes),
            Err(_) => crate::udp_compat::too_many(),
        }
    }
    /// One new connection: as in Node, the next one comes in the next round, after all else that is
    /// ready by then.
    fn accept(&mut self, server: u64, events: &mut Vec<Value>) -> Result<()> {
        match io_result(crate::unix_socket::accept(&self.listeners[&server].socket))? {
            Some(socket) => self.accepted(server, socket, events),
            None => Ok(()),
        }
    }
    fn accepted(&mut self, server: u64, socket: TcpStream, events: &mut Vec<Value>) -> Result<()> {
        let address = connection_address(&socket)?;
        let connection = match self.listeners[&server].secure.clone() {
            Some(listening) => accepted_secure(listening, socket)?,
            None => Connection::new(socket, false)?,
        };
        let id = self.id()?;
        self.add(id, connection);
        events.push(json!({"kind":"accept","server":server,"id":id,"address":address}));
        Ok(())
    }
    /// One step of a round: the new connections, then one connection at a time, up to the first
    /// that has something to tell. As with Node's callbacks, what the guest does about it comes
    /// before anything is read from or written to the connections after it.
    fn poll(&mut self, args: &Value) -> Result<Value> {
        let mut events = Vec::new();
        if args["next"] != true {
            self.begin_round(&mut events);
        }
        while events.is_empty() {
            let Some(id) = self.round.pop_front() else {
                self.datagrams.poll(&mut events);
                return Ok(json!({"events":events,"more":false}));
            };
            self.poll_connection(id, &mut events);
        }
        if !std::mem::replace(&mut self.judged, true) {
            self.leave_out_quiet();
        }
        Ok(json!({"events":events,"more":true}))
    }
    /// Before the guest does anything in this round: the connections for which nothing has come yet read
    /// nothing in it. What a peer in this same process sends from now on is for the next one, after all else
    /// that is ready by then.
    #[cfg(unix)]
    fn leave_out_quiet(&mut self) {
        let waiting = |id: &u64| self.connections[id].reads_from_system();
        let asked: Vec<u64> = self.round.iter().copied().filter(waiting).collect();
        let descriptor = |id: &u64| {
            let tcp = self.connections[id].socket.tcp()?;
            Some(std::os::fd::AsRawFd::as_raw_fd(tcp))
        };
        let mut polled: Vec<_> = asked
            .iter()
            .map(|id| libc::pollfd {
                fd: descriptor(id).unwrap_or(-1),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // SAFETY: the vector is valid for its length, and its descriptors are open.
        let count = unsafe { libc::poll(polled.as_mut_ptr(), polled.len() as libc::nfds_t, 0) };
        if count < 0 {
            return;
        }
        for (id, _) in (asked.iter().zip(&polled)).filter(|(_, polled)| polled.revents == 0) {
            if let Some(connection) = self.connections.get_mut(id) {
                connection.quiet = true;
            }
        }
    }
    #[cfg(not(unix))]
    fn leave_out_quiet(&mut self) {}
    fn begin_round(&mut self, events: &mut Vec<Value>) {
        // the order in which something came for them, then the rest in the order in which they were
        // opened, and none that this round accepts
        // (the guest steps through the ones over its streams itself)
        let polled = self.connections.iter();
        let polled = polled.filter(|(_, connection)| connection.socket.tcp().is_some());
        let mut rest = polled.map(|(id, _)| *id).collect::<BTreeSet<_>>();
        self.round = self.ready.take().into();
        self.round.retain(|id| rest.remove(id));
        self.round.extend(rest);
        for connection in self.connections.values_mut() {
            connection.pieces = 0;
            // what comes right behind the start of a connection is for the next round too
            connection.quiet = connection.connecting;
        }
        self.judged = false;
        self.lingering.retain_mut(Lingering::drain);
        for server in self.listeners.keys().copied().collect::<BTreeSet<_>>() {
            accept_completed(server, self.accept(server, events), events);
        }
    }
    fn poll_connection(&mut self, id: u64, events: &mut Vec<Value>) {
        let Some(connection) = self.connections.get_mut(&id) else {
            return;
        };
        let polled = connection.poll(id, events);
        // also the alert that says why it failed
        if let Some(bytes) = connection.socket.wire().and_then(tls::Wire::outgoing) {
            events.push(json!({"id":id,"kind":"wire","data":base64::engine::general_purpose::STANDARD.encode(bytes)}));
        }
        match polled {
            Ok(false) => {
                let more =
                    std::mem::take(&mut connection.more) && connection.socket.tcp().is_some();
                if more && connection.pieces < ROUND_PIECES {
                    connection.pieces += 1;
                    self.round.push_front(id);
                }
            }
            Ok(true) => {
                self.connections.remove(&id);
                events.push(json!({"id":id,"kind":"closed"}));
            }
            Err(error) => {
                self.connections.remove(&id);
                events.push(json!({"id":id,"kind":"error","error":error_value(error)}));
            }
        }
    }
    fn referenced(&self) -> bool {
        self.listeners.values().any(|h| h.referenced)
            || self.connections.values().any(Connection::holds_open)
            || self.datagrams.referenced()
    }
    fn is_empty(&self) -> bool {
        self.listeners.is_empty() && self.connections.is_empty() && self.datagrams.is_empty()
    }
    fn clear(&mut self) -> Result<Value> {
        self.listeners.clear();
        self.connections.clear();
        self.lingering.clear();
        self.round.clear();
        self.ready = Default::default();
        self.datagrams.clear();
        Ok(Value::Null)
    }
}
fn wrong_descriptor(kind: &str) -> Failure {
    fail(
        "ERR_INVALID_FD_TYPE",
        format!("Unsupported fd type: {kind}"),
    )
}
/// Node's sockets take an open pipe, socket or terminal, and no file.
#[cfg(unix)]
fn check_descriptor(fd: i32) -> Result<()> {
    // SAFETY: stat is plain numbers, filled by the call, which refuses a bad descriptor.
    let mode = unsafe {
        let mut stat: libc::stat = std::mem::zeroed();
        if crate::stdio_fds::is_closed(fd.into()) || libc::fstat(fd, &mut stat) != 0 {
            return Err(wrong_descriptor("UNKNOWN"));
        }
        stat.st_mode & libc::S_IFMT
    };
    // SAFETY: isatty takes any descriptor.
    let terminal = || unsafe { libc::isatty(fd) == 1 };
    if mode == libc::S_IFIFO || mode == libc::S_IFSOCK || terminal() {
        return Ok(());
    }
    Err(wrong_descriptor("FILE"))
}
#[cfg(unix)]
fn descriptor(args: &Value) -> Result<tls::Socket> {
    use std::os::fd::FromRawFd;
    let fd = i32::try_from(number(args, "fd")?).map_err(|_| invalid())?;
    check_descriptor(fd)?;
    if crate::stdio_fds::is_stdio(fd.into()) {
        let stdio = crate::stdio_fds::Stdio::open(fd).map_err(io_error)?;
        return Ok(tls::Socket::Stdio(stdio));
    }
    // SAFETY: the descriptor is open, and as in Node its owner gives it up to the socket.
    Ok(unsafe { TcpStream::from_raw_fd(fd) }.into())
}
#[cfg(not(unix))]
fn descriptor(_: &Value) -> Result<tls::Socket> {
    Err(wrong_descriptor("UNKNOWN"))
}
/// Only an answer that is complete is worth waiting for, and only while the peer may still send.
fn lingering(connection: Connection) -> Option<Lingering> {
    let ended = connection.write_closed && !connection.read_closed;
    let tcp = connection.socket.tcp().filter(|_| ended)?;
    Some(Lingering {
        socket: tcp.try_clone().ok()?,
        deadline: Instant::now() + LINGER,
    })
}
/// A socket whose connect is on its way, or was refused already.
type Dialed = (TcpStream, Option<Failure>);
fn client_socket(args: &Value) -> Result<Dialed> {
    if let Some(path) = args["path"].as_str() {
        let socket = crate::unix_socket::connect(path).map_err(io_error)?;
        return Ok((socket, None));
    }
    let address = socket_address(args)?;
    connect_socket(address, local_address(args, address).map_err(bind_error)?)
}
fn bind_error(error: std::io::Error) -> Failure {
    Failure {
        connect: Some(("bind", None)),
        ..io_error(error)
    }
}
fn client_connection(args: &Value, tcp: TcpStream) -> Result<Connection> {
    match args.get("tls") {
        Some(options) => secure_connection(options, tcp),
        None => Connection::new(tcp, true),
    }
}
fn secure_connection(options: &Value, tcp: TcpStream) -> Result<Connection> {
    tcp.set_nonblocking(true).map_err(io_error)?;
    let mut connection = secured_over(options, tcp.into())?;
    connection.connecting = true;
    Ok(connection)
}
/// Either end of TLS over a connection that is there. A client judges the server, unless the guest
/// says that it does so itself.
fn secured_over(options: &Value, wire: tls::Wire) -> Result<Connection> {
    let (socket, judge) = if options["isServer"] == true {
        (tls::Socket::serving(options, wire), None)
    } else {
        let (socket, judge) = tls::connecting(options, wire).map_err(tls_error)?;
        (Ok(socket), Some(judge))
    };
    let mut connection = Connection::new(socket.map_err(tls_error)?, false)?;
    connection.handshaking = true;
    connection.judge = judge.filter(|_| options["unjudged"] != true);
    connection.held = options["waits"] == true;
    Ok(connection)
}
fn accepted_secure(
    listening: std::sync::Arc<tls::Listening>,
    tcp: TcpStream,
) -> Result<Connection> {
    let socket = tls::Socket::accepted(listening, tcp.into()).map_err(tls_error)?;
    let mut connection = Connection::new(socket, false)?;
    connection.handshaking = true;
    connection.held = true;
    Ok(connection)
}
fn accept_completed(server: u64, result: Result<()>, events: &mut Vec<Value>) {
    if let Err(error) = result {
        events.push(json!({"kind":"serverError","server":server,"error":error_value(error)}));
    }
}
thread_local! {
    static TRANSPORT: RefCell<Transport> = RefCell::new(Transport::default());
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static REFERENCED: Cell<bool> = const { Cell::new(false) };
}
type Operation = fn(&mut Transport, &Value) -> Result<Value>;
const OPERATIONS: &[(&str, Operation)] = &[
    ("listen", Transport::listen),
    ("connect", Transport::connect),
    ("open", Transport::open),
    ("send", Transport::send),
    ("proceed", Transport::proceed),
    ("export", Transport::export),
    ("spent", Transport::spent),
    ("over", Transport::over),
    ("feedEnd", Transport::feed_end),
    ("written", Transport::written),
    ("step", Transport::step),
    ("choose", Transport::choose),
    ("secure", Transport::secure),
    ("context", |_, args| {
        tls::check_context(args)
            .map(|()| Value::Null)
            .map_err(tls_error)
    }),
    ("end", Transport::end),
    ("sendOff", Transport::send_off),
    ("pause", Transport::pause),
    ("lend", Transport::lend),
    ("setNoDelay", Transport::nodelay),
    ("setKeepAlive", Transport::keepalive),
    ("ref", Transport::reference),
    ("close", Transport::close),
    ("resetOnClose", Transport::reset_on_close),
    ("poll", Transport::poll),
    ("reset", |table, _| table.clear()),
];
fn operation(name: &str, args: &Value) -> Result<Value> {
    let (_, handler) = OPERATIONS
        .iter()
        .find(|(key, _)| *key == name)
        .ok_or_else(|| fail("ERR_TCP_UNSUPPORTED_OPERATION", "Unsupported TCP operation"))?;
    TRANSPORT.with(|table| {
        let mut table = table.borrow_mut();
        let result = handler(&mut table, args);
        note_activity(&table);
        let idle = matches!(&result, Ok(step) if step["events"] == json!([]));
        crate::io_wait::after(name, idle);
        result
    })
}
fn note_activity(table: &Transport) {
    ACTIVE.set(!table.is_empty());
    REFERENCED.set(table.referenced());
}
pub fn has_pending_io() -> bool {
    ACTIVE.get()
}
pub fn has_referenced_io() -> bool {
    REFERENCED.get()
}
pub fn reset() {
    if has_pending_io() {
        let _ = operation("reset", &Value::Null);
    }
}
pub fn native_tcp(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let name = args.get(0).to_rust_string_lossy(scope);
    let encoded = args.get(1).to_rust_string_lossy(scope);
    let value = match crate::node_compat::bytes(args.get(2)) {
        Some(bytes) => sent(&name, &encoded, bytes),
        None => response(&name, &encoded),
    };
    rv.set(v8::String::new(scope, &value.to_string()).unwrap().into());
}
/// `__ttDatagram(args, bytes)`: an operation of `udp_compat`, with the bytes that `send` sends.
pub fn native_datagram(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let encoded = args.get(0).to_rust_string_lossy(scope);
    let bytes = crate::node_compat::bytes(args.get(1)).unwrap_or_default();
    let parsed = serde_json::from_str(&encoded).unwrap_or(Value::Null);
    let value = TRANSPORT.with(|table| {
        let mut table = table.borrow_mut();
        let value = table.datagram(&parsed, &bytes);
        note_activity(&table);
        crate::io_wait::stir();
        value
    });
    rv.set(v8::String::new(scope, &value.to_string()).unwrap().into());
}
/// `__ttDatagramPayload(number)`: the bytes of a message of the last poll.
pub fn native_datagram_payload(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let number = args.get(0).uint32_value(scope).unwrap_or(0) as usize;
    let bytes = TRANSPORT.with(|table| table.borrow_mut().datagrams.payload(number));
    crate::node_compat::return_bytes(scope, &mut rv, bytes);
}
/// `__ttTcp(name, args, bytes)`: a write, or what a stream has read, whose bytes come as they are.
fn sent(name: &str, encoded: &str, bytes: Vec<u8>) -> Value {
    crate::io_wait::stir();
    let result = parsed(encoded).and_then(|args| {
        TRANSPORT.with(|table| {
            let mut table = table.borrow_mut();
            match name {
                "wrap" => table.wrap(&args, &bytes),
                "feed" => table.feed(&args, &bytes),
                _ => table.send_bytes(&args, bytes),
            }
        })
    });
    answer(result)
}
/// TLS belongs to the Node environment, whatever the guest makes of its own checks.
fn parsed(encoded: &str) -> Result<Value> {
    let args: Value = serde_json::from_str(encoded).map_err(|_| invalid())?;
    if args.get("tls").is_some() && !crate::runner::node_https_allowed() {
        return Err(fail(
            "ERR_HTTPS_NODE_ENV_ONLY",
            "HTTPS clients require the Node test environment",
        ));
    }
    Ok(args)
}
fn response(name: &str, encoded: &str) -> Value {
    answer(parsed(encoded).and_then(|args| operation(name, &args)))
}
fn answer(result: Result<Value>) -> Value {
    match result {
        Ok(value) => json!({"value":value}),
        Err(error) => json!({"error":error_value(error)}),
    }
}
#[cfg(unix)]
pub fn descriptors() -> Vec<libc::pollfd> {
    use std::os::fd::AsRawFd;
    if !has_pending_io() {
        return Vec::new();
    }
    TRANSPORT.with(|table| {
        let table = table.borrow();
        let mut descriptors = Vec::new();
        for listener in table.listeners.values() {
            descriptors.push(libc::pollfd {
                fd: listener.socket.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
        // one that is paused would end every wait at once after its peer has gone
        let wanted = |connection: &&Connection| interests(connection) != 0;
        for connection in table.connections.values().filter(wanted) {
            let Some(tcp) = connection.socket.tcp() else {
                continue;
            };
            descriptors.push(libc::pollfd {
                fd: tcp.as_raw_fd(),
                events: interests(connection),
                revents: 0,
            });
        }
        descriptors.extend(table.datagrams.descriptors());
        descriptors
    })
}
#[cfg(unix)]
fn interests(connection: &Connection) -> i16 {
    let mut flags = 0;
    if !connection.read_closed && !connection.paused {
        flags |= libc::POLLIN;
    }
    if connection.connecting || connection.owes() || connection.due() {
        flags |= libc::POLLOUT;
    }
    flags
}
#[cfg(unix)]
fn socket_option(
    socket: &TcpStream,
    level: libc::c_int,
    name: libc::c_int,
    value: libc::c_int,
) -> Result<()> {
    use std::os::fd::AsRawFd;
    // The descriptor and integer option remain owned and live throughout setsockopt.
    let result = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            level,
            name,
            (&value as *const libc::c_int).cast(),
            std::mem::size_of_val(&value) as _,
        )
    };
    syscall(result).map_err(io_error)
}
#[cfg(unix)]
fn set_keepalive(socket: &TcpStream, enabled: bool, delay: u32) -> Result<()> {
    socket_option(
        socket,
        libc::SOL_SOCKET,
        libc::SO_KEEPALIVE,
        i32::from(enabled),
    )?;
    if enabled && delay > 0 {
        keepalive_delay(socket, (delay / 1000).max(1) as i32)?;
    }
    Ok(())
}
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn keepalive_delay(socket: &TcpStream, seconds: i32) -> Result<()> {
    socket_option(socket, libc::IPPROTO_TCP, libc::TCP_KEEPALIVE, seconds)
}
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios"))))]
fn keepalive_delay(socket: &TcpStream, seconds: i32) -> Result<()> {
    socket_option(socket, libc::IPPROTO_TCP, libc::TCP_KEEPIDLE, seconds)
}
#[cfg(not(unix))]
fn set_keepalive(_: &TcpStream, _: bool, _: u32) -> Result<()> {
    Err(fail(
        "ERR_TCP_UNSUPPORTED_OPTION",
        "TCP keepalive is unsupported on this target",
    ))
}

#[cfg(unix)]
fn connect_socket(address: SocketAddr, local: Option<SocketAddr>) -> Result<Dialed> {
    use std::os::fd::AsRawFd;
    let socket = stream_socket(address)?;
    if let Some(local) = local {
        socket_option(&socket, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1)?;
        syscall(raw_bind(socket.as_raw_fd(), local)).map_err(bind_error)?;
    }
    let result = syscall(raw_connect(socket.as_raw_fd(), address));
    complete_connect(socket, result)
}
/// As libuv: a refusal is always reported later, and every other failure at once.
#[cfg(unix)]
fn complete_connect(socket: TcpStream, result: std::io::Result<()>) -> Result<Dialed> {
    match result {
        Ok(()) => Ok((socket, None)),
        Err(error) if error.raw_os_error() == Some(libc::EINPROGRESS) || retryable(&error) => {
            Ok((socket, None))
        }
        Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
            Ok((socket, Some(io_error(error))))
        }
        Err(error) => Err(Failure {
            connect: Some(("connect", socket.local_addr().ok())),
            ..io_error(error)
        }),
    }
}
/// `listen` on any address of the host. An IPv6 one takes IPv4 clients too, whatever the system's
/// default is, unless the guest asks for IPv6 only.
#[cfg(unix)]
fn bind_listener(address: SocketAddr, ipv6_only: bool) -> Result<TcpListener> {
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
    let socket = stream_socket(address)?;
    socket_option(&socket, libc::SOL_SOCKET, libc::SO_REUSEADDR, 1)?;
    if address.is_ipv6() {
        let only = i32::from(ipv6_only);
        socket_option(&socket, libc::IPPROTO_IPV6, libc::IPV6_V6ONLY, only)?;
    }
    syscall(raw_bind(socket.as_raw_fd(), address)).map_err(io_error)?;
    // SAFETY: the descriptor is open, and its new owner is the only one.
    let listener = unsafe { TcpListener::from_raw_fd(socket.into_raw_fd()) };
    // SAFETY: the listener owns the descriptor through the call.
    syscall(unsafe { libc::listen(listener.as_raw_fd(), libc::SOMAXCONN) }).map_err(io_error)?;
    Ok(listener)
}
#[cfg(not(unix))]
fn bind_listener(address: SocketAddr, ipv6_only: bool) -> Result<TcpListener> {
    if ipv6_only && address.is_ipv6() {
        return Err(fail(
            "ERR_TCP_UNSUPPORTED_OPTION",
            "TCP ipv6Only is unsupported on this target",
        ));
    }
    TcpListener::bind(address).map_err(io_error)
}
#[cfg(unix)]
fn syscall(result: libc::c_int) -> std::io::Result<()> {
    if result < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
#[cfg(unix)]
fn cloexec(fd: libc::c_int) -> Result<()> {
    // Owned TCP descriptors must not leak through child-process exec.
    syscall(unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) }).map_err(io_error)
}
#[cfg(unix)]
fn owned_socket(family: libc::c_int) -> Result<TcpStream> {
    use std::os::fd::FromRawFd;
    let fd = unsafe { libc::socket(family, libc::SOCK_STREAM, 0) };
    syscall(fd).map_err(io_error)?;
    // Ownership transfers immediately so configuration failures close the descriptor.
    Ok(unsafe { TcpStream::from_raw_fd(fd) })
}
#[cfg(unix)]
fn stream_socket(address: SocketAddr) -> Result<TcpStream> {
    use std::os::fd::AsRawFd;
    let family = if address.is_ipv4() {
        libc::AF_INET
    } else {
        libc::AF_INET6
    };
    let socket = owned_socket(family)?;
    cloexec(socket.as_raw_fd())?;
    socket.set_nonblocking(true).map_err(io_error)?;
    Ok(socket)
}

#[cfg(unix)]
fn raw_bind(fd: libc::c_int, address: SocketAddr) -> libc::c_int {
    with_raw_address(address, |raw, length| unsafe {
        libc::bind(fd, raw, length)
    })
}
#[cfg(unix)]
fn raw_connect(fd: libc::c_int, address: SocketAddr) -> libc::c_int {
    with_raw_address(address, |raw, length| unsafe {
        libc::connect(fd, raw, length)
    })
}
/// Gives `call` the system's form of `address`, which lives for that call.
#[cfg(unix)]
pub(crate) fn with_raw_address<T>(
    address: SocketAddr,
    call: impl FnOnce(*const libc::sockaddr, libc::socklen_t) -> T,
) -> T {
    match address {
        SocketAddr::V4(address) => {
            // Zero initializes the platform padding; sockaddr lengths are supplied explicitly.
            let mut raw: libc::sockaddr_in = unsafe { std::mem::zeroed() };
            raw.sin_family = libc::AF_INET as _;
            raw.sin_port = address.port().to_be();
            raw.sin_addr.s_addr = u32::from_ne_bytes(address.ip().octets());
            #[cfg(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd",
                target_os = "dragonfly"
            ))]
            {
                raw.sin_len = std::mem::size_of_val(&raw) as _;
            }
            call(
                (&raw as *const libc::sockaddr_in).cast(),
                std::mem::size_of_val(&raw) as _,
            )
        }
        SocketAddr::V6(address) => {
            let mut raw: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
            raw.sin6_family = libc::AF_INET6 as _;
            raw.sin6_port = address.port().to_be();
            raw.sin6_addr.s6_addr = address.ip().octets();
            raw.sin6_scope_id = address.scope_id();
            #[cfg(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd",
                target_os = "dragonfly"
            ))]
            {
                raw.sin6_len = std::mem::size_of_val(&raw) as _;
            }
            call(
                (&raw as *const libc::sockaddr_in6).cast(),
                std::mem::size_of_val(&raw) as _,
            )
        }
    }
}
#[cfg(not(unix))]
fn connect_socket(address: SocketAddr, local: Option<SocketAddr>) -> Result<Dialed> {
    if local.is_some() {
        return Err(fail(
            "ERR_TCP_UNSUPPORTED_OPTION",
            "TCP localAddress is unsupported on this target",
        ));
    }
    TcpStream::connect_timeout(&address, Duration::from_millis(250))
        .map(|socket| (socket, None))
        .map_err(io_error)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    fn args(id: u64) -> Value {
        json!({"id":id})
    }
    /// The port is free, so a test on another thread may have it for a moment.
    fn can_listen_again(address: SocketAddr) -> bool {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while TcpListener::bind(address).is_err() {
            if std::time::Instant::now() > end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }
    /// An address that refuses connections. The socket is bound but does not listen, and it keeps
    /// the port, so no other test can listen there in the meantime.
    fn refusing_address() -> (TcpStream, SocketAddr) {
        use std::os::fd::AsRawFd;
        let any = SocketAddr::from(([127, 0, 0, 1], 0));
        let socket = stream_socket(any).unwrap();
        syscall(raw_bind(socket.as_raw_fd(), any)).unwrap();
        let address = socket.local_addr().unwrap();
        (socket, address)
    }
    fn pair(table: &mut Transport, host: &str) -> (u64, u64, u64) {
        let listening = table.listen(&json!({"host":host,"port":0})).unwrap();
        let server = listening["id"].as_u64().unwrap();
        let client = table
            .connect(&json!({"host":host,"port":listening["address"]["port"]}))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let events = until(table, |events| {
            events.iter().any(|e| e["kind"] == "accept")
                && events.iter().any(|e| e["kind"] == "connect")
        });
        let peer = events.iter().find(|e| e["kind"] == "accept").unwrap()["id"]
            .as_u64()
            .unwrap();
        (server, client, peer)
    }
    /// All steps of one round, and the batches they gave.
    fn steps(table: &mut Transport) -> Vec<Vec<Value>> {
        let mut batches = Vec::new();
        loop {
            let step = table.poll(&json!({"next":!batches.is_empty()})).unwrap();
            batches.push(step["events"].as_array().unwrap().clone());
            if step["more"] == false {
                return batches;
            }
        }
    }
    fn round(table: &mut Transport) -> Vec<Value> {
        steps(table).concat()
    }
    #[test]
    fn a_connection_closed_in_its_handshake_is_closed_for_the_peer() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut table = Transport::default();
        let tls = json!({"servername":"localhost"});
        let id = table
            .connect(&json!({"host":"127.0.0.1","port":port,"tls":tls}))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        round(&mut table);
        table.close(&args(id)).unwrap();
        let mut hello = Vec::new();
        peer.read_to_end(&mut hello).unwrap();
        assert!(table.connections.is_empty());
    }
    #[test]
    fn a_step_leaves_the_connections_after_it_alone() {
        let mut table = Transport::default();
        let (_, first, first_peer) = pair(&mut table, "127.0.0.1");
        let (_, second, second_peer) = pair(&mut table, "127.0.0.1");
        write(&mut table, first_peer, b"one");
        write(&mut table, second_peer, b"two");
        std::thread::sleep(Duration::from_millis(20));
        let batches = steps(&mut table);
        let of = |id: u64| batches.iter().position(|b| !data(b, id).is_empty());
        assert!(of(first).unwrap() < of(second).unwrap(), "{batches:?}");
        assert!(batches
            .iter()
            .all(|b| b.iter().all(|e| e["id"] == b[0]["id"])));
        // one that is closed between two steps is passed over
        write(&mut table, first_peer, b"one");
        write(&mut table, second_peer, b"two");
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(table.poll(&Value::Null).unwrap()["more"], true);
        table.close(&json!({"id":second})).unwrap();
        while table.poll(&json!({"next":true})).unwrap()["more"] == true {}
        assert!(table.round.is_empty());
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn the_connection_whose_data_came_first_is_read_first() {
        let mut table = Transport::default();
        let (_, first, first_peer) = pair(&mut table, "127.0.0.1");
        let (_, second, second_peer) = pair(&mut table, "127.0.0.1");
        for order in [[first, second], [second, first], [first, second]] {
            round(&mut table);
            for id in order {
                write(&mut table, id, b"request");
                std::thread::sleep(Duration::from_millis(5));
            }
            let events = round(&mut table);
            let data = events.iter().filter(|event| event["kind"] == "data");
            let seen = data.map(|event| event["id"].as_u64().unwrap());
            let peer = |id: u64| if id == first { first_peer } else { second_peer };
            assert_eq!(seen.collect::<Vec<_>>(), order.map(peer));
        }
    }
    fn until(table: &mut Transport, ready: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut events = Vec::new();
        loop {
            events.extend(round(table));
            if ready(&events) {
                return events;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "TCP events: {events:?}"
            );
            std::thread::yield_now();
        }
    }
    /// True when the kernel took all of it at once; otherwise a `write` event follows.
    fn write(table: &mut Transport, id: u64, bytes: &[u8]) -> bool {
        table
            .send(&json!({"id":id,"data":base64::engine::general_purpose::STANDARD.encode(bytes)}))
            .unwrap()
            == true
    }
    fn data(events: &[Value], id: u64) -> Vec<u8> {
        events
            .iter()
            .filter(|e| e["id"] == id && e["kind"] == "data")
            .flat_map(|e| {
                base64::engine::general_purpose::STANDARD
                    .decode(e["data"].as_str().unwrap())
                    .unwrap()
            })
            .collect()
    }
    #[test]
    fn native_bytes_options_pause_half_close_and_addresses() {
        for host in ["127.0.0.1", "::1"] {
            let mut table = Transport::default();
            let (server, client, peer) = pair(&mut table, host);
            assert!(table.referenced());
            use std::os::fd::AsRawFd;
            let flags = unsafe {
                libc::fcntl(
                    table.connections[&client].tcp().unwrap().as_raw_fd(),
                    libc::F_GETFD,
                )
            };
            assert_ne!(flags & libc::FD_CLOEXEC, 0);
            for enabled in [false, true] {
                table
                    .keepalive(&json!({"id":client,"enabled":enabled,"delay":2000}))
                    .unwrap();
                let mut value: libc::c_int = -1;
                let mut length = std::mem::size_of_val(&value) as libc::socklen_t;
                let result = unsafe {
                    libc::getsockopt(
                        table.connections[&client].tcp().unwrap().as_raw_fd(),
                        libc::SOL_SOCKET,
                        libc::SO_KEEPALIVE,
                        (&mut value as *mut libc::c_int).cast(),
                        &mut length,
                    )
                };
                assert_eq!(result, 0);
                assert_eq!(value != 0, enabled);
            }
            for enabled in [false, true] {
                table
                    .nodelay(&json!({"id":client,"enabled":enabled}))
                    .unwrap();
                assert_eq!(
                    table.connections[&client].tcp().unwrap().nodelay().unwrap(),
                    enabled
                );
            }
            table.pause(&json!({"id":peer,"enabled":true})).unwrap();
            assert!(write(&mut table, client, &[0, 255, 128, 1]));
            let events = round(&mut table);
            assert!(events.is_empty(), "a paused peer reads nothing");
            table.pause(&json!({"id":peer,"enabled":false})).unwrap();
            let events = until(&mut table, |events| !data(events, peer).is_empty());
            assert_eq!(data(&events, peer), [0, 255, 128, 1]);
            table.end(&args(client)).unwrap();
            until(&mut table, |events| {
                events.iter().any(|e| e["id"] == peer && e["kind"] == "end")
            });
            assert!(!table.connections[&peer].write_closed);
            write(&mut table, peer, b"after EOF");
            table.end(&args(peer)).unwrap();
            let events = until(&mut table, |events| {
                events
                    .iter()
                    .any(|e| e["id"] == client && e["kind"] == "closed")
            });
            assert_eq!(data(&events, client), b"after EOF");
            assert!(table.connections.is_empty());
            table.close(&args(server)).unwrap();
            assert!(table.listeners.is_empty());
        }
    }
    #[test]
    fn reference_state_and_reset_own_handles_without_reusing_ids() {
        reset();
        assert!(!has_pending_io());
        assert!(!has_referenced_io());
        assert!(descriptors().is_empty());
        let server = operation("listen", &json!({"host":"127.0.0.1","port":0})).unwrap();
        let id = server["id"].as_u64().unwrap();
        assert!(has_pending_io());
        assert!(has_referenced_io());
        assert_eq!(descriptors().len(), 1);
        operation("ref", &json!({"id":id,"enabled":false})).unwrap();
        assert!(!has_referenced_io());
        operation("ref", &json!({"id":id,"enabled":true})).unwrap();
        assert!(has_referenced_io());
        reset();
        assert!(!has_pending_io());
        assert!(!has_referenced_io());
        assert!(descriptors().is_empty());
        let address = SocketAddr::new(
            "127.0.0.1".parse().unwrap(),
            server["address"]["port"].as_u64().unwrap() as u16,
        );
        assert!(can_listen_again(address));
        let next = operation("listen", &json!({"host":"127.0.0.1","port":0})).unwrap()["id"]
            .as_u64()
            .unwrap();
        assert!(next > id);
        assert_eq!(
            operation("setNoDelay", &json!({"id":id,"enabled":true}))
                .unwrap_err()
                .code,
            "ERR_SOCKET_CLOSED"
        );
        reset();
    }
    #[test]
    fn refused_connections_emit_failure_and_release_native_handle() {
        let (_reserved, address) = refusing_address();
        let mut table = Transport::default();
        let id = table
            .connect(&json!({"host":"127.0.0.1","port":address.port()}))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let events = until(&mut table, |events| {
            events.iter().any(|e| e["kind"] == "error")
        });
        assert_eq!(events[0]["id"], id);
        assert_eq!(events[0]["error"]["code"], "ECONNREFUSED", "{events:?}");
        assert!(table.connections.is_empty());
    }
    #[test]
    fn peer_failure_prefers_authoritative_socket_error_after_connect_state_changes() {
        use std::os::fd::AsRawFd;
        let (_reserved, address) = refusing_address();
        let (socket, _) = connect_socket(address, None).unwrap();
        let mut descriptor = libc::pollfd {
            fd: socket.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        assert_eq!(unsafe { libc::poll(&mut descriptor, 1, 1000) }, 1);
        // On Darwin this is EINVAL once the refused handshake changes the peer state.
        // SO_ERROR still owns ECONNREFUSED, and must take precedence over getpeername.
        let peer_error = socket.peer_addr().unwrap_err();
        let connection = Connection::new(socket, true).unwrap();
        assert_eq!(
            connection.connect_failure(peer_error).unwrap_err().code,
            "ECONNREFUSED"
        );
        let socket = stream_socket(address).unwrap();
        let peer_error = socket.peer_addr().unwrap_err();
        let connection = Connection::new(socket, true).unwrap();
        assert!(!connection.connect_failure(peer_error).unwrap());
        assert_eq!(
            connection
                .connect_failure(std::io::Error::from(std::io::ErrorKind::InvalidInput))
                .unwrap_err()
                .code,
            "ERR_TCP_IO"
        );
    }
    #[test]
    fn pending_handshake_never_reads_or_flushes_queued_bytes() {
        let address = "127.0.0.1:1".parse().unwrap();
        // A real socket before connect has no peer and no SO_ERROR. The poll must
        // preserve pending output until the handshake actually establishes a peer.
        let socket = stream_socket(address).unwrap();
        let mut connection = Connection::new(socket, true).unwrap();
        connection.output = b"queued before handshake".to_vec();
        connection.ack = true;
        let mut events = Vec::new();
        assert!(!connection.poll(17, &mut events).unwrap());
        assert!(events.is_empty());
        assert!(connection.connecting);
        assert_eq!(connection.sent, 0);
        assert_eq!(connection.output, b"queued before handshake");
        assert!(connection.ack);
    }

    #[test]
    fn full_native_send_buffer_retains_bytes_then_delivers_once_after_peer_resumes() {
        let mut table = Transport::default();
        let (_, client, peer) = pair(&mut table, "127.0.0.1");
        socket_option(
            table.connections[&client].tcp().unwrap(),
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            4096,
        )
        .unwrap();
        socket_option(
            table.connections[&peer].tcp().unwrap(),
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            65536,
        )
        .unwrap();
        table.pause(&json!({"id":peer,"enabled":true})).unwrap();
        let bytes: Vec<u8> = (0..1024 * 1024).map(|index| (index % 251) as u8).collect();
        write(&mut table, client, &bytes);
        let mut immediate = Vec::new();
        let connection = table.connections.get_mut(&client).unwrap();
        connection.flush(client, &mut immediate).unwrap();
        assert!(connection.sent < connection.output.len());
        assert_eq!(connection.output, bytes);
        assert!(connection.ack);
        assert!(immediate.is_empty());
        socket_option(
            table.connections[&client].tcp().unwrap(),
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            1024 * 1024,
        )
        .unwrap();
        socket_option(
            table.connections[&peer].tcp().unwrap(),
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            1024 * 1024,
        )
        .unwrap();
        table.pause(&json!({"id":peer,"enabled":false})).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut received = Vec::new();
        let mut acknowledgements = 0;
        while received.len() < bytes.len() {
            let events = round(&mut table);
            received.extend(data(&events, peer));
            acknowledgements += events
                .iter()
                .filter(|event| event["id"] == client && event["kind"] == "write")
                .count();
            assert!(
                std::time::Instant::now() < deadline,
                "received {} of {} bytes",
                received.len(),
                bytes.len()
            );
            std::thread::yield_now();
        }
        assert_eq!(received, bytes);
        assert_eq!(acknowledgements, 1);
        let connection = &table.connections[&client];
        assert!(connection.output.is_empty());
        assert!(!connection.ack);
    }

    #[test]
    fn malformed_inputs_unknown_handles_and_bounds_are_errors() {
        let mut table = Transport::default();
        for value in [
            json!({}),
            json!({"host":12,"port":0}),
            json!({"host":"127.0.0.1","port":-1}),
            json!({"host":"127.0.0.1","port":65536}),
        ] {
            assert_eq!(
                table.listen(&value).unwrap_err().code,
                "ERR_INVALID_ARG_VALUE"
            );
        }
        // names are looked up before
        let name = table.connect(&json!({"host":"example.invalid","port":1}));
        assert_eq!(name.unwrap_err().code, "EINVAL");
        assert_eq!(
            table.send(&json!({"id":0,"data":"!"})).unwrap_err().code,
            "ERR_INVALID_ARG_VALUE"
        );
        assert_eq!(
            table.send(&args(0)).unwrap_err().code,
            "ERR_INVALID_ARG_VALUE"
        );
        for name in ["send", "end", "pause", "setNoDelay", "ref"] {
            let value = json!({"id":0,"data":"","enabled":true});
            assert_eq!(
                operation(name, &value).unwrap_err().code,
                "ERR_SOCKET_CLOSED"
            );
        }
        assert_eq!(
            table.pause(&json!({"id":0,"enabled":1})).unwrap_err().code,
            "ERR_INVALID_ARG_VALUE"
        );
        assert_eq!(
            table.close(&json!({})).unwrap_err().code,
            "ERR_INVALID_ARG_VALUE"
        );
        table.close(&args(0)).unwrap();
        assert_eq!(
            operation("bogus", &Value::Null).unwrap_err().code,
            "ERR_TCP_UNSUPPORTED_OPERATION"
        );
        table.next = u64::MAX;
        assert_eq!(table.id().unwrap_err().code, "EMFILE");
    }
    #[test]
    fn pending_write_and_ended_write_are_rejected_without_silencing_errors() {
        let mut table = Transport::default();
        let (_, client, _) = pair(&mut table, "127.0.0.1");
        // more than the kernel takes from a peer that does not read
        assert!(!write(&mut table, client, &vec![0; 32 * 1024 * 1024]));
        assert_eq!(
            table
                .send(&json!({"id":client,"data":""}))
                .unwrap_err()
                .code,
            "ERR_TCP_WRITE_PENDING"
        );
        table.connections.get_mut(&client).unwrap().write_closed = true;
        assert_eq!(
            table
                .send(&json!({"id":client,"data":""}))
                .unwrap_err()
                .code,
            "EPIPE"
        );
        let huge = base64::engine::general_purpose::STANDARD.encode(vec![0; 32 * 1024 * 1024 + 1]);
        assert_eq!(
            table
                .send(&json!({"id":client,"data":huge}))
                .unwrap_err()
                .code,
            "ERR_OUT_OF_RANGE"
        );
        table
            .reference(&json!({"id":client,"enabled":false}))
            .unwrap();
        assert!(!table.connections[&client].referenced);
        table
            .reference(&json!({"id":client,"enabled":true}))
            .unwrap();
        assert!(table.connections[&client].referenced);
    }
    #[test]
    fn encoded_write_bound_precedes_decoding_and_accepts_exact_byte_limit() {
        let encoded_limit = (32usize * 1024 * 1024).div_ceil(3) * 4;
        // Malformed input would be INVALID_ARG_VALUE if decoding ran first.
        let oversized = "!".repeat(encoded_limit + 1);
        assert_eq!(
            decoded_write(&json!({"data":oversized})).unwrap_err().code,
            "ERR_OUT_OF_RANGE"
        );
        assert_eq!(
            decoded_write(&json!({"data":"!!!!"})).unwrap_err().code,
            "ERR_INVALID_ARG_VALUE"
        );
        let limit = vec![0; 32 * 1024 * 1024];
        let encoded = base64::engine::general_purpose::STANDARD.encode(&limit);
        assert_eq!(decoded_write(&json!({"data":encoded})).unwrap(), limit);
    }
    #[test]
    fn an_idle_connection_is_spent_once_its_peer_spoke_or_left() {
        let mut table = Transport::default();
        let (_, client, peer) = pair(&mut table, "127.0.0.1");
        assert_eq!(table.spent(&args(client)).unwrap(), json!(false));
        table.close(&args(peer)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while table.spent(&args(client)).unwrap() == json!(false) {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(table.spent(&args(999)).unwrap(), json!(true));
    }
    #[test]
    fn a_finished_answer_survives_a_peer_that_still_sends() {
        let mut table = Transport::default();
        let (_, client, peer) = pair(&mut table, "127.0.0.1");
        write(&mut table, peer, b"answer");
        table.end(&args(peer)).unwrap();
        write(&mut table, client, &[7; 65536]);
        until(&mut table, |events| {
            events
                .iter()
                .any(|e| e["id"] == peer && e["kind"] == "finish")
        });
        table.close(&json!({"id":peer,"linger":true})).unwrap();
        assert_eq!(table.lingering.len(), 1);
        round(&mut table);
        write(&mut table, client, b"more");
        round(&mut table);
        assert!(table.connections.contains_key(&client));
        // a peer that neither sends nor closes is let go at the deadline
        table.lingering[0].deadline = Instant::now();
        round(&mut table);
        assert!(table.lingering.is_empty());
        table.close(&json!({"id":client,"linger":true})).unwrap();
        assert!(table.lingering.is_empty());
    }
    #[test]
    fn a_client_binds_its_own_end_where_it_is_told() {
        let mut table = Transport::default();
        let listening = table.listen(&json!({"host":"127.0.0.1","port":0})).unwrap();
        let port = &listening["address"]["port"];
        let connect = |local: Value| {
            let mut options = json!({"host":"127.0.0.1","port":port});
            for (key, value) in local.as_object().unwrap() {
                options[key] = value.clone();
            }
            options
        };
        table
            .connect(&connect(json!({"localAddress":"127.0.0.1"})))
            .unwrap();
        let taken = table
            .connect(&connect(json!({"localPort":port})))
            .unwrap_err();
        assert_eq!(taken.code, "EADDRINUSE");
        let refused = |local: Value| table_error(&connect(local));
        let foreign = refused(json!({"localAddress":"192.0.2.1"}));
        assert_eq!(foreign["code"], "EADDRNOTAVAIL");
        assert_eq!(foreign["syscall"], "bind");
        let other = refused(json!({"localAddress":"::1"}));
        assert_eq!(other["code"], "EINVAL");
        let v6 = SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 1));
        assert_eq!(
            local_address(&json!({"localPort":5}), v6).unwrap(),
            Some(SocketAddr::from(([0u16; 8], 5)))
        );
    }
    fn table_error(args: &Value) -> Value {
        error_value(Transport::default().connect(args).unwrap_err())
    }
    #[test]
    fn a_connect_that_fails_at_once_names_its_own_end() {
        // a datagram's address is no peer of a stream
        let error = table_error(&json!({"host":"224.0.0.1","port":9}));
        assert_eq!(error["syscall"], "connect", "{error}");
        assert_eq!(error["local"]["address"], "0.0.0.0", "{error}");
        assert!(error["errno"].as_i64().unwrap() < 0, "{error}");
    }
    #[test]
    fn a_listener_takes_any_address_of_the_host() {
        let mut table = Transport::default();
        for host in ["0.0.0.0", "127.0.0.1"] {
            let listening = table.listen(&json!({"host":host,"port":0})).unwrap();
            assert_eq!(listening["address"]["address"], host);
        }
        let foreign = table.listen(&json!({"host":"192.0.2.1","port":0}));
        assert_eq!(foreign.unwrap_err().code, "EADDRNOTAVAIL");
        let name = table.listen(&json!({"host":"localhost","port":0}));
        assert_eq!(name.unwrap_err().code, "EINVAL");
    }
    #[test]
    fn socket_interests_cover_connect_write_pause_and_eof() {
        let mut table = Transport::default();
        let (_, client, _) = pair(&mut table, "127.0.0.1");
        let connection = table.connections.get_mut(&client).unwrap();
        assert_eq!(interests(connection), libc::POLLIN);
        connection.connecting = true;
        assert_eq!(interests(connection), libc::POLLIN | libc::POLLOUT);
        connection.connecting = false;
        connection.output = vec![1];
        assert_eq!(interests(connection), libc::POLLIN | libc::POLLOUT);
        connection.paused = true;
        assert_eq!(interests(connection), libc::POLLOUT);
        connection.sent = 1;
        assert_eq!(interests(connection), 0);
        connection.ack = true;
        assert_eq!(interests(connection), libc::POLLOUT);
        connection.ack = false;
        connection.finishing = true;
        assert_eq!(interests(connection), libc::POLLOUT);
        connection.finishing = false;
        connection.paused = false;
        connection.read_closed = true;
        assert_eq!(interests(connection), 0);
    }
    #[test]
    fn io_completion_preserves_partial_progress_retries_eof_and_failures() {
        use std::io::ErrorKind::*;
        assert_eq!(write_result(Ok(7)).unwrap(), Some(7));
        assert_eq!(write_result(Ok(0)).unwrap_err().code, "EPIPE");
        for kind in [WouldBlock, Interrupted] {
            assert_eq!(write_result(Err(std::io::Error::from(kind))).unwrap(), None);
            assert_eq!(
                io_result::<usize>(Err(std::io::Error::from(kind))).unwrap(),
                None
            );
        }
        assert_eq!(
            write_result(Err(std::io::Error::from(BrokenPipe)))
                .unwrap_err()
                .code,
            "EPIPE"
        );
        assert_eq!(
            io_result::<usize>(Err(std::io::Error::from(ConnectionReset)))
                .unwrap_err()
                .code,
            "ECONNRESET"
        );
        assert_eq!(io_result(Ok(0)).unwrap(), Some(0));
        assert_eq!(
            io_result(Ok(b"bytes".to_vec())).unwrap(),
            Some(b"bytes".to_vec())
        );
    }
    #[test]
    fn capacity_rejection_does_not_consume_or_wrap_handle_ids() {
        let mut next = 9;
        assert_eq!(allocate_id(&mut next, 4095).unwrap(), 10);
        for count in [4096, usize::MAX] {
            assert_eq!(allocate_id(&mut next, count).unwrap_err().code, "EMFILE");
            assert_eq!(next, 10);
        }
        next = u64::MAX;
        assert_eq!(allocate_id(&mut next, 0).unwrap_err().code, "EMFILE");
        assert_eq!(next, u64::MAX);
    }
    #[test]
    fn one_connection_is_accepted_at_a_time_and_errors_preserve_listener_identity() {
        let mut table = Transport::default();
        let id = table.listen(&json!({"host":"127.0.0.1","port":0})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let address = table.listeners[&id].socket.local_addr().unwrap();
        let clients: Vec<_> = (0..64)
            .map(|_| TcpStream::connect_timeout(&address, Duration::from_secs(1)).unwrap())
            .collect();
        let mut events = Vec::new();
        for count in 1..=64 {
            table.accept(id, &mut events).unwrap();
            assert_eq!(events.len(), count);
            assert_eq!(table.connections.len(), count);
        }
        assert!(events
            .iter()
            .all(|event| event["kind"] == "accept" && event["server"] == id));
        table.accept(id, &mut events).unwrap();
        assert_eq!(events.len(), 64);
        accept_completed(id, Err(fail("EMFILE", "accept handle limit")), &mut events);
        assert_eq!(events[64]["server"], id);
        assert_eq!(events[64]["kind"], "serverError");
        assert_eq!(events[64]["error"]["code"], "EMFILE");
        accept_completed(id, Ok(()), &mut events);
        assert_eq!(events.len(), 65);
        assert!(table.listeners.contains_key(&id));
        drop(clients);
    }
    #[test]
    fn native_response_reports_invalid_json_and_operation_errors() {
        assert_eq!(
            response("poll", "{")["error"]["code"],
            "ERR_INVALID_ARG_VALUE"
        );
        assert_eq!(
            response("missing", "{}")["error"]["code"],
            "ERR_TCP_UNSUPPORTED_OPERATION"
        );
        assert_eq!(
            response("listen", r#"{"host":"127.0.0.1","port":-1}"#)["error"]["code"],
            "ERR_INVALID_ARG_VALUE"
        );
        assert_eq!(response("close", r#"{"id":0}"#), json!({"value":null}));
    }
    #[test]
    fn a_socket_path_that_is_too_long_is_the_systems_einval() {
        let args = json!({"path":format!("/tmp/{}", "x".repeat(200))}).to_string();
        for operation in ["listen", "connect"] {
            let error = &response(operation, &args)["error"];
            assert_eq!(error["code"], "EINVAL", "{operation}");
            assert_eq!(error["errno"], -libc::EINVAL, "{operation}");
        }
    }
    #[test]
    fn actual_syscall_errors_and_connect_result_ownership_are_preserved() {
        assert_eq!(owned_socket(-1).unwrap_err().code, "EAFNOSUPPORT");
        assert_eq!(cloexec(-1).unwrap_err().code, "EBADF");
        let socket = owned_socket(libc::AF_INET).unwrap();
        assert_eq!(
            socket_option(&socket, libc::SOL_SOCKET, -1, 0)
                .unwrap_err()
                .code,
            "ENOPROTOOPT"
        );
        drop(complete_connect(socket, Ok(())).unwrap());
        for error in [
            std::io::Error::from_raw_os_error(libc::EINPROGRESS),
            std::io::Error::from(std::io::ErrorKind::WouldBlock),
        ] {
            let socket = owned_socket(libc::AF_INET).unwrap();
            drop(complete_connect(socket, Err(error)).unwrap());
        }
        let socket = owned_socket(libc::AF_INET).unwrap();
        assert_eq!(
            complete_connect(
                socket,
                Err(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
            )
            .unwrap()
            .1
            .unwrap()
            .code,
            "ECONNREFUSED"
        );
    }
    #[test]
    fn io_error_mapping_and_retry_classification_remain_distinct() {
        use std::io::ErrorKind::*;
        for (kind, code) in [
            (AddrInUse, "EADDRINUSE"),
            (ConnectionRefused, "ECONNREFUSED"),
            (ConnectionReset, "ECONNRESET"),
            (BrokenPipe, "EPIPE"),
            (TimedOut, "ETIMEDOUT"),
            (Other, "ERR_TCP_IO"),
        ] {
            assert_eq!(io_error(std::io::Error::from(kind)).code, code);
        }
        assert!(retryable(&std::io::Error::from(WouldBlock)));
        assert!(retryable(&std::io::Error::from(Interrupted)));
        assert!(!retryable(&std::io::Error::from(BrokenPipe)));
        assert!(pending(&std::io::Error::from_raw_os_error(libc::ENOTCONN)));
        assert!(!pending(&std::io::Error::from(ConnectionRefused)));
    }
}
