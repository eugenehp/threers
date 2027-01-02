//! What is dragged out, copied or shared, in the forms others ask for it in,
//! and what is let go of over a window.

use std::cell::Cell;
use std::mem::{size_of, ManuallyDrop};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, OnceLock};

use windows::core::{implement, Ref, Result, BOOL, HRESULT};
use windows::Win32::Foundation::{
    COLORREF, DV_E_FORMATETC, E_NOTIMPL, E_OUTOFMEMORY, HGLOBAL, HWND as Hwnd,
    OLE_E_ADVISENOTSUPPORTED, POINT as Point, POINTL, SIZE as Size, S_OK,
};
use windows::Win32::Graphics::Gdi::HBITMAP as Bitmap;
use windows::Win32::System::Com::{
    CoCreateInstance, IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA,
    CLSCTX_INPROC_SERVER, DATADIR_GET, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0,
    TYMED_HGLOBAL,
};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, OleFlushClipboard, OleSetClipboard, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
    DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{
    CLSID_DragDropHelper, IDragSourceHelper, SHCreateDataObject, SHCreateStdEnumFmtEtc,
    SHDoDragDrop, SHDRAGIMAGE,
};
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::UI::Shell::{DragAcceptFiles, DragQueryFileW, ILCreateFromPathW, ILFree};
use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer, USER_TIMER_MINIMUM};

use super::super::{moved, wide, win, TIMER};
use super::{app, draw, helper, lock, ui, Does};
use crate::desktop::{Icon, Item};
use crate::event::WindowEvent;
use crate::{dispatch, WindowId};

const TEXT: u16 = 13;
const DIB: u16 = 8;
const FILES: u16 = 15;

/// The numbers of the formats that have names.
struct Named {
    png: u16,
    url: u16,
    descriptor: u16,
    contents: u16,
}
fn named() -> &'static Named {
    static ALL: OnceLock<Named> = OnceLock::new();
    ALL.get_or_init(|| {
        // SAFETY: names that end in nul.
        let of = |n: &str| unsafe { RegisterClipboardFormatW(wide(n).as_ptr()) } as u16;
        Named {
            png: of("PNG"),
            url: of("UniformResourceLocatorW"),
            descriptor: of("FileGroupDescriptorW"),
            contents: of("FileContents"),
        }
    })
}

pub(in super::super) struct Payload {
    items: Vec<Item>,
}

fn bytes(text: &str) -> Vec<u8> {
    wide(text).into_iter().flat_map(u16::to_le_bytes).collect()
}

/// A file's name alone, and not a way out of the folder it goes in.
fn plain(name: &str) -> String {
    let n = Path::new(name).file_name();
    n.map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned())
}

impl Payload {
    fn new(items: Vec<Item>) -> Arc<Self> {
        Arc::new(Self { items })
    }

    fn files(&self) -> Vec<PathBuf> {
        let file = |i: &Item| match i {
            Item::File(p) => Some(std::path::absolute(p).unwrap_or_else(|_| p.clone())),
            _ => None,
        };
        self.items.iter().filter_map(file).collect()
    }
    fn promised(&self) -> bool {
        self.items.iter().any(|i| matches!(i, Item::Promise { .. }))
    }
    fn words(&self) -> String {
        let all = self.items.iter().filter_map(|i| match i {
            Item::Text(t) | Item::Url(t) => Some(t.as_str()),
            _ => None,
        });
        all.collect::<Vec<_>>().join("\r\n")
    }
    fn url(&self) -> Option<&str> {
        self.items.iter().find_map(|i| match i {
            Item::Url(u) => Some(u.as_str()),
            _ => None,
        })
    }
    fn picture(&self) -> Option<draw::Pixels> {
        self.items.iter().find_map(|i| match i {
            Item::Image(i) => draw::picture(i, 1024),
            _ => None,
        })
    }

    /// The best first.
    fn kinds(&self) -> Vec<u16> {
        let n = named();
        let mut all = Vec::new();
        // With a promise among them they are all given as contents: a list
        // of files would be taken, and the promise not asked for.
        if self.promised() {
            all.extend([n.descriptor, n.contents]);
        } else if !self.files().is_empty() {
            all.push(FILES);
        }
        if self.url().is_some() {
            all.push(n.url);
        }
        if self.items.iter().any(|i| matches!(i, Item::Image(_))) {
            all.extend([n.png, DIB]);
        }
        if !self.words().is_empty() {
            all.push(TEXT);
        }
        all
    }

