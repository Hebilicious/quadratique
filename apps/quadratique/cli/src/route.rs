use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

const HELP_FLAGS: [&str; 2] = ["--help", "-h"];
const OUTPUT_FLAG: &str = "--json";

/// The capabilities that 0.2 renamed, by their old name. The old names still answer, until the
/// release after 0.2.
const RENAMED: [(&str, &str); 2] = [
    ("issue.close", "issue.finish"),
    ("issues.close", "issues.finish"),
];

/// The capabilities over several issues, which take no human's words: those settle one issue.
const SEVERAL: [&str; 2] = ["issues.finish", "issues.close"];

/// The inputs of the human's words, which only the one-issue capabilities take.
const HUMAN_WORD_FLAGS: [&str; 2] = ["humanWords", "confidence"];

/// What a command called by an old name adds on standard error, after its answer.
pub const RENAMED_POINTER: &str =
    "quadratique: `close` is now `finish`; `close` goes away in the release after 0.2.";

pub struct Words {
    aliases: BTreeMap<String, String>,
    default: Option<String>,
}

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
        let id = new_name(id);
        if self.0.contains(&id) {
            return McpTool::Offered(id);
        }
        let one = one_issue(&id);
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

impl Words {
    pub fn of(catalog: &Value, target: &str) -> Words {
        let cli = catalog.pointer(&format!("/targets/{target}/options/cli"));
        let aliases: BTreeMap<String, String> = cli
            .and_then(|cli| cli["aliases"].as_object())
            .into_iter()
            .flatten()
            .filter_map(|(word, alias)| {
                Some((word.clone(), alias["capability"].as_str()?.to_owned()))
            })
            .collect();
        let default = cli.and_then(|cli| cli["default"].as_str()).map(|word| {
            aliases
                .get(word)
                .cloned()
                .unwrap_or_else(|| word.to_owned())
        });
        Words { aliases, default }
    }

    /// Whether the command calls a capability by the name it had before 0.2.
    pub fn renamed(&self, args: &[String]) -> bool {
        self.capability(args)
            .is_some_and(|id| RENAMED.iter().any(|(old, _)| *old == id))
    }

    /// The usage error of a command over several issues that is given the human's words: the
    /// generated command line would only call the flag unknown, so this one also names the
    /// command that takes it. One line, as the command line writes a usage error.
    pub fn human_words_on_several(&self, args: &[String]) -> Option<String> {
        let words = command_words(args);
        if words.iter().any(|word| HELP_FLAGS.contains(word)) {
            return None;
        }
        let called = self.capability(args)?;
        if !SEVERAL.contains(&called.as_str()) {
            return None;
        }
        let flag = words.iter().find_map(|word| {
            let name = word.strip_prefix("--")?;
            let name = name.split_once('=').map_or(name, |(name, _)| name);
            HUMAN_WORD_FLAGS.contains(&name).then_some(name)
        })?;
        Some(format!(
            "Unknown flag --{flag}. The human's words settle one issue: give them to `quadratique issue finish`."
        ))
    }

    /// The capability that the command calls, if any.
    fn capability(&self, args: &[String]) -> Option<String> {
        let words = command_words(args);
        match words[..] {
            [] => self.default.clone(),
            ["list" | "watch", ..] => None,
            ["call", id, ..] => Some(id.to_owned()),
            [first, ..] if self.aliases.contains_key(first) => self.aliases.get(first).cloned(),
            [noun, verb, ..] => Some(format!("{noun}.{verb}")),
            _ => None,
        }
    }
}

fn new_name(id: &str) -> String {
    RENAMED
        .iter()
        .find(|(old, _)| *old == id)
        .map_or(id, |(_, new)| new)
        .to_owned()
}

/// A command-line capability over several issues, such as `issues.finish`, has an MCP tool for
/// one issue in its place, such as `issue.finish`.
fn one_issue(id: &str) -> String {
    match id.strip_prefix("issues.") {
        Some(verb) => format!("issue.{verb}"),
        None => id.to_owned(),
    }
}

fn command_words(args: &[String]) -> Vec<&str> {
    let args = args.strip_prefix(&["--".to_owned()]).unwrap_or(args);
    args.iter()
        .map(String::as_str)
        .take_while(|arg| *arg != "--")
        .filter(|arg| *arg != OUTPUT_FLAG)
        .collect()
}

fn in_audience(spec: &Value, target: &str) -> bool {
    spec["audience"]
        .as_array()
        .is_some_and(|audience| audience.iter().any(|each| each == target))
}
