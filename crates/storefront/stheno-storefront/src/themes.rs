//! Runtime loading for tokenized storefront themes.
use crate::schema::{parse_manifest, ThemeManifest};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const INCLUDE_STARTER_ENV: &str = "STHENO_THEMES_INCLUDE_STARTER";

/// A validated theme manifest and its on-disk directory.
#[derive(Debug)]
pub struct LoadedTheme {
    manifest: ThemeManifest,
    directory: PathBuf,
    assets_dir: Option<PathBuf>,
    source_folder: String,
}

impl LoadedTheme {
    /// The canonical ID declared by this theme's manifest.
    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    /// The validated manifest used by the renderer.
    pub fn manifest(&self) -> &ThemeManifest {
        &self.manifest
    }

    /// The canonical directory containing this theme.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Returns the content-hashed URL for a regular file inside this theme's assets directory.
    pub fn asset_url(&self, path: &str) -> Option<String> {
        crate::assets::asset_url(self, path)
    }

    pub(crate) fn assets_dir(&self) -> Option<&Path> {
        self.assets_dir.as_deref()
    }
}

/// Validated themes available to the storefront renderer and asset router.
#[derive(Debug, Default)]
pub struct ThemeRegistry {
    themes: BTreeMap<String, LoadedTheme>,
    aliases: BTreeMap<String, String>,
}

impl ThemeRegistry {
    /// Loads the pack directory configured for the running engine.
    pub fn load_configured() -> Self {
        let directory = std::env::var_os("STHENO_THEMES_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("themes"));
        Self::load(&directory)
    }

    /// Loads each immediate theme directory containing a valid theme.json.
    ///
    /// Directories beginning with an underscore are included only when
    /// STHENO_THEMES_INCLUDE_STARTER=1. The reserved _starter directory must
    /// declare the canonical manifest ID starter; lookups can then use either
    /// starter or the explicit _starter alias.
    pub fn load(dir: &Path) -> Self {
        let include_starter = std::env::var(INCLUDE_STARTER_ENV).is_ok_and(|value| value == "1");
        let root = match dir.canonicalize() {
            Ok(root) if root.is_dir() => root,
            Ok(_) => {
                tracing::error!(path = %dir.display(), "theme root is not a directory");
                return Self::default();
            }
            Err(error) => {
                tracing::error!(path = %dir.display(), %error, "could not resolve theme root");
                return Self::default();
            }
        };

        let entries = match fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(error) => {
                tracing::error!(path = %root.display(), %error, "could not read theme root");
                return Self::default();
            }
        };

        let mut directories = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    tracing::error!(path = %root.display(), %error, "could not read theme directory entry");
                    continue;
                }
            };
            let folder = match entry.file_name().into_string() {
                Ok(folder) => folder,
                Err(_) => {
                    tracing::error!(path = %entry.path().display(), "theme folder name is not UTF-8");
                    continue;
                }
            };
            if folder.starts_with('_') && !include_starter {
                continue;
            }
            match entry.file_type() {
                Ok(file_type) if file_type.is_dir() => {
                    directories.push((folder, entry.path()));
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::error!(path = %entry.path().display(), %error, "could not inspect theme directory entry");
                }
            }
        }
        directories.sort_by(|left, right| left.0.cmp(&right.0));

        let mut grouped: BTreeMap<String, Vec<LoadedTheme>> = BTreeMap::new();
        for (folder, directory) in directories {
            let resolved_directory = match directory.canonicalize() {
                Ok(path) if path.starts_with(&root) && path.is_dir() => path,
                Ok(_) => {
                    tracing::error!(path = %directory.display(), "theme directory resolves outside the theme root");
                    continue;
                }
                Err(error) => {
                    tracing::error!(path = %directory.display(), %error, "could not resolve theme directory");
                    continue;
                }
            };
            let manifest_path = resolved_directory.join("theme.json");
            match fs::symlink_metadata(&manifest_path) {
                Ok(metadata) if metadata.is_file() => {}
                Ok(_) => {
                    tracing::error!(path = %manifest_path.display(), "theme manifest is not a regular file");
                    continue;
                }
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => {
                    tracing::error!(path = %manifest_path.display(), %error, "could not inspect theme manifest");
                    continue;
                }
            };

            let resolved_manifest = match manifest_path.canonicalize() {
                Ok(path) if path.starts_with(&resolved_directory) => path,
                Ok(_) => {
                    tracing::error!(path = %manifest_path.display(), "theme manifest resolves outside its directory");
                    continue;
                }
                Err(error) => {
                    tracing::error!(path = %manifest_path.display(), %error, "could not resolve theme manifest");
                    continue;
                }
            };
            let manifest_json = match fs::read_to_string(&resolved_manifest) {
                Ok(json) => json,
                Err(error) => {
                    tracing::error!(path = %resolved_manifest.display(), %error, "could not read theme manifest");
                    continue;
                }
            };
            let manifest = match parse_manifest(&manifest_json) {
                Ok(manifest) => manifest,
                Err(errors) => {
                    tracing::error!(path = %resolved_manifest.display(), ?errors, "invalid theme manifest; skipping theme");
                    continue;
                }
            };

            if folder == "_starter" && manifest.id != "starter" {
                tracing::error!(
                    path = %resolved_directory.display(),
                    id = %manifest.id,
                    "the _starter directory must declare manifest ID starter"
                );
                continue;
            }

            let assets_dir = load_assets_dir(&resolved_directory);
            grouped
                .entry(manifest.id.clone())
                .or_default()
                .push(LoadedTheme {
                    manifest,
                    directory: resolved_directory,
                    assets_dir,
                    source_folder: folder,
                });
        }

        let mut registry = Self::default();
        let mut starter_loaded = false;
        for (id, mut candidates) in grouped {
            if candidates.len() != 1 {
                tracing::error!(
                    id = %id,
                    count = candidates.len(),
                    "duplicate theme manifest ID; skipping all conflicting themes"
                );
                continue;
            }
            let Some(theme) = candidates.pop() else {
                continue;
            };
            if theme.source_folder == "_starter" {
                starter_loaded = true;
            }
            registry.themes.insert(id, theme);
        }
        if starter_loaded {
            registry
                .aliases
                .insert("_starter".to_owned(), "starter".to_owned());
        }
        registry
    }

    /// Looks up a theme by its canonical manifest ID or the opted-in _starter alias.
    pub fn get(&self, id: &str) -> Option<&LoadedTheme> {
        let canonical_id = self.aliases.get(id).map_or(id, String::as_str);
        self.themes.get(canonical_id)
    }

    /// Returns the sorted canonical manifest IDs of all loaded themes.
    pub fn ids(&self) -> Vec<String> {
        self.themes.keys().cloned().collect()
    }
}

fn load_assets_dir(theme_dir: &Path) -> Option<PathBuf> {
    let path = theme_dir.join("assets");
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
        Ok(_) => {
            tracing::error!(path = %path.display(), "theme assets path is not a real directory");
            return None;
        }
        Err(error) if error.kind() == ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::error!(path = %path.display(), %error, "could not inspect theme assets directory");
            return None;
        }
    }

    match path.canonicalize() {
        Ok(path) if path.starts_with(theme_dir) && path.is_dir() => Some(path),
        Ok(_) => {
            tracing::error!(path = %path.display(), "theme assets directory resolves outside its theme");
            None
        }
        Err(error) => {
            tracing::error!(path = %path.display(), %error, "could not resolve theme assets directory");
            None
        }
    }
}
