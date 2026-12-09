pub const WEB_TARGET: &str = "web";
pub const WEB_BASE: &str = "/web";
pub const WEBMCP_TARGET: &str = "webmcp";
pub const WEBMCP_BASE: &str = "/webmcp";

pub const CONTENT_SECURITY_POLICY: &str =
    "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

pub fn is_deep_link(path: &str) -> bool {
    if path.contains("//") {
        return false;
    }
    let path = path
        .strip_suffix('/')
        .filter(|rest| !rest.is_empty())
        .unwrap_or(path);
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    let page = |part: &str| matches!(part, "board" | "history");
    match parts.as_slice() {
        [""] | ["now"] | ["all"] => true,
        ["all", part] => page(part),
        ["projects", key] | ["issues", key] => !key.is_empty(),
        ["projects", key, part] => !key.is_empty() && page(part),
        _ => false,
    }
}
