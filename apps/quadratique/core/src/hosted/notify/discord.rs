use serde_json::{Value, json};

use super::{
    DECISION_NEEDED_LABEL, FormattedPayload, Notification, NotificationEvent, WebhookFormatter,
    format_actor_label, format_assignee_label, format_priority, truncate_chars,
};

const COLOR_HUMAN_ASSIGNED: u32 = 0x3B82F6;
const COLOR_DECISION_NEEDED: u32 = 0xF59E0B;
const COLOR_REVIEW_REQUESTED: u32 = 0x8B5CF6;
const COLOR_CHECKS_FAILED: u32 = 0xEF4444;
const TITLE_MAX: usize = 256;
const DESCRIPTION_MAX: usize = 1024;

#[derive(Clone, Copy, Debug, Default)]
pub struct DiscordWebhookFormatter;

impl WebhookFormatter for DiscordWebhookFormatter {
    fn kind(&self) -> &'static str {
        "discord"
    }

    fn format(&self, notification: &Notification) -> FormattedPayload {
        let title = truncate_chars(
            &format!("[{}] {}", notification.issue.id, notification.issue.title),
            TITLE_MAX,
        );
        let actor_label = format_actor_label(&notification.actor);
        let assignee_label = format_assignee_label(notification.issue.assignee.as_ref());
        let description = truncate_chars(
            &event_description(notification, &actor_label, &assignee_label),
            DESCRIPTION_MAX,
        );

        let mut embed = serde_json::Map::new();
        embed.insert("title".into(), Value::String(title));
        embed.insert("description".into(), Value::String(description));
        if let Some(url) = &notification.url {
            embed.insert("url".into(), Value::String(url.clone()));
        }
        embed.insert("color".into(), Value::from(event_color(notification.event)));
        embed.insert(
            "fields".into(),
            json!([
                { "name": "Issue", "value": notification.issue.id, "inline": true },
                { "name": "Project", "value": notification.issue.project, "inline": true },
                { "name": "Status", "value": notification.issue.status, "inline": true },
                { "name": "Priority", "value": format_priority(notification.issue.priority), "inline": true },
                { "name": "Assignee", "value": assignee_label, "inline": true },
                { "name": "Actor", "value": actor_label, "inline": true },
            ]),
        );
        embed.insert(
            "footer".into(),
            json!({ "text": format!("Quadratique · {}", notification.event.as_str()) }),
        );
        if !notification.at.is_empty() {
            embed.insert("timestamp".into(), Value::String(notification.at.clone()));
        }

        let body = serde_json::to_string(&json!({ "embeds": [Value::Object(embed)] }))
            .unwrap_or_else(|_| "{}".to_owned());

        FormattedPayload {
            content_type: "application/json",
            headers: Vec::new(),
            body,
        }
    }
}

fn event_color(event: NotificationEvent) -> u32 {
    match event {
        NotificationEvent::HumanAssigned => COLOR_HUMAN_ASSIGNED,
        NotificationEvent::DecisionNeeded => COLOR_DECISION_NEEDED,
        NotificationEvent::ReviewRequested => COLOR_REVIEW_REQUESTED,
        NotificationEvent::ChecksFailed => COLOR_CHECKS_FAILED,
    }
}

fn event_description(notification: &Notification, actor: &str, assignee: &str) -> String {
    match notification.event {
        NotificationEvent::HumanAssigned => {
            format!("Assigned to **{assignee}** by `{actor}`.")
        }
        NotificationEvent::DecisionNeeded => {
            format!("Label `{DECISION_NEEDED_LABEL}` added by `{actor}`.")
        }
        NotificationEvent::ReviewRequested => {
            format!(
                "Review requested (moved to `{}`) by `{actor}`.",
                notification.issue.status
            )
        }
        NotificationEvent::ChecksFailed => match notification.commit.reason.as_deref() {
            Some(reason) if !reason.trim().is_empty() => {
                format!("Post-merge checks failed: {}", reason.trim())
            }
            _ => "Post-merge checks failed.".to_owned(),
        },
    }
}
