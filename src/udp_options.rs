//! What a datagram socket needs beyond `std::net::UdpSocket`: sharing an address, options by
//! family, buffer sizes, and libuv's names and numbers of system errors.
use std::io::{Error, Result};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

/// How a socket shares its address (Node's reuseAddr, reusePort and ipv6Only).
#[derive(Clone, Copy)]
pub(crate) struct Sharing {
    pub address: bool,
    pub port: bool,
    pub ipv6_only: bool,
}

#[cfg(not(unix))]
pub(crate) use other::*;
#[cfg(unix)]
pub(crate) use unix::*;

#[cfg(unix)]
mod unix {
    use super::*;
    use std::ffi::{CStr, CString};
    use std::os::fd::{AsRawFd, FromRawFd};

    macro_rules! codes {
        ($($name:ident),* $(,)?) => { &[$((libc::$name, stringify!($name))),*] };
    }
    const CODES: &[(i32, &str)] = codes!(
        EACCES,
        EADDRINUSE,
        EADDRNOTAVAIL,
        EAFNOSUPPORT,
        EAGAIN,
        EBADF,
        ECONNREFUSED,
        ECONNRESET,
        EDESTADDRREQ,
        EHOSTDOWN,
        EHOSTUNREACH,
        EINTR,
        EINVAL,
        EIO,
        EISCONN,
        EMFILE,
        EMSGSIZE,
        ENETDOWN,
        ENETUNREACH,
        ENFILE,
        ENOBUFS,
        ENODEV,
        ENOMEM,
        ENOPROTOOPT,
        ENOTCONN,
        ENXIO,
        EPERM,
        EPIPE,
        EPROTONOSUPPORT,
        ETIMEDOUT,
    );

    pub(crate) fn invalid() -> Error {
        Error::from_raw_os_error(libc::EINVAL)
    }
    pub(crate) fn closed() -> Error {
        Error::from_raw_os_error(libc::EBADF)
    }
    pub(crate) fn too_many() -> Error {
        Error::from_raw_os_error(libc::EMFILE)
    }
    /// libuv's (negative) number and name of an error; ENOTSUP for what is not supported here.
    pub(crate) fn errno(error: &Error) -> (i32, &'static str) {
        let number = error.raw_os_error().unwrap_or(libc::EOPNOTSUPP);
        let known = CODES.iter().find(|(code, _)| *code == number);
        (-number, known.map_or("ENOTSUP", |(_, name)| *name))
    }

    #[cfg(target_os = "linux")]
    const KIND: i32 = libc::SOCK_DGRAM | libc::SOCK_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    const KIND: i32 = libc::SOCK_DGRAM;