    /// Those given as contents.
    fn given(&self) -> Vec<&Item> {
        let all = self.items.iter();
        all.filter(|i| matches!(i, Item::File(_) | Item::Promise { .. }))
            .collect()
    }

    /// May take its time, where a file is written first.
    fn data(&self, kind: u16, index: i32) -> Option<Vec<u8>> {
        let n = named();
        Some(match kind {
            TEXT => bytes(&self.words()),
            FILES => {
                // Where the names begin, and that they are wide.
                let mut all: Vec<u8> = Vec::new();
                for v in [20u32, 0, 0, 0, 1] {
                    all.extend(v.to_le_bytes());
                }
                for f in self.files() {
                    all.extend(bytes(&f.to_string_lossy()));
                }
                all.extend([0, 0]);
                all
            }
            DIB => dib(&self.picture()?),
            k if k == n.png => self.picture()?.png(),
            k if k == n.url => bytes(self.url()?),
            k if k == n.descriptor => {
                let given = self.given();
                let mut all = (given.len() as u32).to_le_bytes().to_vec();
                for i in given {
                    let name = match i {
                        Item::Promise { name, .. } => plain(name),
                        Item::File(p) => plain(&p.to_string_lossy()),
                        _ => continue,
                    };
                    // `FILEDESCRIPTORW`: with a window of progress, and the
                    // name wide. Nothing else is known.
                    let mut one = vec![0u8; 592];
                    one[..4].copy_from_slice(&0x8000_4000u32.to_le_bytes());
                    for (to, c) in one[72..590]
                        .as_chunks_mut::<2>()
                        .0
                        .iter_mut()
                        .zip(name.encode_utf16())
                    {
                        to.copy_from_slice(&c.to_le_bytes());
                    }
                    all.extend(one);
                }
                all
            }
            k if k == n.contents => {
                let given = self.given();
                match given.get(usize::try_from(index).unwrap_or(0))? {
                    Item::File(p) => std::fs::read(p).ok()?,
                    Item::Promise { name, write } => {
                        // As it is said to be: not on the program's thread.
                        let made = std::thread::scope(|s| s.spawn(|| made(name, &**write)).join());
                        match made.ok()? {
                            Ok(b) => b,
                            Err(e) => {
                                log::warn!("{name}: {e}");
                                return None;
                            }
                        }
                    }
                    _ => return None,
                }
            }
            _ => return None,
        })
    }
}

