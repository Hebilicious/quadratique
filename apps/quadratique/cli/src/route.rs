use std::collections::BTreeSet;

use serde_json::Value;

/// The MCP tool that an agent in a sandbox calls in place of a command that cannot reach the server.
pub enum McpTool {
    Offered(String),
    /// A command-line call over several issues, whose MCP tool takes one issue.
    OnePerIssue(String),
    Absent,
}

/// The MCP tools of the catalog, to name one in place of a forwarded call.
pub struct McpTools(BTreeSet<String>);

impl McpTools {
    pub fn of(catalog: &Value) -> McpTools {
        McpTools(
            catalog
                .get("capabilities")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter(|(_, spec)| in_audience(spec, "mcp"))
                .map(|(id, _)| id.clone())
                .collect(),
        )
    }

    /// The tool for a call of the capability `id` with `input`.
    pub fn for_call(&self, id: &str, input: &Value) -> McpTool {
        if self.0.contains(id) {
            return McpTool::Offered(id.to_owned());
        }
        let one = one_issue(id);
        if !self.0.contains(&one) {
            return McpTool::Absent;
        }
        let several = input["issue"]
            .as_array()
            .is_some_and(|issues| issues.len() > 1);
        if several {
            McpTool::OnePerIssue(one)
        } else {
            McpTool::Offered(one)
        }
    }
}

/// A command-line capability over several issues, such as `issues.finish`, has an MCP tool for
/// one issue in its place, such as `issue.finish`.
fn one_issue(id: &str) -> String {
    match id.strip_prefix("issues.") {
        Some(verb) => format!("issue.{verb}"),
        None => id.to_owned(),
    }
}

fn in_audience(spec: &Value, target: &str) -> bool {
    spec["audience"]
        .as_array()
        .is_some_and(|audience| audience.iter().any(|each| each == target))
}