    fn checked(result: libc::c_int) -> Result<()> {
        match result {
            0.. => Ok(()),
            _ => Err(Error::last_os_error()),
        }
    }
    fn set_option<T>(socket: &UdpSocket, (level, name): (i32, i32), value: &T) -> Result<()> {
        // SAFETY: the value lives through the call, and its size is given with it.
        checked(unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                level,
                name,
                (value as *const T).cast(),
                std::mem::size_of::<T>() as _,
            )
        })
    }

    fn socket_family(address: SocketAddr) -> libc::c_int {
        match address {
            SocketAddr::V4(_) => libc::AF_INET,
            SocketAddr::V6(_) => libc::AF_INET6,
        }
    }

    pub(crate) fn bind(address: SocketAddr, sharing: Sharing) -> Result<UdpSocket> {
        if sharing.ipv6_only && address.is_ipv4() {
            return Err(invalid());
        }
        let family = socket_family(address);
        // SAFETY: a new descriptor, which the UdpSocket owns from here on.
        let fd = unsafe { libc::socket(family, KIND, 0) };
        checked(fd)?;
        let socket = unsafe { UdpSocket::from_raw_fd(fd) };
        // SAFETY: the descriptor is open. A child process must not inherit it, also where the
        // system cannot make it so at once.
        checked(unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) })?;
        share(&socket, sharing)?;
        checked(crate::tcp_compat::with_raw_address(
            address,
            |raw, length| unsafe { libc::bind(fd, raw, length) },
        ))?;
        Ok(socket)
    }
    fn share(socket: &UdpSocket, sharing: Sharing) -> Result<()> {
        // As libuv: on the BSDs only SO_REUSEPORT lets two sockets have one address.
        #[cfg(target_os = "linux")]
        const REUSE: i32 = libc::SO_REUSEADDR;
        #[cfg(not(target_os = "linux"))]
        const REUSE: i32 = libc::SO_REUSEPORT;
        for (wanted, option) in [
            (sharing.address, (libc::SOL_SOCKET, REUSE)),
            (sharing.port, (libc::SOL_SOCKET, libc::SO_REUSEPORT)),
            (sharing.ipv6_only, (libc::IPPROTO_IPV6, libc::IPV6_V6ONLY)),
        ] {
            if wanted {
                set_option(socket, option, &1i32)?;
            }
        }
        Ok(())
    }

    /// (name, option of an IPv4 socket, option of an IPv6 socket)
    type FamilyOption = (&'static str, (i32, i32), (i32, i32));
    const OPTIONS: &[FamilyOption] = &[
        (
            "setBroadcast",
            (libc::SOL_SOCKET, libc::SO_BROADCAST),
            (libc::SOL_SOCKET, libc::SO_BROADCAST),
        ),
        (
            "setTTL",
            (libc::IPPROTO_IP, libc::IP_TTL),
            (libc::IPPROTO_IPV6, libc::IPV6_UNICAST_HOPS),
        ),
        (
            "setMulticastTTL",
            (libc::IPPROTO_IP, libc::IP_MULTICAST_TTL),
            (libc::IPPROTO_IPV6, libc::IPV6_MULTICAST_HOPS),
        ),
        (
            "setMulticastLoopback",
            (libc::IPPROTO_IP, libc::IP_MULTICAST_LOOP),
            (libc::IPPROTO_IPV6, libc::IPV6_MULTICAST_LOOP),
        ),
    ];
    pub(crate) fn set(socket: &UdpSocket, name: &str, ipv4: bool, value: i32) -> Result<()> {
        let found = OPTIONS.iter().find(|(key, ..)| *key == name);
        let (_, v4, v6) = found.ok_or_else(invalid)?;
        set_option(socket, if ipv4 { *v4 } else { *v6 }, &value)
    }

    /// Sets the size of a buffer, or reads it when `size` is 0.
    pub(crate) fn buffer_size(socket: &UdpSocket, receive: bool, size: i32) -> Result<i32> {
        let name = if receive {
            libc::SO_RCVBUF
        } else {
            libc::SO_SNDBUF
        };
        if size != 0 {
            set_option(socket, (libc::SOL_SOCKET, name), &size)?;
            return Ok(size);
        }
        let mut value: i32 = 0;
        let mut length = std::mem::size_of::<i32>() as libc::socklen_t;
        // SAFETY: the value and its length live through the call.
        checked(unsafe {
            libc::getsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                name,
                (&raw mut value).cast(),
                &mut length,
            )
        })?;
        Ok(value)
    }

    fn in_addr(ip: Ipv4Addr) -> libc::in_addr {
        libc::in_addr {
            s_addr: u32::from_ne_bytes(ip.octets()),
        }
    }
    pub(crate) fn multicast_interface(
        socket: &UdpSocket,
        (ip, index): (IpAddr, u32),
    ) -> Result<()> {
        match ip {
            IpAddr::V4(ip) => {
                let option = (libc::IPPROTO_IP, libc::IP_MULTICAST_IF);
                set_option(socket, option, &in_addr(ip))
            }
            IpAddr::V6(_) => {
                let option = (libc::IPPROTO_IPV6, libc::IPV6_MULTICAST_IF);
                set_option(socket, option, &index)
            }
        }
    }
    pub(crate) fn source_membership(
        socket: &UdpSocket,
        [group, interface, source]: [Ipv4Addr; 3],
        join: bool,
    ) -> Result<()> {
        let request = libc::ip_mreq_source {
            imr_multiaddr: in_addr(group),
            imr_interface: in_addr(interface),
            imr_sourceaddr: in_addr(source),
        };
        let name = if join {
            libc::IP_ADD_SOURCE_MEMBERSHIP
        } else {
            libc::IP_DROP_SOURCE_MEMBERSHIP
        };
        set_option(socket, (libc::IPPROTO_IP, name), &request)
    }

    pub(crate) fn disconnect(socket: &UdpSocket) -> Result<()> {
        // SAFETY: an all-zero address is a valid one of no family, which is what disconnects.
        let mut none: libc::sockaddr = unsafe { std::mem::zeroed() };
        none.sa_family = libc::AF_UNSPEC as _;
        let length = std::mem::size_of_val(&none) as _;
        let result = checked(unsafe { libc::connect(socket.as_raw_fd(), &none, length) });
        match result {
            // The BSDs disconnect and still report the family.
            Err(error) if error.raw_os_error() == Some(libc::EAFNOSUPPORT) => Ok(()),
            result => result,
        }
    }

    /// The index of an interface given by name or number; 0 for none.
    pub(crate) fn zone_index(zone: &str) -> u32 {
        let named = CString::new(zone).map_or(0, |name| {
            // SAFETY: a NUL-terminated name.
            unsafe { libc::if_nametoindex(name.as_ptr()) }
        });
        match named {
            0 => zone.parse().unwrap_or(0),
            index => index,
        }
    }
    pub(crate) fn zone_name(index: u32) -> String {
        let mut name = [0 as libc::c_char; libc::IF_NAMESIZE];
        // SAFETY: the buffer has the size the call asks for, and stays NUL-terminated.
        let found = unsafe { libc::if_indextoname(index, name.as_mut_ptr()) };
        if found.is_null() {
            return index.to_string();
        }
        let name = unsafe { CStr::from_ptr(name.as_ptr()) };
        name.to_string_lossy().into_owned()
    }
}