fn made(name: &str, write: impl Fn(&Path) -> std::io::Result<()>) -> std::io::Result<Vec<u8>> {
    static NEXT: Mutex<u32> = Mutex::new(0);
    let n = {
        let mut n = lock(&NEXT);
        *n += 1;
        *n
    };
    let dir = std::env::temp_dir().join(format!("threers-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let to = dir.join(plain(name));
    let all = write(&to).and_then(|()| std::fs::read(&to));
    let _ = std::fs::remove_dir_all(&dir);
    all
}

/// A picture as older programs take it: from its last row up.
fn dib(p: &draw::Pixels) -> Vec<u8> {
    let mut all = Vec::with_capacity(40 + p.rgba.len());
    let size = p.width * p.height * 4;
    for v in [40, p.width, p.height, 1 | 32 << 16, 0, size, 0, 0, 0, 0] {
        all.extend(v.to_le_bytes());
    }
    for row in p.rgba.chunks_exact(p.width as usize * 4).rev() {
        all.extend(
            row.as_chunks::<4>()
                .0
                .iter()
                .flat_map(|c| [c[2], c[1], c[0], c[3]]),
        );
    }
    all
}

fn format(kind: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: kind,
        ptd: null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// As other programs ask for it.
#[implement(IDataObject)]
struct Data(Arc<Payload>);

#[allow(non_snake_case)]
impl IDataObject_Impl for Data_Impl {
    fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
        // SAFETY: what is asked for, by COM's rules; memory the asker frees.
        unsafe {
            let f = &*f;
            if f.tymed & TYMED_HGLOBAL.0 as u32 == 0 || !self.0.kinds().contains(&f.cfFormat) {
                return Err(DV_E_FORMATETC.into());
            }
            let data = self.0.data(f.cfFormat, f.lindex).ok_or(DV_E_FORMATETC)?;
            let m = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1));
            let to = GlobalLock(m);
            if to.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), to.cast(), data.len());
            GlobalUnlock(m);
            Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 {
                    hGlobal: HGLOBAL(m),
                },
                pUnkForRelease: ManuallyDrop::new(None),
            })
        }
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
        // SAFETY: as above.
        let f = unsafe { &*f };
        let have = f.tymed & TYMED_HGLOBAL.0 as u32 != 0 && self.0.kinds().contains(&f.cfFormat);
        if have {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        // SAFETY: as above.
        unsafe { (*out).ptd = null_mut() };
        E_NOTIMPL
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumFormatEtc(&self, way: u32) -> Result<IEnumFORMATETC> {
        if way != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        let all: Vec<_> = self.0.kinds().into_iter().map(format).collect();
        // SAFETY: it copies them.
        unsafe { SHCreateStdEnumFmtEtc(&all) }
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

// Out of a window.

/// Until it is let go of: whether something took it.
pub(in super::super) fn drag(from: HWND, items: Vec<Item>, picture: Option<Icon>) -> bool {
    let data: IDataObject = Data(Payload::new(items)).into();
    // SAFETY: objects of this thread's, which has begun OLE.
    unsafe {
        // Explorer's own, around it, keeps what its pictures need.
        let all: IDataObject = match SHCreateDataObject(None, None, &data) {
            Ok(d) => d,
            Err(_) => data,
        };
        let p = picture.and_then(|i| draw::colored(&i, 96, false));
        if let Some(p) = p.and_then(|p| p.into_iter().next()) {
            carry(&p.0, &all);
        }
        // The program goes on drawing meanwhile.
        SetTimer(helper(), TIMER, USER_TIMER_MINIMUM, None);
        let how = DROPEFFECT_COPY | DROPEFFECT_LINK;
        let r = SHDoDragDrop(Some(Hwnd(from as _)), &all, None, how);
        KillTimer(helper(), TIMER);
        match r {
            Ok(e) => e != DROPEFFECT_NONE,
            Err(e) => {
                log::warn!("not dragged: {}", e.message());
                false
            }
        }
    }
}

/// The pointer carries a picture of it.
unsafe fn carry(p: &draw::Pixels, data: &IDataObject) {
    // SAFETY: a bitmap that is the helper's from then on.
    unsafe {
        let Some(b) = p.bitmap() else { return };
        let h: Result<IDragSourceHelper> =
            CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER);
        let image = SHDRAGIMAGE {
            sizeDragImage: Size {
                cx: p.width as i32,
                cy: p.height as i32,
            },
            ptOffset: Point {
                x: p.width as i32 / 2,
                y: p.height as i32 / 2,
            },
            hbmpDragImage: Bitmap(b),
            crColorKey: COLORREF(0xffff_ffff),
        };
        if h.and_then(|h| h.InitializeFromBitmap(&image, data))
            .is_err()
        {
            windows_sys::Win32::Graphics::Gdi::DeleteObject(b);
        }
    }
}

// The clipboard.

fn copy(p: Arc<Payload>) {
    let data: IDataObject = Data(p).into();
    // SAFETY: an object of this thread's; what is flushed stays without it.
    let r = unsafe { OleSetClipboard(&data).and_then(|()| OleFlushClipboard()) };
    if let Err(e) = r {
        log::warn!("not copied: {}", e.message());
    }
}
pub(in super::super) fn copy_text(text: &str) {
    copy(Payload::new(vec![Item::Text(text.into())]));
}

pub(in super::super) fn pasted() -> String {
    // SAFETY: the clipboard's memory, read while it is open.
    unsafe {
        if OpenClipboard(helper()) == 0 {
            return String::new();
        }
        let m = GetClipboardData(TEXT.into());
        let text = if m.is_null() {
            String::new()
        } else {
            words(&read(m))
        };
        CloseClipboard();
        text
    }
}

unsafe fn read(m: *mut std::ffi::c_void) -> Vec<u8> {
    // SAFETY: memory the caller holds, as long as it says it is.
    unsafe {
        let p = GlobalLock(m).cast::<u8>();
        if p.is_null() {
            return Vec::new();
        }
        let all = std::slice::from_raw_parts(p, GlobalSize(m)).to_vec();
        GlobalUnlock(m);
        all
    }
}

fn words(b: &[u8]) -> String {
    let all = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c));
    let all: Vec<u16> = all.take_while(|c| *c != 0).collect();
    String::from_utf16_lossy(&all)
}

