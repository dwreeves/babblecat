//! Semantic bonuses, reproduced from the game's `SemanticDB` / `SemanticBuffs`.
//!
//! A modifier gets a semantic bonus on a building when it ranks in the
//! building's top 150 most similar modifiers of its kind (full bonus for the
//! top 50, fading to 60% at rank 150), or in the top 50 of a second "bare"
//! vector set, or when the pair is in a hand-written list. The vectors and the
//! pair list are text assets packed inside `resources.assets`.

use crate::data::{Db, FileStamp, Kind, UnitId};
use anyhow::{Context, Result};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const TOP_N: usize = 150;
const FULL_N: usize = 50;
const BARE_TOP_N: usize = 50;
const MIN_FRACTION: f32 = 0.6;
/// Bonus to a building's word bonuses per fully matching modifier.
pub(crate) const PER_MOD_MAX: f32 = 0.5;

/// A bar no similarity reaches: what a word that isn't a building gets.
const NO_BAR: i32 = i32::MAX;

/// Reads little-endian fields off the front of a byte slice.
struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.rest.split_at_checked(len)?;
        self.rest = rest;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.bytes(1)?.first().copied()
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }

    fn len(&mut self) -> Option<usize> {
        usize::try_from(self.u32()?).ok()
    }
}

/// Finds a Unity `TextAsset` by name: a length-prefixed name, padded to four
/// bytes, followed by a length-prefixed payload.
fn find_asset<'a>(data: &'a [u8], name: &str, magic: Option<&[u8]>) -> Option<&'a [u8]> {
    /// Anything shorter is some other mention of the name.
    const MIN_LEN: usize = 64;
    let mut pattern = u32::try_from(name.len()).ok()?.to_le_bytes().to_vec();
    pattern.extend_from_slice(name.as_bytes());
    memchr::memmem::find_iter(data, &pattern).find_map(|at| {
        let payload = (at + pattern.len() + 3) & !3;
        let mut reader = Reader { rest: data.get(payload..)? };
        let len = reader.len()?;
        let body = reader.bytes(len)?;
        (len >= MIN_LEN && magic.is_none_or(|m| body.starts_with(m))).then_some(body)
    })
}

/// The similarity of two vectors. Ranking spends all its time here.
#[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
#[inline]
fn dot(a: &[i8], b: &[i8]) -> i32 {
    a.iter().zip(b).map(|(&x, &y)| i32::from(i16::from(x) * i16::from(y))).sum()
}

/// The same for a page, sixteen dimensions at a time: left to itself the
/// compiler takes four, and a page has one thread to do it all on.
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn dot(a: &[i8], b: &[i8]) -> i32 {
    use std::arch::wasm32::{
        i8x16, i16x8_extmul_high_i8x16, i16x8_extmul_low_i8x16, i32x4_add, i32x4_extadd_pairwise_i16x8,
        i32x4_extract_lane, i32x4_splat, v128,
    };
    fn lanes(&[a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p]: &[i8; 16]) -> v128 {
        i8x16(a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p)
    }
    let ((a_blocks, a_rest), (b_blocks, b_rest)) = (a.as_chunks::<16>(), b.as_chunks::<16>());
    let mut sums = i32x4_splat(0);
    for (x, y) in a_blocks.iter().zip(b_blocks) {
        let (x, y) = (lanes(x), lanes(y));
        // The product of two bytes fits sixteen bits, and the sum of two of those thirty-two.
        sums = i32x4_add(sums, i32x4_extadd_pairwise_i16x8(i16x8_extmul_low_i8x16(x, y)));
        sums = i32x4_add(sums, i32x4_extadd_pairwise_i16x8(i16x8_extmul_high_i8x16(x, y)));
    }
    let blocks = i32x4_extract_lane::<0>(sums)
        + i32x4_extract_lane::<1>(sums)
        + i32x4_extract_lane::<2>(sums)
        + i32x4_extract_lane::<3>(sums);
    let rest: i32 = a_rest.iter().zip(b_rest).map(|(&x, &y)| i32::from(i16::from(x) * i16::from(y))).sum();
    blocks + rest
}

