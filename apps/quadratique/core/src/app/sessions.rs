use acid_cat_core::CapabilityDefinition;
use serde::Serialize;

use super::{AuthSessionInfo, Context, Refused, SessionStore, finish, finish_without_failures};
use crate::catalog::{self, SessionRevokeInput};
use crate::store::Kind;

#[derive(Serialize)]
pub(super) struct SessionList {
    items: Vec<AuthSessionInfo>,
}

pub(super) fn list() -> CapabilityDefinition<Context> {
    catalog::session_list::<Context>()
        .run(|(), call| async move {
            finish_without_failures(list_sessions(call.context().sessions()).await)
        })
        .untyped()
}

async fn list_sessions(
    sessions: Result<&dyn SessionStore, Refused>,
) -> Result<SessionList, Refused> {
    let items = sessions?.list().await.map_err(Refused::defect)?;
    Ok(SessionList { items })
}

#[derive(Serialize)]
pub(super) struct SessionRevoked {
    session: String,
    revoked: bool,
}

pub(super) fn revoke() -> CapabilityDefinition<Context> {
    catalog::session_revoke::<Context>()
        .run(|input, call| async move {
            finish(revoke_session(call.context().sessions(), input).await)
        })
        .untyped()
}

async fn revoke_session(
    sessions: Result<&dyn SessionStore, Refused>,
    input: SessionRevokeInput,
) -> Result<SessionRevoked, Refused> {
    let revoked = sessions?.revoke(&input.session).await.map_err(|error| {
        if error == "not_found" {
            Refused::not_found(Kind::Session, &input.session)
        } else {
            Refused::defect(error)
        }
    })?;
    Ok(SessionRevoked {
        session: input.session,
        revoked,
    })
}