// Into a window.

#[implement(IDropTarget)]
struct Target {
    hwnd: isize,
    id: WindowId,
    takes: Cell<bool>,
}

enum Let {
    Files(Vec<PathBuf>),
    Url(String),
    Image(Arc<[u8]>),
    Text(String),
}

fn has(d: &IDataObject, kind: u16) -> bool {
    // SAFETY: a question, by COM's rules.
    unsafe { d.QueryGetData(&format(kind)) == S_OK }
}

fn held(d: &IDataObject) -> Option<Let> {
    let n = named();
    let get = |kind: u16| {
        has(d, kind).then_some(())?;
        // SAFETY: memory that is given back.
        unsafe {
            let mut m = d.GetData(&format(kind)).ok()?;
            let h = m.u.hGlobal.0;
            let all = if kind == FILES {
                let n = DragQueryFileW(h, u32::MAX, null_mut(), 0);
                let one = |i| {
                    let n = DragQueryFileW(h, i, null_mut(), 0);
                    let mut name = vec![0u16; n as usize + 1];
                    DragQueryFileW(h, i, name.as_mut_ptr(), n + 1);
                    name.truncate(n as usize);
                    use std::os::windows::ffi::OsStringExt;
                    PathBuf::from(std::ffi::OsString::from_wide(&name))
                };
                Let::Files((0..n).map(one).collect())
            } else {
                let b = read(h);
                match kind {
                    k if k == n.url => Let::Url(words(&b)),
                    k if k == n.png => Let::Image(b.into()),
                    _ => Let::Text(words(&b)),
                }
            };
            ReleaseStgMedium(&mut m);
            Some(all)
        }
    };
    [FILES, n.url, n.png, TEXT].into_iter().find_map(get)
}

impl Target_Impl {
    fn at(&self, p: &POINTL) {
        let mut p = POINT { x: p.x, y: p.y };
        // SAFETY: a point of ours.
        unsafe { ScreenToClient(self.hwnd as HWND, &mut p) };
        if let Some(w) = win(self.id.0) {
            moved(&w, p.x, p.y);
        }
    }
    fn answer(&self, effect: *mut DROPEFFECT) {
        // SAFETY: what the source allows, and where it reads the answer.
        unsafe {
            let may = *effect;
            *effect = match self.takes.get() {
                false => DROPEFFECT_NONE,
                true if may.0 & DROPEFFECT_COPY.0 != 0 => DROPEFFECT_COPY,
                true => may & DROPEFFECT_LINK,
            };
        }
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        d: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        p: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let n = named();
        let d = d.ok()?;
        let takes = [FILES, n.url, n.png, TEXT].into_iter().any(|k| has(d, k));
        self.takes.set(takes);
        self.at(p);
        if has(d, FILES)
            && let Some(Let::Files(all)) = held(d)
        {
            for f in all {
                dispatch::window(self.id, WindowEvent::HoveredFile(f));
            }
        }
        self.answer(effect);
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, p: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.at(p);
        self.answer(effect);
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        dispatch::window(self.id, WindowEvent::HoveredFileCancelled);
        Ok(())
    }
    fn Drop(
        &self,
        d: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        p: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.at(p);
        let tell = |e| dispatch::window(self.id, e);
        match held(d.ok()?) {
            Some(Let::Files(all)) => all
                .into_iter()
                .for_each(|f| tell(WindowEvent::DroppedFile(f))),
            Some(Let::Url(u)) => tell(WindowEvent::DroppedUrl(u)),
            Some(Let::Image(b)) => tell(WindowEvent::DroppedImage(b)),
            Some(Let::Text(t)) => tell(WindowEvent::DroppedText(t)),
            None => {}
        }
        self.answer(effect);
        Ok(())
    }
}

pub(in super::super) fn take_drops(w: HWND, id: WindowId) {
    let t: IDropTarget = Target {
        hwnd: w as isize,
        id,
        takes: Cell::new(false),
    }
    .into();
    // SAFETY: a window of this thread. Where OLE could not begin, files are
    // taken the old way.
    unsafe {
        if RegisterDragDrop(Hwnd(w as _), &t).is_err() {
            DragAcceptFiles(w, 1);
        }
    }
}
pub(in super::super) fn no_drops(w: HWND) {
    // SAFETY: as above.
    unsafe {
        let _ = RevokeDragDrop(Hwnd(w as _));
    }
}

