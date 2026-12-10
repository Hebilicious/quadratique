use acid_cat_core::CapabilityDefinition;
use serde::Serialize;
use serde_json::{Value, json};

use super::{
    Context, CredentialCreateError, CredentialStore, Refused, Token, finish,
    finish_without_failures,
};
use crate::catalog::{self, TokenCreateInput};

#[derive(Serialize)]
pub(super) struct Created {
    label: String,
    file: String,
}

pub(super) fn create() -> CapabilityDefinition<Context> {
    catalog::token_create::<Context>()
        .run(|input, call| async move {
            finish(create_token(call.context().credentials(), input).await)
        })
        .untyped()
}

async fn create_token(
    credentials: Result<&dyn CredentialStore, Refused>,
    input: TokenCreateInput,
) -> Result<Created, Refused> {
    let credentials = credentials?;
    let TokenCreateInput { label, file } = input;
    match credentials.create(&label, &file).await {
        Ok(_) => Ok(Created { label, file }),
        Err(CredentialCreateError::NotAbsolute) => {
            Err(failure("NotAbsolute", json!({ "file": file })))
        }
        Err(CredentialCreateError::InDataFolder) => {
            Err(failure("InDataFolder", json!({ "file": file })))
        }
        Err(CredentialCreateError::FileExists) => {
            Err(failure("FileExists", json!({ "file": file })))
        }
        Err(CredentialCreateError::LabelTaken) => {
            Err(failure("LabelTaken", json!({ "label": label })))
        }
        Err(CredentialCreateError::Io(error)) => Err(Refused::defect(error)),
    }
}

#[derive(Serialize)]
pub(super) struct TokenList {
    items: Vec<Token>,
}

pub(super) fn list() -> CapabilityDefinition<Context> {
    catalog::token_list::<Context>()
        .run(|(), call| async move {
            finish_without_failures(list_tokens(call.context().credentials()).await)
        })
        .untyped()
}

async fn list_tokens(
    credentials: Result<&dyn CredentialStore, Refused>,
) -> Result<TokenList, Refused> {
    let items = credentials?.list().await.map_err(Refused::defect)?;
    Ok(TokenList { items })
}

#[derive(Serialize)]
pub(super) struct Revoked {
    label: String,
    revoked: bool,
}

pub(super) fn revoke() -> CapabilityDefinition<Context> {
    catalog::token_revoke::<Context>()
        .run(|input, call| async move {
            finish_without_failures(revoke_token(call.context().credentials(), input.label).await)
        })
        .untyped()
}

async fn revoke_token(
    credentials: Result<&dyn CredentialStore, Refused>,
    label: String,
) -> Result<Revoked, Refused> {
    let revoked = credentials?.revoke(&label).await.map_err(Refused::defect)?;
    Ok(Revoked { label, revoked })
}

fn failure(tag: &str, mut fields: Value) -> Refused {
    fields["_tag"] = json!(tag);
    Refused::Failure(fields)
}
