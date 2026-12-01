//! Stable authorization decisions; callers must authenticate before using them.
use uuid::Uuid;

/// A confidential caller may inspect only tokens belonging to its registered app.
/// Client identifiers and context hashes alone do not prove authentication.
pub fn application_binding(
    caller_application: Uuid,
    token_application: Uuid,
    requested_code: &str,
    audience: &str,
) -> bool {
    caller_application == token_application && requested_code == audience
}
