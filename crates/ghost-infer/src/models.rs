//! Where Ghost's small bundled model file lives: Silero VAD (`silero_vad.onnx`).
//!
//! `scripts/models.sh` fetches it pinned by SHA-256. Looked for in order:
//! 1. `GHOST_MODELS_DIR`, when set.
//! 2. The bundle's resources beside the running executable (`/usr/lib/heka-ghost-desktop/models/<file>`).
//! 3. Ghost's cache, `${GHOST_CACHE_DIR:-~/.cache/ghost}/models/<file>`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::runtime::{ghost_cache, non_empty, resources_beside};
use crate::{InferError, Result};

/// Silero VAD (`silero_vad.onnx`).
pub const SILERO: &str = "silero_vad.onnx";
/// Small model files `scripts/models.sh` fetches.
pub const FILES: [&str; 1] = [SILERO];
/// The operator's or a test's own folder of models, honoured first.
pub const ENV_VAR: &str = "GHOST_MODELS_DIR";
/// What fetches the small models into the cache.
pub const SCRIPT: &str = "scripts/models.sh";
/// Their folder under the bundle's resources and under Ghost's cache.
pub const FOLDER: &str = "models";

/// The files' folder in the bundle, for the executable at `exe`:
/// `<dir of exe>/../lib/heka-ghost-desktop/models`.
pub fn bundle_dir(exe: &Path) -> Option<PathBuf> {
    Some(resources_beside(exe.parent()?)?.join(FOLDER))
}

/// The files' folder in Ghost's cache: `GHOST_CACHE_DIR`, else `~/.cache/ghost`, then `models/`.
pub fn cache_dir(cache_dir: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    Some(ghost_cache(cache_dir, home)?.join(FOLDER))
}

/// The file `name` to load, from what the process offers.
pub fn resolve(
    name: &str,
    env: impl Fn(&str) -> Option<OsString>,
    exe: Option<&Path>,
    home: Option<&Path>,
) -> Result<PathBuf> {
    if let Some(dir) = non_empty(env(ENV_VAR)) {
        return Ok(dir.join(name));
    }
    let bundle = exe.and_then(bundle_dir).map(|d| d.join(name));
    if let Some(path) = &bundle
        && path.is_file()
    {
        return Ok(path.clone());
    }
    let cache_root = non_empty(env("GHOST_CACHE_DIR"));
    let cache = cache_dir(cache_root.as_deref(), home).map(|d| d.join(name));
    if let Some(path) = &cache
        && path.is_file()
    {
        return Ok(path.clone());
    }
    let looked = [bundle, cache]
        .into_iter()
        .flatten()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(InferError::Model(format!(
        "{name} was not found (looked in {looked}); \
         run {SCRIPT} to fetch it into Ghost's cache, or set {ENV_VAR} to a folder that has it"
    )))
}

/// `resolve` over this process: its environment, its executable and `HOME`.
pub fn resolve_for_process(name: &str) -> Result<PathBuf> {
    let exe = std::env::current_exe().ok();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    resolve(
        name,
        |var| std::env::var_os(var),
        exe.as_deref(),
        home.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::tests::{env, layout, put};

    #[test]
    fn model_lookup_uses_the_explicit_folder_then_resolves_each_file_in_bundle_or_cache() {
        let l = layout();
        let bundle = l.bundle.join(FOLDER);
        let cache = l.home_cache.join(FOLDER);
        let find = |file: &str, vars: &[(&str, &str)]| {
            resolve(file, env(vars), Some(&l.exe), Some(&l.home)).unwrap()
        };
        let custom = [("GHOST_CACHE_DIR", l.other_cache.to_str().unwrap())];
        let home = put(&cache, SILERO);
        let other = put(&l.other_cache.join(FOLDER), SILERO);
        assert_eq!(find(SILERO, &custom), other);
        assert_eq!(find(SILERO, &[("GHOST_CACHE_DIR", "")]), home);

        let bundled = put(&bundle, SILERO);
        assert_eq!(find(SILERO, &custom), bundled);
        assert_eq!(find(SILERO, &[(ENV_VAR, "")]), bundled);
        // An explicit folder wins even if it does not exist.
        let own = l.home.join("mine");
        assert_eq!(
            find(SILERO, &[(ENV_VAR, own.to_str().unwrap())]),
            own.join(SILERO)
        );
    }

    #[test]
    fn nothing_found_is_an_error_naming_the_script_and_the_variable_not_a_panic() {
        let l = layout();
        let err = resolve(SILERO, env(&[]), Some(&l.exe), Some(&l.home)).unwrap_err();
        let text = err.to_string();
        assert!(text.contains(SCRIPT), "{text}");
        assert!(text.contains(ENV_VAR), "{text}");
        assert!(text.contains(SILERO), "{text}");
        assert!(
            text.contains(&l.bundle.join(FOLDER).join(SILERO).display().to_string()),
            "{text}"
        );
        assert!(
            text.contains(&l.home_cache.join(FOLDER).join(SILERO).display().to_string()),
            "{text}"
        );
        // No executable and no home either.
        let err = resolve(SILERO, env(&[]), None, None).unwrap_err();
        assert!(matches!(err, InferError::Model(_)));
    }

    #[test]
    fn the_paths_are_the_documented_ones() {
        assert_eq!(
            bundle_dir(Path::new("/usr/bin/ghostd")).unwrap(),
            PathBuf::from("/usr/lib/heka-ghost-desktop/models")
        );
        assert_eq!(
            bundle_dir(Path::new("/tmp/app.AppDir/usr/bin/ghostd")).unwrap(),
            PathBuf::from("/tmp/app.AppDir/usr/lib/heka-ghost-desktop/models")
        );
        assert!(bundle_dir(Path::new("ghostd")).is_none());
        assert_eq!(
            cache_dir(None, Some(Path::new("/home/op"))).unwrap(),
            PathBuf::from("/home/op/.cache/ghost/models")
        );
        assert_eq!(
            cache_dir(Some(Path::new("/tmp/c")), Some(Path::new("/home/op"))).unwrap(),
            PathBuf::from("/tmp/c/models")
        );
        assert!(cache_dir(None, None).is_none());
        assert_eq!(FILES, ["silero_vad.onnx"]);
    }
}
