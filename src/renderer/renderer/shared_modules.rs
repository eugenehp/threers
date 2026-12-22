//! Built-in shader modules shared by every renderer on a device (#13).
//!
//! Creating a module from WGSL has the backend parse and validate the source:
//! about 15 ms for the main shader on an Apple GPU, even where compiled stages
//! are cached. Each renderer made its own, so a new canvas, a bloom's glow and
//! mask renderers, or a warm-up renderer each spent that in their first frame.
//! A module made from the same source on the same device is the same module,
//! so the first renderer's serves the rest.
//!
//! Kept by the exact source text, with its label. A device is known by the
//! address of the `Arc<wgpu::Device>` its renderers were made with, as the
//! shared geometry knows it (`shared.rs`): `wgpu::Device`'s own equality
//! compares ids that each `wgpu::Instance` numbers from one. The store goes
//! with the device's last renderer (or [`PreparedShaders`]), its modules with
//! it. A `ShaderMaterial`'s own module is never shared: it is made under its
//! own error scope each time.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// One module, made by the first renderer to ask for it; those asking at the
/// same time wait for it rather than parse the source again.
type Slot = Arc<OnceLock<wgpu::ShaderModule>>;

/// The modules one device's renderers share.
#[derive(Default)]
pub(crate) struct SharedModules {
    /// By a hash of the source; each entry keeps its label and source, which
    /// a hit must match.
    modules: Mutex<HashMap<u64, Vec<(String, Arc<str>, Slot)>>>,
}

impl SharedModules {
    /// The store `device`'s renderers share, made with the first of them.
    pub(crate) fn for_device(device: &Arc<wgpu::Device>) -> Arc<Self> {
        registry(|d| {
            // Live while a renderer or a `PreparedShaders` is, and each holds
            // the device: the address cannot have been reused for another.
            let key = Arc::as_ptr(device) as usize;
            if let Some(s) = d.get(&key).and_then(Weak::upgrade) {
                return s;
            }
            let s = Arc::new(Self::default());
            d.retain(|_, w| w.strong_count() > 0);
            d.insert(key, Arc::downgrade(&s));
            s
        })
    }

    /// The module for `source`, made on `device` the first time any renderer
    /// of the store asks.
    pub(crate) fn module(
        &self,
        device: &wgpu::Device,
        label: &str,
        source: &str,
    ) -> wgpu::ShaderModule {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        source.hash(&mut h);
        let hash = h.finish();
        let slot = {
            let mut modules = self.modules.lock().unwrap_or_else(|e| e.into_inner());
            let entries = modules.entry(hash).or_default();
            match entries
                .iter()
                .find(|(l, s, _)| l == label && &**s == source)
            {
                Some((_, _, slot)) => slot.clone(),
                None => {
                    let slot = Slot::default();
                    entries.push((label.to_owned(), source.into(), slot.clone()));
                    slot
                }
            }
        };
        // Outside the lock: another module's parse does not wait for this.
        slot.get_or_init(|| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        })
        .clone()
    }

    /// How many modules the store holds.
    pub(crate) fn len(&self) -> usize {
        let modules = self.modules.lock().unwrap_or_else(|e| e.into_inner());
        modules
            .values()
            .flatten()
            .filter(|(_, _, s)| s.get().is_some())
            .count()
    }
}

/// The main shader's modules for a device, parsed ahead of the first
/// renderer ([`Renderer::prepare_shader_modules`](crate::Renderer::prepare_shader_modules)).
/// Renderers made on the device while this is alive find them made; dropped
/// with no renderer left, the modules go too.
pub struct PreparedShaders {
    store: Arc<SharedModules>,
}

impl PreparedShaders {
    pub(crate) fn new(store: Arc<SharedModules>) -> Self {
        Self { store }
    }

    /// How many modules the device's renderers share now.
    pub fn module_count(&self) -> usize {
        self.store.len()
    }
}

/// Every device's store, by the address of its `Arc`. Per thread on the web,
/// where each thread has a device of its own.
fn registry<R>(f: impl FnOnce(&mut HashMap<usize, Weak<SharedModules>>) -> R) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    {
        type Devices = Mutex<HashMap<usize, Weak<SharedModules>>>;
        static DEVICES: OnceLock<Devices> = OnceLock::new();
        let mut d = DEVICES
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        f(&mut d)
    }
    #[cfg(target_arch = "wasm32")]
    {
        thread_local! {
            static DEVICES: std::cell::RefCell<HashMap<usize, Weak<SharedModules>>> =
                Default::default();
        }
        DEVICES.with_borrow_mut(f)
    }
}
