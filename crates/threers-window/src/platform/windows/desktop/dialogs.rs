//! Windows' own dialogs: for files, colours and fonts. Each runs a loop of
//! its own, so each has a thread: the program goes on drawing.

use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr::null;
use std::sync::Mutex;

use windows::core::Interface;
use windows::core::{HRESULT, HSTRING};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND as Hwnd};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IShellItem,
    SHCreateItemFromParsingName, FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, FOS_FORCESHOWHIDDEN,
    FOS_OVERWRITEPROMPT, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::LOGFONTW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    ChooseColorW, ChooseFontW, CC_ANYCOLOR, CC_FULLOPEN, CC_RGBINIT, CF_FORCEFONTEXIST,
    CF_INITTOLOGFONTSTRUCT, CF_SCREENFONTS, CHOOSECOLORW, CHOOSEFONTW,
};

use super::super::{chrome, win};
use super::{app, lock, run, tell};
use crate::desktop::{DesktopEvent, FileDialog, Value};
use crate::WindowId;

/// The window a dialog is over, as a number another thread may have.
fn parent(over: Option<WindowId>) -> usize {
    let w = over.map(|w| w.0).or_else(chrome::focused).and_then(win);
    w.map_or(0, |w| w.outer as usize)
}

pub(super) fn files(d: FileDialog, over: Option<WindowId>) {
    // One with no window is a window of its own.
    let over = if over.is_some() { parent(over) } else { 0 };
    std::thread::spawn(move || {
        app::with_com();
        let paths = match choose(&d, over) {
            Ok(p) => p,
            Err(e) => {
                if e.code() != HRESULT::from(ERROR_CANCELLED) {
                    log::warn!("no files: {}", e.message());
                }
                Vec::new()
            }
        };
        tell(DesktopEvent::Files { id: d.id, paths });
        // SAFETY: begun above, and nothing of it is left.
        unsafe { CoUninitialize() };
    });
}

fn path(i: &IShellItem) -> windows::core::Result<PathBuf> {
    // SAFETY: words of its making, freed here.
    unsafe {
        let p = i.GetDisplayName(SIGDN_FILESYSPATH)?;
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast()));
        Ok(s.into())
    }
}

fn choose(d: &FileDialog, over: usize) -> windows::core::Result<Vec<PathBuf>> {
    // SAFETY: objects of this thread's; what is lent outlives the calls.
    unsafe {
        let all: IFileDialog = if d.save {
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?
        } else {
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?
        };
        let mut how = all.GetOptions()? | FOS_FORCEFILESYSTEM;
        for (on, bit) in [
            (d.many && !d.save, FOS_ALLOWMULTISELECT),
            (d.folders && !d.files, FOS_PICKFOLDERS),
            (d.hidden, FOS_FORCESHOWHIDDEN),
            (d.save, FOS_OVERWRITEPROMPT),
        ] {
            if on {
                how |= bit;
            }
        }
        all.SetOptions(how)?;
        if !d.message.is_empty() {
            all.SetTitle(&HSTRING::from(&d.message))?;
        }
        if let Some(b) = &d.button {
            all.SetOkButtonLabel(&HSTRING::from(b))?;
        }
        if !d.name.is_empty() {
            all.SetFileName(&HSTRING::from(&d.name))?;
        }
        if !d.types.is_empty() && !(d.folders && !d.files) {
            // All of them at once, and when saving each by itself.
            let star = |t: &String| format!("*.{t}");
            let together = d.types.iter().map(star).collect::<Vec<_>>().join(";");
            let each: Vec<(HSTRING, HSTRING)> = if d.save {
                let one = |t: &String| (t.to_uppercase().into(), star(t).into());
                d.types.iter().map(one).collect()
            } else {
                vec![(together.as_str().into(), together.as_str().into())]
            };
            let spec: Vec<COMDLG_FILTERSPEC> = each
                .iter()
                .map(|(n, s)| COMDLG_FILTERSPEC {
                    pszName: windows::core::PCWSTR(n.as_ptr()),
                    pszSpec: windows::core::PCWSTR(s.as_ptr()),
                })
                .collect();
            all.SetFileTypes(&spec)?;
            all.SetDefaultExtension(&HSTRING::from(&d.types[0]))?;
        }
        if let Some(at) = &d.directory {
            let at = std::path::absolute(at).unwrap_or_else(|_| at.clone());
            let i: windows::core::Result<IShellItem> =
                SHCreateItemFromParsingName(&HSTRING::from(at.as_os_str()), None);
            if let Ok(i) = i {
                all.SetFolder(&i)?;
            }
        }
        all.Show((over != 0).then_some(Hwnd(over as _)))?;
        if let Ok(open) = all.cast::<IFileOpenDialog>()
            && !d.save
        {
            let got = open.GetResults()?;
            return (0..got.GetCount()?)
                .map(|i| path(&got.GetItemAt(i)?))
                .collect();
        }
        Ok(vec![path(&all.GetResult()?)?])
    }
}

