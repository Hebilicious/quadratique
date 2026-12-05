//! The web app's TCP listener, which a server opens at its start when it was started with `--ui`, and never
//! otherwise: a server that only agents and commands use listens on no TCP port.
//! docs/decisions/0005-explicit-start-and-a-proxy-origin.md.

use std::net::SocketAddr;
use std::sync::Mutex;

use acid_cat_core::remote::Routes;
use tokio::net::TcpSocket;

use super::LISTEN_BACKLOG;
use super::ProxyOrigin;
use super::address::{self, Ui};
use crate::serve::{self, Gate, Served};
use crate::web::Origin;

/// Where the web app listens, and the origin a browser uses through a reverse proxy, when there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listening {
    pub address: SocketAddr,
    pub origin: Option<ProxyOrigin>,
}

impl Listening {
    /// The address a browser opens: the proxy origin when there is one, else the numeric address.
    pub fn url(&self) -> String {
        match &self.origin {
            Some(origin) => origin.url(),
            None => format!("http://{}/", self.address),
        }
    }
}

/// The web app's listener while the server runs, or nothing for a server without `--ui`.
pub(super) struct WebListener {
    served: Mutex<Option<Served>>,
    listening: Option<Listening>,
    _ipv6_loopback: Option<TcpSocket>,
}

/// What opening needs: the routes, and what stops their connections.
pub(super) struct Opening {
    pub routes: Routes,
    pub request_limit: std::time::Duration,
    pub gate: Gate,
    pub origin: Origin,
}

impl WebListener {
    /// Listens where `ui` says, or opens nothing when there is no `ui`.
    pub(super) fn open(ui: Option<&Ui>, opening: Opening) -> std::io::Result<WebListener> {
        let Some(ui) = ui else {
            return Ok(WebListener {
                served: Mutex::new(None),
                listening: None,
                _ipv6_loopback: None,
            });
        };
        let bound = address::listen(ui.address, LISTEN_BACKLOG)?;
        let served = serve::serve_on(
            bound.listener,
            opening.routes,
            serve::TCP_CONNECTIONS,
            opening.request_limit,
        )?;
        let address = served.address;
        opening.origin.set(address, ui.origin.clone());
        served.close_with(&opening.gate);
        Ok(WebListener {
            served: Mutex::new(Some(served)),
            listening: Some(Listening {
                address,
                origin: ui.origin.clone(),
            }),
            _ipv6_loopback: bound.ipv6_loopback,
        })
    }

    /// Where it listens, or nothing for a server without a web app.
    pub(super) fn listening(&self) -> Option<&Listening> {
        self.listening.as_ref()
    }

    /// The TCP connections open now, none without a web app.
    pub(super) fn open_connections(&self) -> usize {
        self.served
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map_or(0, Served::open_connections)
    }

    /// Gives the listener, for the server to end.
    pub(super) fn stop(&self) -> Option<Served> {
        self.served
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}