/// How near `to` is to each of `vectors`, which lie one after another with
/// `dims` (never zero) to a vector.
///
/// Everything that ranks goes through here, and is meant to. A page's engine
/// brings a function up to speed only between calls, so the work has to be in
/// one that is called often; and its build folds a function with one caller
/// back into it, so this one has several.
#[inline(never)]
fn nearness(vectors: &[i8], dims: usize, to: &[i8], out: &mut Vec<i32>) {
    out.clear();
    out.extend(vectors.chunks_exact(dims).map(|vector| dot(vector, to)));
}

/// The two kinds of modifier. Each is ranked only against its own kind.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModKind {
    Quality,
    Action,
}

impl ModKind {
    const ALL: [ModKind; 2] = [ModKind::Quality, ModKind::Action];

    fn of(kind: Kind) -> ModKind {
        if kind == Kind::Action { ModKind::Action } else { ModKind::Quality }
    }
}

/// One value for each kind of modifier.
#[derive(Clone, Copy, Default)]
struct PerKind<T> {
    quality: T,
    action: T,
}

impl<T> PerKind<T> {
    fn get(&self, kind: ModKind) -> &T {
        match kind {
            ModKind::Quality => &self.quality,
            ModKind::Action => &self.action,
        }
    }
}

/// The modifiers of one kind that a building's are ranked among.
#[derive(Default)]
struct Candidates {
    /// Their rows of the set, ascending.
    rows: Vec<usize>,
    /// Their vectors over again, one after another: a ranking reads them all,
    /// and reads them fastest side by side.
    vectors: Vec<i8>,
}

/// A set of word vectors, quantized to a byte a dimension.
struct VectorSet {
    words: Vec<String>,
    /// Every word's vector, one after another.
    vectors: Vec<i8>,
    /// Never zero.
    dims: usize,
    /// Word -> its row.
    index: HashMap<String, usize>,
    candidates: PerKind<Candidates>,
}

impl VectorSet {
    /// Reads the game's `SSV1` or `SSV2` format: a count and a dimension, then
    /// for each word its length-prefixed text, a flags byte (version 2 only)
    /// and its vector.
    fn parse(raw: &[u8], db: &Db) -> Option<VectorSet> {
        let mut reader = Reader { rest: raw };
        let has_flags = match reader.bytes(4)? {
            b"SSV1" => false,
            b"SSV2" => true,
            _ => return None,
        };
        let count = reader.len()?;
        let dims = reader.len().filter(|&dims| dims > 0)?;
        let mut words = Vec::with_capacity(count);
        let mut flags = Vec::with_capacity(count);
        let mut vectors = Vec::with_capacity(count.checked_mul(dims)?);
        for _ in 0..count {
            let len = usize::from(reader.u8()?);
            words.push(String::from_utf8_lossy(reader.bytes(len)?).into_owned());
            flags.push(if has_flags { reader.u8()? } else { 1 });
            vectors.extend(reader.bytes(dims)?.iter().map(|b| b.cast_signed()));
        }
        let index = words.iter().enumerate().map(|(row, word)| (word.clone(), row)).collect();
        let vector = |row: usize| vectors.get(row * dims..(row + 1) * dims).unwrap_or_default();
        let candidates_of = |kind: Kind| -> Candidates {
            let of_kind = |&(_, word): &(usize, &String)| db.get(word).is_some_and(|(_, u)| u.kind() == kind);
            let all: Vec<usize> = words.iter().enumerate().filter(of_kind).map(|(row, _)| row).collect();
            // The low flag bit marks the modifiers the game ranks; without any, it ranks them all.
            let flagged: Vec<usize> =
                all.iter().copied().filter(|&row| flags.get(row).is_some_and(|f| f & 1 != 0)).collect();
            let rows = if flagged.is_empty() { all } else { flagged };
            Candidates { vectors: rows.iter().flat_map(|&row| vector(row)).copied().collect(), rows }
        };
        let candidates =
            PerKind { quality: candidates_of(Kind::Quality), action: candidates_of(Kind::Action) };
        Some(VectorSet { words, vectors, dims, index, candidates })
    }