/// Other targets have what the standard library has; the rest is ENOTSUP.
#[cfg(not(unix))]
mod other {
    use super::*;
    use std::io::ErrorKind;

    const UNSUPPORTED: (i32, &str) = (-4049, "ENOTSUP");
    const CODES: &[(ErrorKind, (i32, &str))] = &[
        (ErrorKind::PermissionDenied, (-4092, "EACCES")),
        (ErrorKind::AddrInUse, (-4091, "EADDRINUSE")),
        (ErrorKind::AddrNotAvailable, (-4090, "EADDRNOTAVAIL")),
        (ErrorKind::NotFound, (-4083, "EBADF")),
        (ErrorKind::ConnectionRefused, (-4078, "ECONNREFUSED")),
        (ErrorKind::ConnectionReset, (-4077, "ECONNRESET")),
        (ErrorKind::QuotaExceeded, (-4066, "EMFILE")),
        (ErrorKind::InvalidInput, (-4071, "EINVAL")),
        (ErrorKind::NotConnected, (-4053, "ENOTCONN")),
        (ErrorKind::Unsupported, UNSUPPORTED),
    ];
    pub(crate) fn invalid() -> Error {
        ErrorKind::InvalidInput.into()
    }
    pub(crate) fn closed() -> Error {
        ErrorKind::NotFound.into()
    }
    pub(crate) fn too_many() -> Error {
        ErrorKind::QuotaExceeded.into()
    }
    fn unsupported<T>() -> Result<T> {
        Err(ErrorKind::Unsupported.into())
    }
    pub(crate) fn errno(error: &Error) -> (i32, &'static str) {
        let known = CODES.iter().find(|(kind, _)| *kind == error.kind());
        known.map_or((-4094, "UNKNOWN"), |(_, code)| *code)
    }
    pub(crate) fn bind(address: SocketAddr, sharing: Sharing) -> Result<UdpSocket> {
        if sharing.address || sharing.port || sharing.ipv6_only {
            return unsupported();
        }
        UdpSocket::bind(address)
    }
    pub(crate) fn set(socket: &UdpSocket, name: &str, ipv4: bool, value: i32) -> Result<()> {
        match (name, ipv4) {
            ("setBroadcast", _) => socket.set_broadcast(value != 0),
            ("setTTL", true) => socket.set_ttl(value as u32),
            ("setMulticastTTL", true) => socket.set_multicast_ttl_v4(value as u32),
            ("setMulticastLoopback", true) => socket.set_multicast_loop_v4(value != 0),
            ("setMulticastLoopback", false) => socket.set_multicast_loop_v6(value != 0),
            _ => unsupported(),
        }
    }
    pub(crate) fn buffer_size(_: &UdpSocket, _: bool, _: i32) -> Result<i32> {
        unsupported()
    }
    pub(crate) fn multicast_interface(_: &UdpSocket, _: (IpAddr, u32)) -> Result<()> {
        unsupported()
    }
    pub(crate) fn source_membership(_: &UdpSocket, _: [Ipv4Addr; 3], _: bool) -> Result<()> {
        unsupported()
    }
    pub(crate) fn disconnect(_: &UdpSocket) -> Result<()> {
        unsupported()
    }
    pub(crate) fn zone_index(zone: &str) -> u32 {
        zone.parse().unwrap_or(0)
    }
    pub(crate) fn zone_name(index: u32) -> String {
        index.to_string()
    }
}
