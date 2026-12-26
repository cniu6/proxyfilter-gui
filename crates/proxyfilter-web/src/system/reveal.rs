use std::io;
use std::path::Path;

/// Shows the file on the computer that runs the program.
pub(crate) fn reveal_file(path: &Path) -> io::Result<()> {
    super::on_server("reveal_file", serde_json::json!(path))
}