    fn vector(&self, row: usize) -> &[i8] {
        self.vectors.get(row * self.dims..(row + 1) * self.dims).unwrap_or_default()
    }

    /// How near each candidate of a kind is to a host's vector, in the candidates' order.
    fn similarities(&self, host: &[i8], kind: ModKind, out: &mut Vec<i32>) {
        nearness(&self.candidates.get(kind).vectors, self.dims, host, out);
    }

    /// The `n` best candidate rows for a host, best first. Ties go to the earlier row.
    fn top(&self, host: usize, kind: ModKind, n: usize) -> Vec<usize> {
        let mut near = Vec::new();
        self.similarities(self.vector(host), kind, &mut near);
        let rows = self.candidates.get(kind).rows.iter().copied();
        let mut sims: Vec<(i32, usize)> = near.into_iter().zip(rows).collect();
        let best_first = |a: &(i32, usize), b: &(i32, usize)| b.0.cmp(&a.0).then(a.1.cmp(&b.1));
        // Only the best are put in order: the rest are merely set aside.
        if sims.len() > n {
            sims.select_nth_unstable_by(n, best_first);
            sims.truncate(n);
        }
        sims.sort_unstable_by(best_first);
        sims.into_iter().map(|(_, row)| row).collect()
    }

    /// Similarity of the `n`th best candidate for a host: the bar a modifier must reach.
    fn threshold(&self, host: usize, kind: ModKind, n: usize, buf: &mut Vec<i32>) -> i32 {
        self.similarities(self.vector(host), kind, buf);
        if buf.is_empty() {
            return NO_BAR;
        }
        let k = n.min(buf.len()) - 1;
        *buf.select_nth_unstable_by(k, |a, b| b.cmp(a)).1
    }

    /// 1-based rank among a host's candidates of the one at `place` of them,
    /// whose similarity to the host is `similarity`.
    fn rank(&self, host: usize, kind: ModKind, place: usize, similarity: i32, buf: &mut Vec<i32>) -> usize {
        self.similarities(self.vector(host), kind, buf);
        let ahead = |&(at, &near): &(usize, &i32)| near > similarity || (near == similarity && at < place);
        1 + buf.iter().enumerate().filter(ahead).count()
    }
}

/// How near in meaning one word is to every other, as the game's
/// `SimsToWord` works it out: in single precision, a dimension at a time, so
/// that words it finds equally near come out equally near here.
pub(crate) struct Similarities<'a> {
    set: &'a VectorSet,
    /// The word's own vector, scaled as the game scales it.
    axis: Vec<f32>,
    /// The word's own vector.
    own: &'a [i8],
}