// Sharing.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum By {
    Copy,
    Mail,
    Show,
}
static SHARED: Mutex<Option<Arc<Payload>>> = Mutex::new(None);

/// What can be done with it, as a menu.
pub(in super::super) fn share(items: Vec<Item>) -> Vec<ui::Line> {
    let p = Payload::new(items);
    let (files, words) = (!p.files().is_empty(), !p.words().is_empty());
    *lock(&SHARED) = Some(p);
    let line = |t: &str, by, icon| ui::Line::does(t, Does::Share(by), icon);
    let mut all = vec![line("Copy", By::Copy, "doc.on.doc")];
    if words {
        all.push(line("E-mail…", By::Mail, "envelope"));
    }
    if files {
        all.push(line("Show in Explorer", By::Show, "folder"));
    }
    all
}

pub(super) fn shared(by: By) {
    let Some(p) = lock(&SHARED).clone() else {
        return;
    };
    match by {
        By::Copy => copy(p),
        By::Mail => {
            let mut to = "mailto:?body=".to_owned();
            for b in p.words().bytes() {
                to.push_str(&format!("%{b:02X}"));
            }
            app::open(&to);
        }
        By::Show => show(&p.files()),
    }
}

/// Explorer, with these chosen in it: those of the first one's folder.
fn show(all: &[PathBuf]) {
    let Some(dir) = all.first().and_then(|f| f.parent()) else {
        return;
    };
    let list = |p: &Path| wide(&p.to_string_lossy());
    // SAFETY: lists of its making, freed here.
    unsafe {
        let here = all.iter().filter(|f| f.parent() == Some(dir));
        let each: Vec<_> = here.map(|f| ILCreateFromPathW(list(f).as_ptr())).collect();
        let folder = ILCreateFromPathW(list(dir).as_ptr());
        let some: Vec<_> = each
            .iter()
            .filter(|p| !p.is_null())
            .map(|p| p.cast_const())
            .collect();
        if !folder.is_null() {
            windows_sys::Win32::UI::Shell::SHOpenFolderAndSelectItems(
                folder,
                some.len() as u32,
                some.as_ptr(),
                0,
            );
        }
        for p in each.into_iter().chain([folder]) {
            ILFree(p);
        }
    }
}

const _: () = assert!(size_of::<windows::Win32::UI::Shell::FILEDESCRIPTORW>() == 592);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_promise_is_written_when_asked_for() {
        let count = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let n = count.clone();
        let p = Payload::new(vec![
            Item::promise("../a part.stl", move |to| {
                n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                std::fs::write(to, b"solid")
            }),
            Item::Text("words".into()),
        ]);
        let d: IDataObject = Data(p).into();
        let k = named();
        assert!(has(&d, k.descriptor) && has(&d, TEXT) && !has(&d, FILES));
        let get = |kind| {
            // SAFETY: memory given back after it is read.
            unsafe {
                let mut m = d.GetData(&format(kind)).unwrap();
                let b = read(m.u.hGlobal.0);
                ReleaseStgMedium(&mut m);
                b
            }
        };
        let names = get(k.descriptor);
        assert_eq!(names[..4], [1, 0, 0, 0]);
        assert_eq!(words(&names[76..]), "a part.stl");
        assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert!(get(k.contents).starts_with(b"solid"));
        assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(words(&get(TEXT)), "words");
    }

    #[test]
    fn files_and_pictures_come_back() {
        let red = Icon::from_rgba(1, 2, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        let f = PathBuf::from(r"C:\a b\日.stl");
        let d: IDataObject =
            Data(Payload::new(vec![Item::File(f.clone()), Item::Image(red)])).into();
        assert!(matches!(held(&d), Some(Let::Files(all)) if all == [f]));
        let p = Payload::new(vec![Item::Url("https://a.example/".into())]);
        let d: IDataObject = Data(p).into();
        assert!(matches!(held(&d), Some(Let::Url(u)) if u == "https://a.example/"));
        let p = draw::Pixels {
            width: 1,
            height: 2,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 8].into(),
        };
        assert_eq!(dib(&p)[40..], [7, 6, 5, 8, 3, 2, 1, 4]);
    }
}
