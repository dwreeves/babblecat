//! Data for tests: a made-up miniature of the game that is always there, and
//! the installed game for the tests that check against the real thing.

use crate::data::{Db, resolve};
use crate::semantic::Semantic;
use std::path::Path;

/// The words of `tests/fixture`.
pub(crate) fn fixture() -> Db {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixture");
    // The fixture never touches the cache: that is for the installed game.
    let paths = resolve(Some(&dir)).unwrap();
    Db::load(crate::data::GamePaths { cache: None, save: Some(dir.join("save")), ..paths }).unwrap()
}

/// Semantic data for the fixture. SOUP, FIRE and STONE each get a bonus from
/// HOT, NEW, FRY and BURN through their vectors; MINE from OLD and RETAIN
/// through the pair list.
pub(crate) fn fixture_semantic(db: &Db) -> Semantic {
    let vectors = [
        ("soup", [9, 2, 0, 1]),
        ("fire", [8, 0, 3, 0]),
        ("stone", [1, 7, 2, 0]),
        ("hot", [9, 1, 1, 0]),
        ("new", [0, 5, 5, 1]),
        ("fry", [7, 0, 2, 2]),
        ("burn", [6, 1, 4, 0]),
    ];
    Semantic::from_vectors(db, &vectors, "mine\told retain\n")
}

/// The installed game. Tests that use it are `#[ignore]`d, and fail when run without it.
pub(crate) fn game() -> Db {
    let paths = resolve(None).expect("this test needs the game installed");
    Db::load(paths).unwrap()
}
