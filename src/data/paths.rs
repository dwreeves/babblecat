//! Finds the game's data files in a Steam install.

#[cfg(feature = "native")]
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// Where the game keeps its data.
#[derive(Clone)]
pub(crate) struct GamePaths {
    /// The `StreamingAssets` folder: the JSON files and word lists.
    pub(crate) streaming: PathBuf,
    /// `resources.assets`, which packs the semantic vectors.
    pub(crate) resources: PathBuf,
    /// Where what is worked out from the game files is kept between runs;
    /// `None` to work it all out afresh and keep nothing.
    pub(crate) cache: Option<PathBuf>,
    /// The game's save folder, if one was found: what the player has done.
    pub(crate) save: Option<PathBuf>,
}

impl GamePaths {
    /// No files at all: the data was handed over whole, as on a page.
    pub(crate) fn none() -> GamePaths {
        GamePaths { streaming: PathBuf::new(), resources: PathBuf::new(), cache: None, save: None }
    }
}

/// Where the game keeps the player's save on each platform.
#[cfg(feature = "native")]
pub(crate) fn save_dir() -> Option<PathBuf> {
    const GAME: &str = "EHG/TowersOfBabble";
    let home = dirs::home_dir()?;
    let dirs = [
        home.join("Library/Application Support").join(GAME),
        home.join(".config/unity3d").join(GAME),
        home.join("AppData/LocalLow").join(GAME),
    ];
    dirs.into_iter().find(|dir| dir.join("save.json").is_file())
}

/// The folder the caches are kept in, if this system has a place for one.
#[cfg(feature = "native")]
pub(crate) fn cache_dir() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("babblecat"))
}

/// A file's size and modification time: enough to tell when it has been replaced.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct FileStamp {
    pub(crate) len: u64,
    pub(crate) modified: u64,
}

impl FileStamp {
    /// Zeroes for a file that can't be read.
    pub(crate) fn of(path: &Path) -> FileStamp {
        let Ok(meta) = std::fs::metadata(path) else { return FileStamp::default() };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        FileStamp { len: meta.len(), modified }
    }
}

/// Where Steam puts the game on each platform.
#[cfg(feature = "native")]
fn default_dirs() -> Vec<PathBuf> {
    const GAME: &str = "steamapps/common/Towers of Babble";
    let mut dirs = Vec::new();
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join("Library/Application Support/Steam").join(GAME));
        dirs.push(home.join(".steam/steam").join(GAME));
        dirs.push(home.join(".local/share/Steam").join(GAME));
    }
    dirs.push(PathBuf::from(r"C:\Program Files (x86)\Steam").join(GAME));
    dirs
}

#[cfg(feature = "native")]
fn find_streaming(dir: &Path) -> Option<PathBuf> {
    if dir.join("units.json").is_file() {
        return Some(dir.to_path_buf());
    }
    let mut candidates = vec![
        dir.join("StreamingAssets"),
        dir.join("Data/StreamingAssets"),
        dir.join("Resources/Data/StreamingAssets"),
        dir.join("Contents/Resources/Data/StreamingAssets"),
    ];
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.ends_with(".app") {
                candidates.push(e.path().join("Contents/Resources/Data/StreamingAssets"));
            } else if name.ends_with("_Data") {
                candidates.push(e.path().join("StreamingAssets"));
            }
        }
    }
    candidates.into_iter().find(|c| c.join("units.json").is_file())
}

/// Accepts the Steam install folder, the .app, the Data folder or `StreamingAssets` itself.
#[cfg(feature = "native")]
pub(crate) fn resolve(dir: Option<&Path>) -> Result<GamePaths> {
    let streaming = match dir {
        Some(d) => find_streaming(d).with_context(|| format!("no units.json found under {}", d.display()))?,
        None => match default_dirs().iter().find_map(|d| find_streaming(d)) {
            Some(s) => s,
            None => bail!(
                "could not find a Towers of Babble install in the default Steam locations; \
                 pass --game-dir (the folder Steam installed the game into)"
            ),
        },
    };
    let resources = streaming.parent().map_or_default(|p| p.join("resources.assets"));
    Ok(GamePaths { streaming, resources, cache: cache_dir(), save: save_dir() })
}
