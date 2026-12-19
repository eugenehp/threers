//! The cooker: declared assets in, a pack out, and nothing cooked twice.
//!
//! Each asset has a **cook key**: the SHA-256 of everything its cooked
//! bytes can depend on — its path, its importer's id and version, its
//! parameters, its source bytes, and the cook key of each asset it depends
//! on. Because a dependency's key is itself such a hash, a key covers the
//! whole tree under an asset: change one source and the keys that change
//! are that asset's and those of everything depending on it, directly or
//! not, and no others. The cache maps keys to cooked bytes, so those are
//! exactly the assets cooked again.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek};

use crate::error::{CookError, ImportError, PackError};
use crate::graph;
use crate::hash::{Hash256, Sha256};
use crate::reader::Pack;
use crate::writer::{PackBuilder, PackConfig};

/// What tells a cook key apart from any other use of the hash. The number
/// goes up if what a key covers ever changes, which empties every cache.
const KEY_DOMAIN: &[u8] = b"threers-cook key 1";

/// What an importer is given.
pub struct ImportInput<'a> {
    /// The asset's path.
    pub path: &'a str,
    /// The asset's source bytes.
    pub source: &'a [u8],
    /// The asset's parameters.
    pub params: &'a BTreeMap<String, String>,
    /// The cooked bytes of each asset this one directly depends on, by path.
    pub dependencies: BTreeMap<&'a str, &'a [u8]>,
}

/// Turns an asset's source into its cooked bytes.
///
/// The output must be a function of the [ImportInput] alone: the cache
/// assumes that equal inputs under one id and version give equal bytes.
/// Raise the version whenever the importer's output for some input changes.
pub trait Importer {
    /// The name assets ask for this importer by.
    fn id(&self) -> &str;
    /// The importer's version; part of every cook key it is used under.
    fn version(&self) -> u32;
    /// Cooks one asset.
    fn import(&self, input: &ImportInput<'_>) -> Result<Vec<u8>, ImportError>;
}

/// An [Importer] made from a closure.
pub struct FnImporter<F> {
    id: String,
    version: u32,
    import: F,
}

impl<F> FnImporter<F>
where
    F: Fn(&ImportInput<'_>) -> Result<Vec<u8>, ImportError>,
{
    /// An importer called `id`, at `version`, that cooks with `import`.
    pub fn new(id: &str, version: u32, import: F) -> Self {
        Self {
            id: id.to_owned(),
            version,
            import,
        }
    }
}

impl<F> Importer for FnImporter<F>
where
    F: Fn(&ImportInput<'_>) -> Result<Vec<u8>, ImportError>,
{
    fn id(&self) -> &str {
        &self.id
    }

    fn version(&self) -> u32 {
        self.version
    }

    fn import(&self, input: &ImportInput<'_>) -> Result<Vec<u8>, ImportError> {
        (self.import)(input)
    }
}

/// An asset to cook: where it goes, what it is made from, and by what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetDecl {
    path: String,
    importer: String,
    source: Vec<u8>,
    params: BTreeMap<String, String>,
    dependencies: BTreeSet<String>,
}

impl AssetDecl {
    /// An asset at `path`, cooked from `source` by the importer called
    /// `importer`, with no parameters and no dependencies.
    pub fn new(path: &str, importer: &str, source: Vec<u8>) -> Self {
        Self {
            path: path.to_owned(),
            importer: importer.to_owned(),
            source,
            params: BTreeMap::new(),
            dependencies: BTreeSet::new(),
        }
    }

    /// Sets a parameter for the importer.
    pub fn param(mut self, name: &str, value: &str) -> Self {
        self.params.insert(name.to_owned(), value.to_owned());
        self
    }

    /// Makes the asset depend on the asset at `path`: its cooked bytes are
    /// handed to this asset's importer, and it is recooked when they change.
    pub fn depends_on(mut self, path: &str) -> Self {
        self.dependencies.insert(path.to_owned());
        self
    }

    /// The asset's path.
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// Cooked bytes by cook key.
///
/// It only grows as it is cooked into; [retain](Self::retain) with a cook's
/// [keys](CookOutput::keys) drops what that cook did not use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CookCache {
    entries: BTreeMap<Hash256, Vec<u8>>,
}

impl CookCache {
    /// An empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// A cache of everything in a pack, under the keys the pack records: a
    /// previous cook's output is all the next cook needs to pick up where
    /// it left off. Every asset is read and checked against its hashes.
    ///
    /// The cache holds every asset in memory at once, so a pack whose
    /// assets together declare more than
    /// [Limits::max_closure_len](crate::Limits) is
    /// [PackError::TotalTooLarge] before anything is read: open the pack
    /// with a higher limit if it really is that big.
    pub fn from_pack<R: Read + Seek>(pack: &mut Pack<R>) -> Result<Self, PackError> {
        let (total, limit) = (pack.total_len(), pack.limits().max_closure_len);
        if total > limit {
            return Err(PackError::TotalTooLarge { len: total, limit });
        }
        let mut cache = Self::new();
        for number in 0..pack.assets().len() {
            let (path, key) = (
                pack.assets()[number].path.clone(),
                pack.assets()[number].key,
            );
            cache.entries.insert(key, pack.read(&path)?);
        }
        Ok(cache)
    }

    /// How many cooked assets are held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is held.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The bytes cooked under `key`, if they are held.
    pub fn get(&self, key: &Hash256) -> Option<&[u8]> {
        self.entries.get(key).map(Vec::as_slice)
    }

    /// Keeps only the entries whose key `keep` approves.
    pub fn retain(&mut self, mut keep: impl FnMut(&Hash256) -> bool) {
        self.entries.retain(|key, _| keep(key));
    }
}

/// What a cook produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookOutput {
    /// The pack file.
    pub pack: Vec<u8>,
    /// The paths whose importer ran, in the order they ran: every asset
    /// after all it depends on, and alphabetical where that leaves a choice.
    pub cooked: Vec<String>,
    /// The paths whose bytes came from the cache, in the same order.
    pub reused: Vec<String>,
    /// Every asset's cook key.
    pub keys: BTreeMap<String, Hash256>,
}

/// The set of declared assets and the importers that cook them.
#[derive(Default)]
pub struct Cooker {
    config: PackConfig,
    importers: BTreeMap<String, Box<dyn Importer>>,
    assets: BTreeMap<String, AssetDecl>,
}

impl Cooker {
    /// A cooker with nothing declared, writing packs laid out as `config`
    /// says.
    pub fn new(config: PackConfig) -> Self {
        Self {
            config,
            importers: BTreeMap::new(),
            assets: BTreeMap::new(),
        }
    }

