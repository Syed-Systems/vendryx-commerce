//! HTML rendering with engine-owned partials and theme-local templates.

use minijinja::{AutoEscape, Environment, Error, ErrorKind};
use std::fs;
use std::path::{Path, PathBuf};

/// Builds the autoescaping template environment for an installed theme.
pub fn environment(theme_directory: &Path) -> Environment<'static> {
    let templates = theme_directory.join("templates");
    let root = templates
        .canonicalize()
        .ok()
        .filter(|path| path == &templates && path.is_dir());
    let mut environment = Environment::new();
    environment.set_auto_escape_callback(|_| AutoEscape::Html);
    environment.set_loader(move |name| {
        match name {
            "core/attribution.html.j2" => {
                return Ok(Some(
                    include_str!("../templates/core/attribution.html.j2").to_owned(),
                ));
            }
            name if name.starts_with("core/") => return Ok(None),
            _ => {}
        }

        let Some(root) = &root else {
            return Ok(None);
        };
        let Some(path) = template_path(root, name) else {
            return Ok(None);
        };
        match fs::read_to_string(path) {
            Ok(source) => Ok(Some(source)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(Error::new(
                ErrorKind::InvalidOperation,
                "could not read theme template",
            )
            .with_source(error)),
        }
    });
    environment
}

fn template_path(root: &Path, name: &str) -> Option<PathBuf> {
    if name.split('/').any(|part| {
        part.is_empty()
            || part == "."
            || part == ".."
            || !part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    }) {
        return None;
    }
    let path = root.join(name);
    let resolved = path.canonicalize().ok()?;
    (resolved == path && resolved.is_file()).then_some(resolved)
}