impl Similarities<'_> {
    /// The similarity to `other`; `None` if it has no vector.
    #[cfg(test)]
    pub(crate) fn to(&self, other: &str) -> Option<f32> {
        Some(self.to_row(*self.set.index.get(other)?))
    }

    /// The similarity to the word of a row, summed as the game sums it.
    fn to_row(&self, row: usize) -> f32 {
        let mut sum = 0f32;
        for (&q, &a) in self.set.vector(row).iter().zip(&self.axis) {
            sum += f32::from(q) * a;
        }
        sum / 127.0
    }

    /// The most that `dot` and 127 times the game's sum of floats can differ
    /// by, doubled and with room to spare: each of the sum's steps rounds to
    /// twenty-four bits, and no term is larger than 128 times the word's own.
    fn slack(&self) -> i32 {
        let own: u64 = self.own.iter().map(|q| u64::from(q.unsigned_abs())).sum();
        let steps = u64::try_from(self.own.len()).unwrap_or(u64::MAX).saturating_add(2);
        let twice = steps.saturating_mul(130).saturating_mul(own).saturating_mul(2) >> 24;
        i32::try_from(twice.saturating_add(3)).unwrap_or(i32::MAX)
    }

    /// The `n` of `rows` nearest the word, as places in `rows`: nearest
    /// first, and the equally near in the order they were given. A place
    /// without a row, or that `skip` names, is left out.
    ///
    /// This is the ranking `to` gives, found without asking it of every row.
    /// The whole-number `dot` is many times quicker and never further from it
    /// than `slack`, so it says which few rows could be among the nearest,
    /// and only those are ranked as the game ranks them.
    pub(crate) fn nearest(&self, rows: &[Option<u32>], n: usize, skip: impl Fn(usize) -> bool) -> Vec<usize> {
        let row_at = |at: usize| usize::try_from(rows.get(at).copied().flatten()?).ok();
        let mut whole: Vec<(i32, usize)> = (0..rows.len())
            .filter_map(|at| Some((dot(self.set.vector(row_at(at)?), self.own), at)))
            .collect();
        // The bar is under the `n`th best that isn't skipped, which is among the `top` best.
        let mut top = n;
        let bar = loop {
            if top == 0 || top >= whole.len() {
                break i32::MIN;
            }
            let (best, nth, _) = whole.select_nth_unstable_by(top - 1, |a, b| b.0.cmp(&a.0));
            let wanted = best.iter().chain([&*nth]).filter(|(_, at)| !skip(*at)).count();
            if wanted >= n {
                break nth.0.saturating_sub(self.slack());
            }
            top += n - wanted + 16;
        };
        let mut places: Vec<usize> =
            whole.into_iter().filter(|&(near, at)| near >= bar && !skip(at)).map(|(_, at)| at).collect();
        places.sort_unstable();
        let mut near: Vec<(f32, usize)> =
            places.into_iter().filter_map(|at| Some((self.to_row(row_at(at)?), at))).collect();
        // Stable, so the equally near stay in the order given, as the game leaves them.
        near.sort_by(|a, b| b.0.total_cmp(&a.0));
        near.truncate(n);
        near.into_iter().map(|(_, at)| at).collect()
    }
}

fn fraction_for_rank(rank: usize, n: usize) -> f32 {
    if rank == 0 || rank > n {
        0.0
    } else if rank <= FULL_N || n <= FULL_N {
        1.0
    } else {
        1.0 + (MIN_FRACTION - 1.0) * (rank - FULL_N) as f32 / (n - FULL_N) as f32
    }
}

/// Per-building similarity bars, needed to answer "which buildings does this
/// modifier boost" without ranking every modifier for every building each time.
pub(crate) struct Thresholds {
    /// By row of the main set; `NO_BAR` for words that aren't buildings.
    main: Vec<PerKind<i32>>,
    /// By row of the bare set.
    bare: Vec<PerKind<i32>>,
    /// Why they couldn't be saved for the next run, if they couldn't.
    pub(crate) cache_error: Option<io::Error>,
}

impl Thresholds {
    /// The bars alone, as bytes: what the cache holds after its header.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(8 * (self.main.len() + self.bare.len()));
        for bar in self.main.iter().chain(&self.bare) {
            bytes.extend_from_slice(&bar.quality.to_le_bytes());
            bytes.extend_from_slice(&bar.action.to_le_bytes());
        }
        bytes
    }
}

/// How far the building of `Thresholds` has got, and a way to call it off.
#[derive(Default)]
pub(crate) struct Progress {
    done: AtomicUsize,
    cancelled: AtomicBool,
}

impl Progress {
    /// Words processed so far, out of `Semantic::threshold_work`.
    pub(crate) fn done(&self) -> usize {
        self.done.load(Ordering::Relaxed)
    }

    /// Asks a build in progress to stop; it then returns `None`.
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Counts one more word as processed.
    pub(crate) fn tick(&self) {
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    /// Counts all `work` as done, when none of it was needed.
    pub(crate) fn finish(&self, work: usize) {
        self.done.store(work, Ordering::Relaxed);
    }
}

const CACHE_MAGIC: &[u8; 8] = b"TOBTHR03";

/// Where the thresholds are cached; `None` when the cache is off.
fn cache_path(db: &Db) -> Option<PathBuf> {
    Some(db.paths.cache.as_ref()?.join("semantic-thresholds.bin"))
}

/// The semantic data as `resources.assets` packs it.
struct Assets<'a> {
    main: &'a [u8],
    bare: Option<&'a [u8]>,
    pairs: Option<&'a [u8]>,
}

