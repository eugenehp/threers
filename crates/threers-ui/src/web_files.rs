//! The page's own file dialog, for a UI drawn on a canvas. **wasm32
//! only.**
//!
//! [`pick_files`] answers a [`FileRequest`] (a drop zone's "Browse…"): it
//! opens the browser's dialog through a hidden `<input type="file">` and
//! hands back what was picked, each as a [`DroppedFile`] whose
//! [`handle`](DroppedFile::handle) finds its `File` in the
//! [`FileStore`], to read.
//!
//! ```no_run
//! # #[cfg(target_arch = "wasm32")]
//! # fn demo(input: &mut threers_ui::input::Input<()>) {
//! use threers_ui::web_files::{pick_files, FileStore};
//! let store = FileStore::default();
//! for request in input.take_file_requests() {
//!     let target = request.target;
//!     pick_files(&request, &store, move |files| {
//!         // On the next frame: input.deliver_files(&mut ui, &mut state, target, &files)
//!         let _ = (target, files);
//!     });
//! }
//! # }
//! ```

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;

use crate::input::{DroppedFile, FileRequest};

/// The browser's `File`s picked or dropped, by the handle their
/// [`DroppedFile`]s carry.
#[derive(Clone, Default)]
pub struct FileStore {
    files: Rc<RefCell<HashMap<u64, web_sys::File>>>,
    next: Rc<RefCell<u64>>,
}

impl FileStore {
    /// Keeps `file`, and describes it with a handle to find it by.
    pub fn keep(&self, file: web_sys::File) -> DroppedFile {
        let mut next = self.next.borrow_mut();
        *next += 1;
        let mut d = DroppedFile::new(file.name(), file.size() as u64, file.type_());
        d.handle = Some(*next);
        self.files.borrow_mut().insert(*next, file);
        d
    }

    /// The `File` a handle stands for.
    pub fn get(&self, handle: u64) -> Option<web_sys::File> {
        self.files.borrow().get(&handle).cloned()
    }

    /// Lets the `File` go once it has been read.
    pub fn forget(&self, handle: u64) {
        self.files.borrow_mut().remove(&handle);
    }

    /// Keeps every file of a `FileList` (an input's, a drop's
    /// `dataTransfer.files`).
    pub fn keep_list(&self, list: &web_sys::FileList) -> Vec<DroppedFile> {
        (0..list.length())
            .filter_map(|i| list.get(i))
            .map(|f| self.keep(f))
            .collect()
    }
}

/// Opens the page's file dialog for `request`; `done` is called with what
/// was picked (kept in `store`), unless the dialog is cancelled.
pub fn pick_files(
    request: &FileRequest,
    store: &FileStore,
    done: impl FnOnce(Vec<DroppedFile>) + 'static,
) -> Option<()> {
    let document = web_sys::window()?.document()?;
    let input: web_sys::HtmlInputElement =
        document.create_element("input").ok()?.dyn_into().ok()?;
    input.set_type("file");
    input.set_multiple(request.multiple);
    if !request.accept.is_empty() {
        input.set_accept(&request.accept.join(","));
    }
    let _ = input.set_attribute("style", "display:none");
    document.body()?.append_child(&input).ok()?;
    let (store, el) = (store.clone(), input.clone());
    let done = RefCell::new(Some(done));
    let on_change = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
        let files = el.files().map(|l| store.keep_list(&l)).unwrap_or_default();
        el.remove();
        if let Some(done) = done.borrow_mut().take() {
            done(files);
        }
    });
    input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
    on_change.forget();
    input.click();
    Some(())
}
