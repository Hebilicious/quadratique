//! Where the server's TCP listener binds. It asks for the port saved in `server.port`, so that open tabs, bookmarks and
//! a reverse proxy in front of the web app keep finding it after a restart. `quadratique ui --port <port>` and
//! `quadratique serve --port <port>` save the port; with none saved, the first start takes one the system chooses and
//! saves that one. When another program holds the saved port, a start takes one the system chooses for this start
//! only, and the next start asks for the saved port again. docs/decisions/0005-a-port-and-an-origin-saved-and-a-service.md.

use std::fs::File;
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;

use tokio::net::{TcpListener, TcpSocket};

use crate::home::{self, Prepared};

/// `server.port` holds one port number: anything longer is not one.
const PORT_FILE_LIMIT: u64 = 16;

/// Where a server listens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listen {
    /// On this address; a port of 0 lets the system choose. `server.port` is neither read nor written.
    On(SocketAddr),
    /// On the port saved in the home, or on one the system chooses, which is then saved.
    Home,
}

/// A socket bound where `listen` says, not yet listening, and what the server records once it listens on it.
pub(super) struct Bound {
    pub socket: TcpSocket,
    pub record: Record,
    /// The saved port was bound: another start may bind it too and listen first, and the server then takes another.
    pub kept: bool,
}

pub(super) enum Record {
    Nothing,
    Kept,
}

pub(super) fn bind(home: &Prepared, listen: Listen) -> std::io::Result<Bound> {
    match listen {
        Listen::On(address) => Ok(Bound {
            socket: bound(address)?,
            record: Record::Nothing,
            kept: false,
        }),
        Listen::Home => match kept_port(home) {
            Some(port) => match bound(SocketAddr::from((Ipv4Addr::LOCALHOST, port))) {
                Ok(socket) => Ok(Bound {
                    socket,
                    record: Record::Kept,
                    kept: true,
                }),
                Err(error) => {
                    eprintln!(
                        "quadratique server: the saved port {port} is not free ({error}); this start listens on a port the system chooses, and the next start asks for {port} again"
                    );
                    Ok(Bound {
                        socket: bound(loopback())?,
                        record: Record::Nothing,
                        kept: false,
                    })
                }
            },
            None => Ok(Bound {
                socket: bound(loopback())?,
                record: Record::Kept,
                kept: false,
            }),
        },
    }
}

/// Listens on the bound socket. Linux lets two sockets with `SO_REUSEADDR` bind one port while neither listens, so two
/// starts may both bind the saved port; the one that listens second gets `EADDRINUSE` and takes a port the system
/// chooses for this start only.
pub(super) fn listen(socket: Bound, backlog: u32) -> std::io::Result<(TcpListener, Record)> {
    match socket.socket.listen(backlog) {
        Ok(listener) => Ok((listener, socket.record)),
        Err(error) if socket.kept && error.kind() == std::io::ErrorKind::AddrInUse => {
            Ok((bound(loopback())?.listen(backlog)?, Record::Nothing))
        }
        Err(error) => Err(error),
    }
}

/// Records the port the server now listens on, and says whether it is the saved one. A failure is only logged: the
/// server serves anyway.
pub(super) fn record(home: &Prepared, record: &Record, port: u16) -> bool {
    let written = match record {
        Record::Nothing => return false,
        Record::Kept if kept_port(home) == Some(port) => return true,
        Record::Kept => save_port(home, port).map(|()| true),
    };
    written.unwrap_or_else(|error| {
        eprintln!(
            "quadratique server: could not record port {port} in {}: {error}; the next start may take another port",
            home.folder().display()
        );
        false
    })
}

fn loopback() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, 0))
}

pub(super) fn bound(address: SocketAddr) -> std::io::Result<TcpSocket> {
    let socket = TcpSocket::new_v4()?;
    // As `TcpListener::bind` does on Unix: a restart may bind the port while connections of the last server wait out
    // TIME_WAIT. On Windows the option lets another socket take a bound port, so it stays off there.
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    socket.bind(address)?;
    Ok(socket)
}

/// The one definition of a kept address: the server on `port` says it listens on its saved port (`said`), and
/// `server.port` names that port now, so the next start asks for the same address.
pub fn address_kept(home: &Prepared, said: bool, port: u16) -> bool {
    said && kept_port(home) == Some(port)
}

/// Saves `port` for every later start of the server. 0 forgets the saved port: the next start takes one the system
/// chooses, and saves that one.
pub fn save_port(home: &Prepared, port: u16) -> std::io::Result<()> {
    if port == 0 {
        return remove(&home.kept_port());
    }
    home::write_atomically(&home.kept_port(), format!("{port}\n").as_bytes())
}