impl<'a> Assets<'a> {
    /// Finds them in the bytes of `resources.assets`. Only the vectors are required.
    fn find(data: &'a [u8]) -> Result<Assets<'a>> {
        Ok(Assets {
            main: find_asset(data, "semantic_vectors", Some(b"SSV"))
                .context("semantic_vectors not found in resources.assets")?,
            bare: find_asset(data, "semantic_vectors_bare", Some(b"SSV")),
            pairs: find_asset(data, "semantic_pairs", None),
        })
    }
}

/// Gives a partner a bonus, unless it already has a better one.
pub(crate) fn keep_best(best: &mut HashMap<UnitId, f32>, id: UnitId, fraction: f32) {
    let held = best.entry(id).or_insert(0.0);
    *held = held.max(fraction);
}

pub(crate) struct Semantic {
    main: VectorSet,
    bare: Option<VectorSet>,
    /// The hand-written list: building -> modifiers.
    pairs: HashMap<String, HashSet<String>>,
    /// The same list the other way round.
    rev_pairs: HashMap<String, Vec<String>>,
    /// The game files the thresholds depend on, as they were when loaded.
    sources: [FileStamp; 3],
}

impl Semantic {
    pub(crate) fn load(db: &Db) -> Result<Semantic> {
        let path = &db.paths.resources;
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let sources = [
            FileStamp::of(path),
            FileStamp::of(&db.paths.streaming.join("units.json")),
            FileStamp::of(&db.paths.streaming.join("blacklist.txt")),
        ];
        Semantic::from_assets(db, &Assets::find(&data)?, sources)
    }

    /// The same from the three assets held in memory, as `export_assets` gives them.
    #[cfg(any(test, not(feature = "native")))]
    pub(crate) fn from_parts(db: &Db, main: &[u8], bare: &[u8], pairs: &[u8]) -> Result<Semantic> {
        let assets = Assets {
            main,
            bare: Some(bare).filter(|bare| !bare.is_empty()),
            pairs: Some(pairs).filter(|pairs| !pairs.is_empty()),
        };
        Semantic::from_assets(db, &assets, std::array::from_fn(|_| FileStamp::default()))
    }

    /// The three assets as `resources.assets` packs them: the vectors, the
    /// bare vectors and the pair list. The last two are empty if the game has none.
    pub(crate) fn export_assets(db: &Db) -> Result<[Vec<u8>; 3]> {
        let path = &db.paths.resources;
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let Assets { main, bare, pairs } = Assets::find(&data)?;
        Ok([main.to_vec(), bare.unwrap_or_default().to_vec(), pairs.unwrap_or_default().to_vec()])
    }

    fn from_assets(db: &Db, assets: &Assets, sources: [FileStamp; 3]) -> Result<Semantic> {
        let main = VectorSet::parse(assets.main, db).context("semantic_vectors is not in a known format")?;
        let bare = assets.bare.and_then(|raw| VectorSet::parse(raw, db));
        let mut pairs: HashMap<String, HashSet<String>> = HashMap::new();
        let mut rev_pairs: HashMap<String, Vec<String>> = HashMap::new();
        for line in String::from_utf8_lossy(assets.pairs.unwrap_or_default()).split('\n') {
            let Some((host, mods)) = line.split_once('\t') else { continue };
            let set: HashSet<String> =
                mods.trim().split(' ').filter(|m| !m.is_empty()).map(str::to_string).collect();
            for m in &set {
                rev_pairs.entry(m.clone()).or_default().push(host.to_string());
            }
            pairs.insert(host.to_string(), set);
        }
        Ok(Semantic { main, bare, pairs, rev_pairs, sources })
    }