    /// Makes an importer available under its id.
    pub fn register(&mut self, importer: impl Importer + 'static) -> Result<(), CookError> {
        let id = importer.id().to_owned();
        if self.importers.contains_key(&id) {
            return Err(CookError::DuplicateImporter { id });
        }
        self.importers.insert(id, Box::new(importer));
        Ok(())
    }

    /// Swaps in an importer for the one registered under its id, or adds it
    /// if there is none — how a new version of an importer arrives.
    pub fn replace_importer(&mut self, importer: impl Importer + 'static) {
        self.importers
            .insert(importer.id().to_owned(), Box::new(importer));
    }

    /// Declares an asset. Its importer and dependencies need not exist yet:
    /// they are looked up when cooking.
    pub fn add(&mut self, asset: AssetDecl) -> Result<(), CookError> {
        if self.assets.contains_key(&asset.path) {
            return Err(CookError::DuplicateAsset { path: asset.path });
        }
        self.assets.insert(asset.path.clone(), asset);
        Ok(())
    }

    /// Declares an asset, replacing any already at its path.
    pub fn replace(&mut self, asset: AssetDecl) {
        self.assets.insert(asset.path.clone(), asset);
    }

    /// Replaces the source bytes of the asset at `path`.
    pub fn set_source(&mut self, path: &str, source: Vec<u8>) -> Result<(), CookError> {
        let asset = self
            .assets
            .get_mut(path)
            .ok_or_else(|| CookError::UnknownAsset {
                path: path.to_owned(),
            })?;
        asset.source = source;
        Ok(())
    }

    /// Withdraws the asset at `path`, returning its declaration.
    pub fn remove(&mut self, path: &str) -> Option<AssetDecl> {
        self.assets.remove(path)
    }

    /// The declared paths, in order.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.assets.keys().map(String::as_str)
    }