pub(super) fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// The saved port, or nothing when `server.port` is missing or is not a small regular file holding a port.
pub fn kept_port(home: &Prepared) -> Option<u16> {
    read_small(&home.kept_port(), PORT_FILE_LIMIT)?
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
}

/// The text of a regular file of at most `limit` bytes: a link, a FIFO, a folder or a longer file gives nothing. The
/// data folder is private to its account, so nothing else can swap the file between the check and the read.
pub(super) fn read_small(path: &Path, limit: u64) -> Option<String> {
    let looked = std::fs::symlink_metadata(path).ok()?;
    if !looked.is_file() || looked.len() > limit {
        return None;
    }
    let file = File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(limit).read_to_string(&mut text).ok()?;
    Some(text)
}

#[cfg(all(test, unix))]
mod home_tests {
    use std::os::unix::fs::PermissionsExt;

    use super::{Record, record};
    use crate::home::{self, Prepared};
    use crate::server::Paths;

    fn home() -> (tempfile::TempDir, Prepared) {
        let folder = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .expect("a private folder");
        let prepared =
            home::prepare(&Paths::in_home(folder.path()).expect("a path")).expect("a home");
        (folder, prepared)
    }

    #[cfg(target_os = "linux")]
    fn held_port() -> (tokio::net::TcpSocket, u16) {
        use std::net::{Ipv4Addr, SocketAddr};
        use tokio::net::TcpSocket;

        let socket = TcpSocket::new_v4().expect("a socket");
        socket.set_reuseaddr(true).expect("SO_REUSEADDR");
        socket
            .bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .expect("a loopback port");
        let port = socket.local_addr().expect("its address").port();
        (socket, port)
    }

    /// Two starts may race for the saved port: both bind it, as `SO_REUSEADDR` allows on Linux while neither listens,
    /// and the one that listens second must not fail, nor save its other port. macOS refuses the second bind already,
    /// and the server then takes another port at its bind.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn when_another_socket_listens_on_the_saved_port_between_the_bind_and_the_listen_the_server_takes_another()
     {
        use super::{Listen, bind, listen};

        let (_folder, home) = home();
        let (other, port) = held_port();
        std::fs::write(home.kept_port(), format!("{port}\n")).expect("a saved port");
        let bound = bind(&home, Listen::Home).expect("the saved port is bound");
        assert_eq!(bound.socket.local_addr().expect("its address").port(), port);
        let _other = other.listen(16).expect("the other socket listens first");

        let listened = listen(bound, 16);

        let (listener, recorded) = listened.expect("the server listens on another port");
        let other_port = listener.local_addr().expect("its address").port();
        assert_ne!(other_port, port);
        assert!(
            !record(&home, &recorded, other_port),
            "the other port was saved"
        );
        assert_eq!(super::kept_port(&home), Some(port));
    }

    #[test]
    fn a_write_of_the_home_never_touches_a_file_at_another_writers_partial_name() {
        let (_folder, home) = home();
        let other = home
            .kept_port()
            .with_file_name(format!("server.port.{}", std::process::id()));
        std::fs::write(&other, "another write in progress").expect("another partial file");

        assert!(record(&home, &Record::Kept, 4100), "the port is kept");

        assert_eq!(
            std::fs::read_to_string(&other).expect("the other partial file"),
            "another write in progress"
        );
    }

    #[test]
    fn a_file_of_the_home_is_never_written_through_a_link_at_its_partial_name() {
        let (_folder, home) = home();
        let elsewhere = tempfile::tempdir().expect("a folder outside the home");
        let target = elsewhere.path().join("target");
        std::fs::write(&target, "untouched").expect("a file outside the home");
        let partial = home
            .kept_port()
            .with_file_name(format!("server.port.{}", std::process::id()));
        std::os::unix::fs::symlink(&target, &partial).expect("a link at the partial name");

        assert!(record(&home, &Record::Kept, 4100), "the port is kept");

        assert_eq!(
            std::fs::read_to_string(&target).expect("the target"),
            "untouched"
        );
        let mode = std::fs::metadata(home.kept_port())
            .expect("server.port")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            std::fs::read_to_string(home.kept_port()).expect("server.port"),
            "4100\n"
        );
    }

    #[test]
    fn port_zero_forgets_the_saved_port() {
        let (_folder, home) = home();
        super::save_port(&home, 4100).expect("a port is saved");
        assert_eq!(super::kept_port(&home), Some(4100));

        super::save_port(&home, 0).expect("the port is forgotten");

        assert_eq!(super::kept_port(&home), None);
    }
}