    /// Semantic data made from word vectors and a pair list, without the game's files.
    #[cfg(test)]
    pub(crate) fn from_vectors(db: &Db, vectors: &[(&str, [i8; 4])], pairs: &str) -> Semantic {
        let mut main = b"SSV1".to_vec();
        main.extend(u32::try_from(vectors.len()).unwrap().to_le_bytes());
        main.extend(4u32.to_le_bytes());
        for (word, vector) in vectors {
            main.push(u8::try_from(word.len()).unwrap());
            main.extend(word.bytes());
            main.extend(vector.iter().map(|v| v.cast_unsigned()));
        }
        Semantic::from_parts(db, &main, &[], pairs.as_bytes()).unwrap()
    }

    /// How near `word` (lowercase) is to other words; `None` if it has no vector.
    pub(crate) fn similarities(&self, word: &str) -> Option<Similarities<'_>> {
        let row = *self.main.index.get(word)?;
        let axis = self.main.vector(row).iter().map(|&q| f32::from(q) / 127.0).collect();
        Some(Similarities { set: &self.main, axis, own: self.main.vector(row) })
    }

    /// Where a word's vector is, for `Similarities::nearest`; `None` if it has none.
    pub(crate) fn row(&self, word: &str) -> Option<u32> {
        u32::try_from(*self.main.index.get(word)?).ok()
    }

    pub(crate) fn summary(&self) -> String {
        format!(
            "{} words x {} dims, {} + {} candidate mods, bare set {}, {} hand-written hosts",
            self.main.words.len(),
            self.main.dims,
            self.main.candidates.quality.rows.len(),
            self.main.candidates.action.rows.len(),
            self.bare.as_ref().map_or(0, |b| b.words.len()),
            self.pairs.len()
        )
    }

    /// Fraction (0..=1) of the full semantic bonus `modifier` gets on `host`.
    pub(crate) fn fraction(&self, db: &Db, host: &str, modifier: &str) -> f32 {
        let Some((id, _)) = db.get(modifier) else { return 0.0 };
        self.mods_for(db, host).get(&id).copied().unwrap_or(0.0)
    }

    /// Every modifier that gets a semantic bonus on the building `host`,
    /// with the fraction of the full bonus it gets.
    pub(crate) fn mods_for(&self, db: &Db, host: &str) -> HashMap<UnitId, f32> {
        let host = host.to_lowercase();
        let mut out: HashMap<UnitId, f32> = HashMap::new();
        let mut put = |word: &str, fraction: f32| {
            if let Some((id, u)) = db.get(word)
                && u.kind().is_mod()
            {
                keep_best(&mut out, id, fraction);
            }
        };
        if let Some(&row) = self.main.index.get(&host) {
            for kind in ModKind::ALL {
                for (rank, word) in (1..).zip(self.main.top(row, kind, TOP_N)) {
                    if let Some(word) = self.main.words.get(word) {
                        put(word, fraction_for_rank(rank, TOP_N));
                    }
                }
            }
            // The game only consults the bare set and the pair list for words
            // that are in the main set.
            if let Some(bare) = &self.bare
                && let Some(&row) = bare.index.get(&host)
            {
                for kind in ModKind::ALL {
                    for word in bare.top(row, kind, BARE_TOP_N).into_iter().filter_map(|r| bare.words.get(r))
                    {
                        put(word, 1.0);
                    }
                }
            }
        }
        if let Some(set) = self.pairs.get(&host) {
            for m in set {
                put(m, 1.0);
            }
        }
        out
    }

    /// `None` if `progress` is cancelled on the way.
    pub(crate) fn compute_thresholds(&self, db: &Db, progress: &Progress) -> Option<Thresholds> {
        let is_building = |w: &str| db.get(w).is_some_and(|(_, u)| u.kind().is_building());
        let run = |set: &VectorSet, n: usize| -> Option<Vec<PerKind<i32>>> {
            set.words
                .par_iter()
                .enumerate()
                .map_init(Vec::new, |buf, (row, word)| {
                    if progress.cancelled() {
                        return None;
                    }
                    progress.tick();
                    if !is_building(word) {
                        return Some(PerKind { quality: NO_BAR, action: NO_BAR });
                    }
                    Some(PerKind {
                        quality: set.threshold(row, ModKind::Quality, n, buf),
                        action: set.threshold(row, ModKind::Action, n, buf),
                    })
                })
                .collect()
        };
        let main = run(&self.main, TOP_N)?;
        let bare = match &self.bare {
            Some(bare) => run(bare, BARE_TOP_N)?,
            None => Vec::new(),
        };
        Some(Thresholds { main, bare, cache_error: None })
    }

