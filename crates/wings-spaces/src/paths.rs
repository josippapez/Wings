//! Windows' path rules are `wings_plugins::paths`, one for every crate; here is what a project's id adds.

pub use wings_plugins::paths::*;

/// The form a project's path is kept and compared in: `plain_str`, but a path with no drive and no server
/// (`/work/app`), which Windows gives nobody, is left as it is.
pub fn id_form(path: &str) -> String {
    if path.starts_with('/') && !path.starts_with("//") {
        return path.to_string();
    }
    plain_str(path)
}
