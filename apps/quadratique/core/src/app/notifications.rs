use acid_cat_core::CapabilityDefinition;
use serde::Serialize;
use serde_json::json;

use super::{
    Context, CreateNotificationSink, NotificationSinkSummary, NotificationStore,
    NotificationStoreError, NotificationTestResult, Refused, UpdateNotificationSink, finish,
};
use crate::catalog::{
    self, NotificationCreateInput, NotificationDeleteInput,
    NotificationEvent as CatalogNotificationEvent, NotificationFormat, NotificationTestInput,
    NotificationUpdateInput,
};
use crate::hosted::{NotificationEvent, SinkFormat};

#[derive(Serialize)]
struct NotificationList {
    items: Vec<NotificationSinkSummary>,
}

#[derive(Serialize)]
struct NotificationDeleted {
    id: String,
    deleted: bool,
}

fn map_format(format: NotificationFormat) -> SinkFormat {
    match format {
        NotificationFormat::Json => SinkFormat::Json,
        NotificationFormat::Discord => SinkFormat::Discord,
    }
}

fn map_event(event: CatalogNotificationEvent) -> NotificationEvent {
    match event {
        CatalogNotificationEvent::HumanAssigned => NotificationEvent::HumanAssigned,
        CatalogNotificationEvent::DecisionNeeded => NotificationEvent::DecisionNeeded,
        CatalogNotificationEvent::ReviewRequested => NotificationEvent::ReviewRequested,
        CatalogNotificationEvent::ChecksFailed => NotificationEvent::ChecksFailed,
    }
}

fn map_error(error: NotificationStoreError) -> Refused {
    match error {
        NotificationStoreError::AdminOnly => Refused::tagged("AdminOnly"),
        NotificationStoreError::NotFound { kind, id } => Refused::not_found(kind, &id),
        NotificationStoreError::NameTaken(name) => {
            Refused::Failure(json!({ "_tag": "NameTaken", "name": name }))
        }
        NotificationStoreError::TooManySinks(most) => {
            Refused::Failure(json!({ "_tag": "TooManySinks", "most": most }))
        }
        NotificationStoreError::InvalidWebhookUrl(reason) => {
            Refused::Failure(json!({ "_tag": "InvalidWebhookUrl", "reason": reason }))
        }
        NotificationStoreError::Defect(message) => Refused::defect(message),
    }
}

pub(super) fn list() -> CapabilityDefinition<Context> {
    catalog::notification_list::<Context>()
        .run(|(), call| async move { finish(list_sinks(call.context().notifications()).await) })
        .untyped()
}

async fn list_sinks(
    store: Result<&dyn NotificationStore, Refused>,
) -> Result<NotificationList, Refused> {
    let items = store?.list().await.map_err(map_error)?;
    Ok(NotificationList { items })
}

pub(super) fn create() -> CapabilityDefinition<Context> {
    catalog::notification_create::<Context>()
        .run(|input, call| async move {
            finish(create_sink(call.context().notifications(), input).await)
        })
        .untyped()
}

async fn create_sink(
    store: Result<&dyn NotificationStore, Refused>,
    input: NotificationCreateInput,
) -> Result<NotificationSinkSummary, Refused> {
    store?
        .create(CreateNotificationSink {
            name: input.name,
            url: input.url,
            format: input.format.map(map_format),
            secret: input.secret,
            events: input
                .events
                .map(|list| list.into_iter().map(map_event).collect()),
            project: input.project,
            enabled: input.enabled,
        })
        .await
        .map_err(map_error)
}

pub(super) fn update() -> CapabilityDefinition<Context> {
    catalog::notification_update::<Context>()
        .run(|input, call| async move {
            finish(update_sink(call.context().notifications(), input).await)
        })
        .untyped()
}

async fn update_sink(
    store: Result<&dyn NotificationStore, Refused>,
    input: NotificationUpdateInput,
) -> Result<NotificationSinkSummary, Refused> {
    store?
        .update(UpdateNotificationSink {
            id: input.id,
            name: input.name,
            url: input.url,
            format: input.format.map(map_format),
            secret: input.secret,
            clear_secret: input.clear_secret.unwrap_or(false),
            events: input
                .events
                .map(|list| list.into_iter().map(map_event).collect()),
            project: input.project,
            clear_project: input.clear_project.unwrap_or(false),
            enabled: input.enabled,
        })
        .await
        .map_err(map_error)
}

pub(super) fn delete() -> CapabilityDefinition<Context> {
    catalog::notification_delete::<Context>()
        .run(|input, call| async move {
            finish(delete_sink(call.context().notifications(), input).await)
        })
        .untyped()
}

async fn delete_sink(
    store: Result<&dyn NotificationStore, Refused>,
    input: NotificationDeleteInput,
) -> Result<NotificationDeleted, Refused> {
    let deleted = store?.delete(&input.id).await.map_err(map_error)?;
    Ok(NotificationDeleted {
        id: input.id,
        deleted,
    })
}

pub(super) fn test() -> CapabilityDefinition<Context> {
    catalog::notification_test::<Context>()
        .run(|input, call| async move {
            finish(test_sink(call.context().notifications(), input).await)
        })
        .untyped()
}

async fn test_sink(
    store: Result<&dyn NotificationStore, Refused>,
    input: NotificationTestInput,
) -> Result<NotificationTestResult, Refused> {
    store?.test(&input.id).await.map_err(map_error)
}
