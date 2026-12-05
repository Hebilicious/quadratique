//! Where the web app listens: the loopback port that `quadratique server start --ui <port>` gives, opened at the start
//! of the server, and nothing without `--ui`. Nothing is kept in the data folder: the flags of the start are the
//! settings. docs/decisions/0005-explicit-start-and-a-proxy-origin.md.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

use tokio::net::{TcpListener, TcpSocket};

use super::ProxyOrigin;

/// The web app of a server: its loopback address, port 0 letting the system choose, and the origin a browser uses
/// through a reverse proxy, when there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ui {
    pub address: SocketAddr,
    pub origin: Option<ProxyOrigin>,
}

impl Ui {
    /// The web app on `127.0.0.1:<port>`, with no proxy origin.
    pub fn on_port(port: u16) -> Ui {
        Ui::at(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
    }

    pub fn at(address: SocketAddr) -> Ui {
        Ui {
            address,
            origin: None,
        }
    }

    pub fn with_origin(self, origin: Option<ProxyOrigin>) -> Ui {
        Ui { origin, ..self }
    }
}

const PORT_CHOICES: usize = 16;

/// `localhost` may resolve to `[::1]`: a port bound there takes no other listener, and a browser that finds it closed goes
/// on to `127.0.0.1`.
pub(super) struct Bound {
    pub listener: TcpListener,
    pub ipv6_loopback: Option<TcpSocket>,
}

pub(super) fn listen(address: SocketAddr, backlog: u32) -> std::io::Result<Bound> {
    for _ in 0..PORT_CHOICES {
        let listener = listen_on(address, backlog)?;
        match hold_ipv6_loopback(listener.local_addr()?.port()) {
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse && address.port() == 0 => {}
            ipv6_loopback => {
                return Ok(Bound {
                    listener,
                    ipv6_loopback: ipv6_loopback?,
                });
            }
        }
    }
    Err(std::io::ErrorKind::AddrInUse.into())
}

fn listen_on(address: SocketAddr, backlog: u32) -> std::io::Result<TcpListener> {
    let socket = TcpSocket::new_v4()?;
    // As `TcpListener::bind` does on Unix: a restart may bind the port while connections of the last server wait out
    // TIME_WAIT. On Windows the option lets another socket take a bound port, so it stays off there.
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    socket.bind(address)?;
    socket.listen(backlog)
}

fn hold_ipv6_loopback(port: u16) -> std::io::Result<Option<TcpSocket>> {
    let Ok(socket) = TcpSocket::new_v6() else {
        return Ok(None);
    };
    match socket.bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port))) {
        Ok(()) => Ok(Some(socket)),
        Err(error) if error.kind() == std::io::ErrorKind::AddrNotAvailable => Ok(None),
        Err(error) => Err(error),
    }
}