    /// Cooks every declared asset and packs the results.
    ///
    /// An asset whose cook key is in `cache` is not cooked; the others are,
    /// each after everything it depends on, and their bytes are added to
    /// the cache. The pack is the same bytes whatever the cache held and
    /// whatever order the assets were declared in.
    ///
    /// On an error the cache keeps what was cooked before it, so a retry
    /// resumes rather than restarts.
    pub fn cook(&self, cache: &mut CookCache) -> Result<CookOutput, CookError> {
        // Assets are numbered in path order, like the pack's.
        let decls: Vec<&AssetDecl> = self.assets.values().collect();
        let mut deps: Vec<Vec<u32>> = Vec::with_capacity(decls.len());
        for decl in &decls {
            if !self.importers.contains_key(&decl.importer) {
                return Err(CookError::UnknownImporter {
                    asset: decl.path.clone(),
                    importer: decl.importer.clone(),
                });
            }
            let mut list = Vec::with_capacity(decl.dependencies.len());
            for dependency in &decl.dependencies {
                let number = decls
                    .binary_search_by(|other| other.path.cmp(dependency))
                    .map_err(|_| CookError::UnknownDependency {
                        asset: decl.path.clone(),
                        dependency: dependency.clone(),
                    })?;
                list.push(number as u32);
            }
            deps.push(list);
        }
        let order = graph::dependency_order(&deps).map_err(|cycle| CookError::Cycle {
            cycle: cycle
                .iter()
                .map(|&node| decls[node as usize].path.clone())
                .collect(),
        })?;

        let mut keys = vec![Hash256::default(); decls.len()];
        let (mut cooked, mut reused) = (Vec::new(), Vec::new());
        for &node in &order {
            let decl = decls[node as usize];
            let Some(importer) = self.importers.get(&decl.importer) else {
                continue;
            }; // checked above
            let key = cook_key(
                decl,
                importer.version(),
                &deps[node as usize],
                &decls,
                &keys,
            );
            keys[node as usize] = key;
            if cache.entries.contains_key(&key) {
                reused.push(decl.path.clone());
                continue;
            }
            // Dependencies come earlier in the order, so each has its key and
            // its bytes are in the cache by now.
            let mut dependencies = BTreeMap::new();
            for &dep in &deps[node as usize] {
                if let Some(bytes) = cache.get(&keys[dep as usize]) {
                    dependencies.insert(decls[dep as usize].path.as_str(), bytes);
                }
            }
            let input = ImportInput {
                path: &decl.path,
                source: &decl.source,
                params: &decl.params,
                dependencies,
            };
            let bytes = importer
                .import(&input)
                .map_err(|source| CookError::Import {
                    asset: decl.path.clone(),
                    importer: decl.importer.clone(),
                    source,
                })?;
            cache.entries.insert(key, bytes);
            cooked.push(decl.path.clone());
        }

        let mut builder = PackBuilder::new(self.config);
        for (decl, key) in decls.iter().zip(&keys) {
            let bytes = cache.get(key).map(<[u8]>::to_vec).unwrap_or_default();
            builder.add(&decl.path, *key, bytes, decl.dependencies.iter().cloned())?;
        }
        let pack = builder.build()?;
        let keys = decls
            .iter()
            .map(|decl| decl.path.clone())
            .zip(keys)
            .collect();
        Ok(CookOutput {
            pack,
            cooked,
            reused,
            keys,
        })
    }
}

/// The cook key of `decl`, whose dependencies are the assets numbered
/// `deps` and already have their keys in `keys`.
///
/// Every variable-length part is hashed behind its length, so no two
/// different sets of inputs run together into the same bytes ("ab" + "c"
/// against "a" + "bc").
fn cook_key(
    decl: &AssetDecl,
    version: u32,
    deps: &[u32],
    decls: &[&AssetDecl],
    keys: &[Hash256],
) -> Hash256 {
    fn part(hasher: &mut Sha256, bytes: &[u8]) {
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    let mut hasher = Sha256::new();
    part(&mut hasher, KEY_DOMAIN);
    part(&mut hasher, decl.path.as_bytes());
    part(&mut hasher, decl.importer.as_bytes());
    hasher.update(&version.to_le_bytes());
    hasher.update(&(decl.params.len() as u64).to_le_bytes());
    for (name, value) in &decl.params {
        part(&mut hasher, name.as_bytes());
        part(&mut hasher, value.as_bytes());
    }
    hasher.update(&Hash256::of(&decl.source).0);
    hasher.update(&(deps.len() as u64).to_le_bytes());
    for &dep in deps {
        part(&mut hasher, decls[dep as usize].path.as_bytes());
        hasher.update(&keys[dep as usize].0);
    }
    hasher.finish()
}
