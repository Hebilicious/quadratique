//! The web app's TCP listener, which a server opens only when a browser may use it: at its start when an earlier
//! pairing made the token that a browser keeps, otherwise at the first pairing (`quadratique ui`). A server that only
//! agents use listens on no TCP port. A pairing first applies what `ui --port` or `ui --origin` saved since: the origin,
//! and a new port, to which the listener moves. docs/decisions/0005-a-port-and-an-origin-saved-and-a-service.md.
//!
//! | State       | `open`                                             | `follow`                                      | `stop`                    |
//! | ----------- | -------------------------------------------------- | --------------------------------------------- | ------------------------- |
//! | `Closed`    | binds where the port policy says, serves: `Open`   | as `open`                                     | `Stopped`, nothing to end |
//! | `Open`      | the same address                                   | moves to a port saved since, when it is free  | `Stopped`, its listener   |
//! | `Stopped`   | refused: the server is stopping                    | refused                                       | `Stopped`                 |

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};

use acid_cat_core::remote::Routes;

use super::LISTEN_BACKLOG;
use super::address::{self, Listen};
use crate::home::Prepared;
use crate::serve::{self, Gate, Served};
use crate::web::Origin;

/// Where the web app listens once it is open, and whether that is the port its home keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listening {
    pub address: SocketAddr,
    pub kept: bool,
}

/// What opening needs: the port policy, the routes, and what stops its connections.
pub(super) struct Opening {
    pub home: Prepared,
    pub listen: Listen,
    pub routes: Routes,
    pub request_limit: std::time::Duration,
    pub gate: Gate,
    pub origin: Origin,
}

enum State {
    Closed,
    /// Serving, and the saved port as the server last read it, so that a pairing moves only to a port saved since.
    Open {
        served: Served,
        saved: Option<u16>,
    },
    Stopped,
}

pub(super) struct WebListener {
    opening: Opening,
    state: tokio::sync::Mutex<State>,
    listening: Mutex<Option<Listening>>,
}

impl WebListener {
    pub(super) fn new(opening: Opening) -> Arc<WebListener> {
        Arc::new(WebListener {
            opening,
            state: tokio::sync::Mutex::new(State::Closed),
            listening: Mutex::new(None),
        })
    }

    /// Where it listens, once it is open.
    pub(super) fn listening(&self) -> Option<Listening> {
        *self
            .listening
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Listens, if it does not yet, and gives the address. Two callers at once get the same listener.
    pub(super) async fn open(&self) -> std::io::Result<SocketAddr> {
        let mut state = self.state.lock().await;
        self.open_locked(&mut state)
    }

    /// As `open`, after applying what was saved since the server last read it: the origin, and, for a server on its
    /// home's port, a port to move to. A port saved since that another program holds is refused, and the listener stays
    /// where it is.
    pub(super) async fn follow(&self) -> std::io::Result<SocketAddr> {
        let opening = &self.opening;
        opening
            .origin
            .set_named(super::origin::named_origin(&opening.home));
        let mut state = self.state.lock().await;
        let address = self.open_locked(&mut state)?;
        if opening.listen != Listen::Home {
            return Ok(address);
        }
        let saved = address::kept_port(&opening.home);
        let State::Open {
            saved: read_before, ..
        } = &*state
        else {
            return Ok(address);
        };
        let Some(port) = saved.filter(|port| *port != address.port()) else {
            return Ok(address);
        };
        let moved = serve_on(opening, SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
        let served = match moved {
            Ok(served) => served,
            // The saved port was not free at the start either: the server stays where that start put it.
            Err(_) if *read_before == saved => return Ok(address),
            Err(error) => {
                return Err(std::io::Error::new(
                    error.kind(),
                    format!("port {port} is not free ({error}); the web app stays at {address}"),
                ));
            }
        };
        let moved_to = served.address;
        self.serving(&served, true);
        let earlier = std::mem::replace(&mut *state, State::Open { served, saved });
        drop(state);
        if let State::Open { served, .. } = earlier {
            served.close().await;
        }
        Ok(moved_to)
    }

    fn open_locked(&self, state: &mut State) -> std::io::Result<SocketAddr> {
        match state {
            State::Open { served, .. } => return Ok(served.address),
            State::Stopped => {
                return Err(std::io::Error::other(
                    "the server is stopping, and opens no listener for the web app",
                ));
            }
            State::Closed => {}
        }
        let opening = &self.opening;
        let saved = address::kept_port(&opening.home);
        let bound = address::bind(&opening.home, opening.listen)?;
        let (listener, record) = address::listen(bound, LISTEN_BACKLOG)?;
        let served = serve::serve_on(
            listener,
            opening.routes.clone(),
            serve::TCP_CONNECTIONS,
            opening.request_limit,
        )?;
        let address = served.address;
        let kept = address::record(&opening.home, &record, address.port());
        self.serving(&served, kept);
        *state = State::Open { served, saved };
        Ok(address)
    }

    /// Makes `served` the web app's listener: the guard, the stop and the identity name it.
    fn serving(&self, served: &Served, kept: bool) {
        self.opening.origin.set(served.address);
        served.close_with(&self.opening.gate);
        *self
            .listening
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Listening {
            address: served.address,
            kept,
        });
    }

    /// The TCP connections open now, none while the listener is not open.
    pub(super) async fn open_connections(&self) -> usize {
        match &*self.state.lock().await {
            State::Open { served, .. } => served.open_connections(),
            State::Closed | State::Stopped => 0,
        }
    }

    /// Opens no listener from now on, and gives the one that is open, for the server to end.
    pub(super) async fn stop(&self) -> Option<Served> {
        match std::mem::replace(&mut *self.state.lock().await, State::Stopped) {
            State::Open { served, .. } => Some(served),
            State::Closed | State::Stopped => None,
        }
    }
}

fn serve_on(opening: &Opening, address: SocketAddr) -> std::io::Result<Served> {
    let listener = address::bound(address)?.listen(LISTEN_BACKLOG)?;
    serve::serve_on(
        listener,
        opening.routes.clone(),
        serve::TCP_CONNECTIONS,
        opening.request_limit,
    )
}
