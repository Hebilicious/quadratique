use std::sync::LazyLock;

use serde_json::Value;

use crate::domain::Workflow;

pub const CATALOG_JSON: &str = include_str!("quadratique.acidcat.json");

/// The interface of this build: the 64-bit FNV-1a hash of the catalog JSON it serves. Two builds with the same catalog
/// have the same interface. FNV-1a is written out here because its value must never change with the Rust version.
pub fn interface() -> String {
    let hash = CATALOG_JSON
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("fnv1a64:{hash:016x}")
}

static CATALOG: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(CATALOG_JSON).expect("the catalog of Quadratique is JSON")
});

fn member<'a>(value: &'a Value, path: &str) -> &'a Value {
    value
        .pointer(path)
        .unwrap_or_else(|| panic!("the catalog has no {path}"))
}

pub fn default_workflow() -> Result<Workflow, String> {
    let workflow: Workflow = serde_json::from_value(
        member(&CATALOG, "/$defs/Workflow/default").clone(),
    )
    .map_err(|error| format!("the catalog's default workflow is not a workflow: {error}"))?;
    workflow
        .validate()
        .map_err(|failure| format!("the catalog's default workflow is invalid: {failure:?}"))?;
    Ok(workflow)
}

pub(crate) fn max_items(path: &str) -> usize {
    let limit = member(&CATALOG, &format!("/$defs/{path}/maxItems"));
    limit
        .as_u64()
        .and_then(|limit| usize::try_from(limit).ok())
        .unwrap_or_else(|| panic!("{path} of the catalog has no maxItems that fits a usize"))
}

pub fn input_refusal(capability: &str, input: &Value) -> Option<String> {
    let mut schema = member(&CATALOG, &format!("/capabilities/{capability}/input")).clone();
    schema["$defs"] = types();
    let validator =
        jsonschema::validator_for(&schema).expect("a capability's input is a JSON Schema");
    let issues: Vec<String> = validator
        .iter_errors(input)
        .map(|error| format!("{}: {error}", error.instance_path()))
        .collect();
    (!issues.is_empty()).then(|| issues.join("; "))
}

pub fn types() -> Value {
    member(&CATALOG, "/$defs").clone()
}
