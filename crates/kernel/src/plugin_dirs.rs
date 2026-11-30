//! The folders the core itself uses for plugins and keeps out of their reach (stage 4 §16: moved out of the
//! `process` and `transfer` modules, which a kind of device may leave out).

use std::path::{Path, PathBuf};

use crate::kernel::Inner;
use crate::manifest::Plugin;
use crate::util::{denied, internal, KResult};

/// A plugin's own folder inside the workspace folder.
pub const PLUGIN_DATA: &str = "plugin-data";

impl Inner {
    /// `plugin-data/<id>/` (created on first use, with `bin/` and `tmp/`).
    pub fn plugin_data_dir(&self, plugin: &str) -> KResult<PathBuf> {
        let d = self.ws.dir.join(PLUGIN_DATA).join(plugin);
        for sub in ["bin", "tmp"] {
            std::fs::create_dir_all(d.join(sub)).map_err(internal)?;
        }
        Ok(d)
    }

    /// The data folder (the workspace folder, the data root above `workspaces/`, the plugins folder): nothing is
    /// written into it from outside (§3.5).
    pub(crate) fn data_roots(&self) -> Vec<PathBuf> {
        let mut out = vec![self.ws.dir.clone(), self.registry.root().to_path_buf()];
        if let Some(parent) = self.ws.dir.parent() {
            if parent.file_name().is_some_and(|n| n == "workspaces") {
                out.extend(parent.parent().map(Path::to_path_buf));
            }
        }
        out.into_iter().map(|p| std::fs::canonicalize(&p).unwrap_or(p)).collect()
    }

    /// A path a run reads or writes (a transfer's file, a data file named by an output): the plugin's own folder
    /// (relative paths, and absolute ones inside it), else its granted folders (`requires.files`).
    pub(crate) fn transfer_end(&self, p: &Plugin, raw: &str) -> KResult<(Vec<PathBuf>, String)> {
        let own = self.plugin_data_dir(&p.id)?.canonicalize().map_err(internal)?;
        let abs = if std::path::Path::new(raw).is_absolute() { raw.to_string() } else { own.join(raw).display().to_string() };
        let own_dir = own.clone();
        let mine = vec![own];
        match crate::files::resolve(&mine, &abs) {
            // Review #13: never the plugin's own programs (`bin/`).
            Ok(real) if in_own_bin(&own_dir, &real) => return Err(denied("ownPrograms")),
            Ok(_) => return Ok((mine, abs)),
            // Relative paths never leave the own folder.
            Err(e) if !std::path::Path::new(raw).is_absolute() => return Err(e),
            Err(_) => {}
        }
        if !p.manifest.requires.files {
            return Err(denied("notRequested"));
        }
        let grants: Vec<PathBuf> = self.folder_grants(&p.id)?.into_iter().map(PathBuf::from).collect();
        if let Ok(real) = crate::files::resolve(&grants, &abs) {
            if self.data_roots().iter().any(|d| real.starts_with(d)) {
                return Err(denied("insideDataDir"));
            }
        }
        Ok((grants, abs))
    }

    /// Who a plugin id's prefix belongs to (插-19): the official publisher for the prefixes of the plugins that come
    /// with OneDesk, else the record of the first signed plugin under it. `(root fingerprint, name)`.
    pub(crate) fn prefix_owner(&self, id: &str) -> Option<(String, String)> {
        let prefix = crate::publishers::prefix_of(id)?;
        if let Some(o) = self.official_prefix_owner(&prefix) {
            return Some((o, "OneDesk".into()));
        }
        let p = crate::publishers::read(self.registry.root())?;
        let r = p.prefixes.get(&prefix)?;
        let name = p.plugins.get(&r.first_plugin).map(|x| x.name.clone()).unwrap_or_default();
        Some((r.root.clone(), name))
    }

    /// The official publisher, for the prefixes of the plugins that come with OneDesk.
    pub(crate) fn official_prefix_owner(&self, prefix: &str) -> Option<String> {
        let official = self.cfg.official.clone()?;
        self.cfg.builtin.iter().filter_map(|b| b.split('@').next()).any(|id| crate::publishers::prefix_of(id).as_deref() == Some(prefix)).then_some(official)
    }
}

/// Whether `real` is in the plugin's own programs folder (`bin/`), which no file call reaches (review #13).
pub(crate) fn in_own_bin(own: &std::path::Path, real: &std::path::Path) -> bool {
    real.strip_prefix(own)
        .ok()
        .and_then(|rest| rest.components().next())
        .is_some_and(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case("bin"))
}