    /// Number of progress ticks `thresholds` will report.
    pub(crate) fn threshold_work(&self) -> usize {
        self.main.words.len() + self.bare.as_ref().map_or(0, |b| b.words.len())
    }

    /// The cache's header: the magic, then the stamp of each source file.
    fn cache_header(&self) -> Vec<u8> {
        let mut header = CACHE_MAGIC.to_vec();
        for stamp in &self.sources {
            header.extend_from_slice(&stamp.len.to_le_bytes());
            header.extend_from_slice(&stamp.modified.to_le_bytes());
        }
        header
    }

    /// The cached thresholds, if there are any and they are for these game files.
    fn read_cache(&self, db: &Db) -> Option<Thresholds> {
        let bytes = std::fs::read(cache_path(db)?).ok()?;
        self.thresholds_from(bytes.strip_prefix(self.cache_header().as_slice())?)
    }

    /// The thresholds from their bytes, as `Thresholds::bytes` writes them;
    /// `None` if they are for other vectors than these.
    pub(crate) fn thresholds_from(&self, body: &[u8]) -> Option<Thresholds> {
        let (n_main, n_bare) = (self.main.words.len(), self.bare.as_ref().map_or(0, |b| b.words.len()));
        if body.len() != 8 * (n_main + n_bare) {
            return None;
        }
        let mut values = body.as_chunks::<4>().0.iter().map(|c| i32::from_le_bytes(*c));
        let mut bars =
            std::iter::from_fn(|| Some(PerKind { quality: values.next()?, action: values.next()? }));
        let main: Vec<_> = bars.by_ref().take(n_main).collect();
        let bare: Vec<_> = bars.take(n_bare).collect();
        Some(Thresholds { main, bare, cache_error: None })
    }

