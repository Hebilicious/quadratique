//! Where the server listens: on the port its start gives, from its start, and on no TCP port without one. Nothing
//! about the address is kept in the data folder.

use std::net::{Ipv4Addr, SocketAddr};

use quadratique_server::home::{self, Prepared};
use quadratique_server::server::{self, Paths, ProxyOrigin, ServerError, Ui};
use tempfile::TempDir;
#[cfg(target_os = "linux")]
use tokio::net::TcpSocket;

use crate::support::{private_home, within};

struct Home {
    paths: Paths,
    prepared: Prepared,
    _folder: TempDir,
}

impl Home {
    fn new() -> Home {
        let folder = private_home();
        let paths = Paths::in_home(folder.path()).expect("an absolute home");
        let prepared = home::prepare(&paths).expect("a private home");
        Home {
            paths,
            prepared,
            _folder: folder,
        }
    }

    async fn start(&self, ui: Option<Ui>) -> Result<server::Server, ServerError> {
        within("the server's start", server::start(&self.paths, ui)).await
    }

    /// The web app's address and origin that the server's identity names, on its socket.
    async fn published(&self) -> (Option<SocketAddr>, Option<String>) {
        let identity = server::identity_over_socket(&self.prepared)
            .await
            .expect("the server answers on its socket");
        (identity.web_address(), identity.origin)
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.prepared.folder())
            .expect("the data folder")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }
}

/// A port that the system never gives to a socket asking for any port while this guard lives, but that a server asked
/// for it by number can still bind and listen on: the guard is bound with `SO_REUSEADDR` and does not listen, and Linux
/// shares a port between such sockets, while its automatic choice skips a port in use (`ip_autobind_reuse` is off).
#[cfg(target_os = "linux")]
struct HeldPort {
    port: u16,
    _socket: TcpSocket,
}

#[cfg(target_os = "linux")]
fn held_port() -> HeldPort {
    let socket = TcpSocket::new_v4().expect("a socket");
    socket.set_reuseaddr(true).expect("SO_REUSEADDR");
    socket
        .bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .expect("a loopback port");
    let port = socket.local_addr().expect("its address").port();
    HeldPort {
        port,
        _socket: socket,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_started_without_a_web_app_listens_on_no_tcp_port() {
    let home = Home::new();

    let running = home.start(None).await.expect("the server starts");

    assert_eq!(running.web(), None);
    assert_eq!(home.published().await, (None, None));
    running.shutdown().await;
}

/// Linux lets two sockets with `SO_REUSEADDR` bind one port while neither listens; macOS does not, so the test runs on
/// Linux.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_server_started_with_a_port_listens_there_from_its_start_and_publishes_it() {
    let home = Home::new();
    let held = held_port();

    let running = home
        .start(Some(Ui::on_port(held.port)))
        .await
        .expect("the server starts");

    let address = running.web().expect("the web app listens").address;
    assert_eq!(address, SocketAddr::from((Ipv4Addr::LOCALHOST, held.port)));
    assert_eq!(home.published().await, (Some(address), None));
    running.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_proxy_origin_is_published_with_the_address_and_nothing_is_kept_in_the_data_folder() {
    let home = Home::new();
    let before = home.files();
    let origin = ProxyOrigin::parse("http://quadratique.localhost").expect("an origin");

    let running = home
        .start(Some(server::loopback().with_origin(Some(origin))))
        .await
        .expect("the server starts");

    let listening = running.web().expect("the web app listens");
    assert_eq!(listening.url(), "http://quadratique.localhost/");
    assert_eq!(
        home.published().await,
        (
            Some(listening.address),
            Some("http://quadratique.localhost".to_owned())
        )
    );
    running.shutdown().await;
    let kept: Vec<String> = home
        .files()
        .into_iter()
        .filter(|name| !before.contains(name))
        .filter(|name| {
            !matches!(
                name.as_str(),
                "workspace.db" | "server.lock" | "credentials.json" | ".workspace.db-lock"
            )
        })
        .collect();
    assert_eq!(kept, Vec::<String>::new(), "the start kept a setting");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_that_another_program_listens_on_is_refused_with_its_number_and_frees_the_home() {
    let home = Home::new();
    let squatter = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a loopback port");
    let port = squatter.local_addr().expect("its address").port();

    let refused = home.start(Some(Ui::on_port(port))).await;

    let Err(error @ ServerError::PortInUse(named)) = refused else {
        panic!(
            "the start was not refused for its port: {:?}",
            refused.map(|_| ())
        );
    };
    assert_eq!(named, port);
    assert!(error.to_string().contains(&port.to_string()), "{error}");
    let again = home
        .start(None)
        .await
        .expect("the refused start left the home free");
    again.shutdown().await;
}