/// Windows' panel of colours: one is told when it is closed with OK.
pub(in super::super) fn pick_color(id: String, color: [f32; 4]) {
    let over = parent(None);
    std::thread::spawn(move || {
        /// What the user has put aside in it.
        static KEPT: Mutex<[u32; 16]> = Mutex::new([0x00ff_ffff; 16]);
        let mut kept = *lock(&KEPT);
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        // SAFETY: a structure that says its own size, and room for sixteen.
        let c = unsafe {
            let mut c: CHOOSECOLORW = zeroed();
            c.lStructSize = size_of::<CHOOSECOLORW>() as u32;
            c.hwndOwner = over as HWND;
            c.rgbResult = b(color[0]) | b(color[1]) << 8 | b(color[2]) << 16;
            c.lpCustColors = kept.as_mut_ptr();
            c.Flags = CC_RGBINIT | CC_FULLOPEN | CC_ANYCOLOR;
            if ChooseColorW(&mut c) == 0 {
                return;
            }
            c.rgbResult
        };
        *lock(&KEPT) = kept;
        let v = |shift: u32| (c >> shift & 0xff) as f32 / 255.0;
        // It knows nothing of alpha.
        let value = Value::Color([v(0), v(8), v(16), color[3]]);
        run(move || super::super::colored(&id, value));
    });
}

pub(super) fn fonts(family: String, size: f64) {
    let over = parent(None);
    std::thread::spawn(move || {
        // SAFETY: structures of ours that outlive the call.
        let got = unsafe {
            let mut f: LOGFONTW = zeroed();
            // 72 points to an inch, which is 96 pixels here.
            f.lfHeight = -(size * 96.0 / 72.0).round() as i32;
            for (to, c) in f.lfFaceName.iter_mut().take(31).zip(family.encode_utf16()) {
                *to = c;
            }
            let mut c: CHOOSEFONTW = zeroed();
            c.lStructSize = size_of::<CHOOSEFONTW>() as u32;
            c.hwndOwner = over as HWND;
            c.lpLogFont = &mut f;
            c.lpTemplateName = null();
            c.Flags = CF_SCREENFONTS | CF_FORCEFONTEXIST | CF_INITTOLOGFONTSTRUCT;
            if ChooseFontW(&mut c) == 0 {
                return;
            }
            let n = f.lfFaceName.iter().position(|c| *c == 0).unwrap_or(32);
            let family = String::from_utf16_lossy(&f.lfFaceName[..n]);
            (
                family,
                f.lfWeight,
                f.lfItalic != 0,
                f64::from(c.iPointSize) / 10.0,
            )
        };
        let (family, weight, slant, size) = got;
        let mut name = family.clone();
        if weight >= 600 {
            name += " Bold";
        }
        if slant {
            name += " Italic";
        }
        tell(DesktopEvent::Font { family, name, size });
    });
}