    fn write_cache(&self, db: &Db, t: &Thresholds) -> io::Result<()> {
        // With the cache off there is nothing to write, and nothing wrong with that.
        let Some(path) = cache_path(db) else { return Ok(()) };
        let mut bytes = self.cache_header();
        bytes.extend(t.bytes());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, bytes)
    }

    /// Loads the per-building bars from the cache, or computes them (a few
    /// seconds on all cores) and caches them. The cache is keyed to the game
    /// files, so a game update recomputes it. `None` if `progress` is
    /// cancelled first.
    pub(crate) fn thresholds(&self, db: &Db, progress: &Progress) -> Option<Thresholds> {
        if let Some(t) = self.read_cache(db) {
            progress.finish(self.threshold_work());
            return Some(t);
        }
        let mut t = self.compute_thresholds(db, progress)?;
        // Not being able to cache only costs time on the next run; the caller decides whether to say so.
        t.cache_error = self.write_cache(db, &t).err();
        Some(t)
    }

    /// Every building the modifier `modifier` gets a semantic bonus on,
    /// with the fraction of the full bonus it gets.
    pub(crate) fn hosts_for(&self, db: &Db, t: &Thresholds, modifier: &str) -> HashMap<UnitId, f32> {
        let modifier = modifier.to_lowercase();
        let mut out: HashMap<UnitId, f32> = HashMap::new();
        let Some((_, unit)) = db.get(&modifier) else { return out };
        let kind = ModKind::of(unit.kind());

        // The hosts of one vector set whose bar the modifier reaches, by row.
        let scan = |set: &VectorSet, bars: &[PerKind<i32>], n: usize| -> Vec<(usize, f32)> {
            let Some(&row) = set.index.get(&modifier) else { return Vec::new() };
            // Where the modifier is among the candidates, if it is one of them.
            let Ok(place) = set.candidates.get(kind).rows.binary_search(&row) else { return Vec::new() };
            // How near it is to every word: its buildings are among those whose bar it reaches.
            let mut near = Vec::new();
            nearness(&set.vectors, set.dims, set.vector(row), &mut near);
            let reached: Vec<(usize, i32)> = near
                .into_iter()
                .zip(bars)
                .enumerate()
                .filter(|(_, (similarity, bar))| *bar.get(kind) != NO_BAR && similarity >= bar.get(kind))
                .map(|(host, (similarity, _))| (host, similarity))
                .collect();
            // Where it ranks among each one's candidates is the costly part.
            reached
                .par_iter()
                .map_init(Vec::new, |buf, &(host, similarity)| {
                    (host, fraction_for_rank(set.rank(host, kind, place, similarity, buf), n))
                })
                .filter(|&(_, fraction)| fraction > 0.0)
                .collect()
        };
        let mut put = |word: &str, fraction: f32| {
            if let Some((id, u)) = db.get(word)
                && u.kind().is_building()
            {
                keep_best(&mut out, id, fraction);
            }
        };
        for (host, fraction) in scan(&self.main, &t.main, TOP_N) {
            if let Some(word) = self.main.words.get(host) {
                put(word, fraction);
            }
        }
        if let Some(bare) = &self.bare {
            // The bare set only counts for words that are also in the main set.
            let in_main = |word: &&String| self.main.index.contains_key(word.as_str());
            for (host, fraction) in scan(bare, &t.bare, BARE_TOP_N) {
                if let Some(word) = bare.words.get(host).filter(in_main) {
                    put(word, fraction);
                }
            }
        }
        if let Some(hosts) = self.rev_pairs.get(&modifier) {
            for host in hosts {
                put(host, 1.0);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fixture, fixture_semantic};

    /// Asking from the building and asking from the modifier give the same answer.
    #[test]
    fn both_directions_agree() {
        let db = fixture();
        let sem = fixture_semantic(&db);
        let thresholds = sem.compute_thresholds(&db, &Progress::default()).unwrap();
        let mut bonuses = 0;
        for (building, b) in db.iter().filter(|(_, u)| u.kind().is_building()) {
            let mods = sem.mods_for(&db, &b.word);
            for (modifier, m) in db.iter().filter(|(_, u)| u.kind().is_mod()) {
                let forward = mods.get(&modifier).copied().unwrap_or(0.0);
                let back = sem.hosts_for(&db, &thresholds, &m.word).get(&building).copied().unwrap_or(0.0);
                assert_eq!(forward, back, "{} on {}", m.word, b.word);
                assert_eq!(sem.fraction(&db, &b.word, &m.word), forward);
                bonuses += usize::from(forward > 0.0);
            }
        }
        // Four mods on each of three buildings by vector, two on MINE by the pair list.
        assert_eq!(bonuses, 14);
    }

    #[test]
    fn bonus_tapers_with_rank() {
        assert_eq!(fraction_for_rank(1, TOP_N), 1.0);
        assert_eq!(fraction_for_rank(FULL_N, TOP_N), 1.0);
        assert_eq!(fraction_for_rank(TOP_N, TOP_N), MIN_FRACTION);
        assert_eq!(fraction_for_rank(TOP_N + 1, TOP_N), 0.0);
        assert_eq!(fraction_for_rank(BARE_TOP_N, BARE_TOP_N), 1.0);
    }

    #[test]
    fn a_cancelled_build_gives_nothing() {
        let db = fixture();
        let progress = Progress::default();
        progress.cancel();
        assert!(fixture_semantic(&db).compute_thresholds(&db, &progress).is_none());
    }

    #[test]
    fn truncated_vectors_are_refused() {
        let db = fixture();
        assert!(VectorSet::parse(b"SSV1\x02\x00\x00\x00\x04\x00\x00\x00\x03hot", &db).is_none());
        assert!(VectorSet::parse(b"nope", &db).is_none());
    }
}
