//! What a screen reader is told: UI Automation. Windows asks each window for
//! its elements; the outer one has the bars and panes drawn in it, the
//! contents what the program says is in its pictures
//! ([`crate::desktop::set_elements`]).
//!
//! It asks on threads of its own, so what is asked for is kept here.

use std::sync::Mutex;

use windows::core::{implement, IUnknown, Interface, Result, BOOL, BSTR};
use windows::Win32::Foundation::{HWND as Hwnd, LPARAM as Lparam, WPARAM as Wparam};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

use super::super::{chrome, win};
use super::{lock, run, tell};
use crate::desktop::{Area, DesktopEvent, Element, ElementAction, ElementRole};
use crate::WindowId;

/// A window, as it is told.
struct Told {
    id: WindowId,
    title: String,
    label: String,
    /// What the program says is in its contents.
    inside: Vec<Element>,
    /// Each bar or pane: its number, and what is in it, placed in the window.
    bars: Vec<(usize, Vec<Element>)>,
}
static WINDOWS: Mutex<Vec<Told>> = Mutex::new(Vec::new());

fn at_window(id: WindowId, change: impl FnOnce(&mut Told)) {
    let mut all = lock(&WINDOWS);
    let i = all.iter().position(|w| w.id == id).unwrap_or_else(|| {
        all.push(Told {
            id,
            title: String::new(),
            label: String::new(),
            inside: Vec::new(),
            bars: Vec::new(),
        });
        all.len() - 1
    });
    change(&mut all[i]);
}

/// What the program says is in a window's contents.
pub(super) fn set(id: WindowId, label: String, all: Vec<Element>) {
    at_window(id, |w| {
        w.label = label;
        w.inside = all;
    });
    if let Some(w) = win(id.0) {
        changed(w.hwnd, id, true);
    }
}

pub(in super::super) fn window(id: WindowId, title: &str) {
    at_window(id, |w| w.title = title.into());
}

pub(in super::super) fn bars(id: WindowId, all: Vec<(usize, Vec<Element>)>, _: (f64, f64)) {
    let mut new = false;
    at_window(id, |w| {
        new = w.bars != all;
        w.bars = all;
    });
    if new && let Some(w) = win(id.0) {
        changed(w.outer, id, false);
    }
}

pub(in super::super) fn gone(id: WindowId) {
    lock(&WINDOWS).retain(|w| w.id != id);
}

fn changed(hwnd: HWND, id: WindowId, contents: bool) {
    // SAFETY: an object of ours.
    unsafe {
        if UiaClientsAreListening().as_bool() {
            let root = root(hwnd, id, contents);
            let all = StructureChangeType_ChildrenInvalidated;
            let _ = UiaRaiseStructureChangedEvent(&root, all, std::ptr::null_mut(), 0);
        }
    }
}

pub(super) fn announce(text: &str, now: bool) {
    let Some(w) = chrome::focused().and_then(win) else {
        return;
    };
    let how = if now {
        NotificationProcessing_ImportantAll
    } else {
        NotificationProcessing_All
    };
    // SAFETY: an object of ours.
    unsafe {
        let root = root(w.hwnd, w.state.id, true);
        let (text, name) = (BSTR::from(text), BSTR::from("threers"));
        let _ = UiaRaiseNotificationEvent(&root, NotificationKind_Other, how, &text, &name);
    }
}

fn root(hwnd: HWND, id: WindowId, contents: bool) -> IRawElementProviderSimple {
    Root(Node {
        hwnd: hwnd as isize,
        id,
        contents,
        path: Vec::new(),
    })
    .into()
}

/// A window is asked for its elements: `WM_GETOBJECT`.
pub(in super::super) fn object(
    id: WindowId,
    hwnd: HWND,
    contents: bool,
    wp: WPARAM,
    lp: LPARAM,
) -> Option<LRESULT> {
    if lp as i32 != UiaRootObjectId {
        return None;
    }
    let root = root(hwnd, id, contents);
    // SAFETY: the message as it came.
    let r = unsafe { UiaReturnRawElementProvider(Hwnd(hwnd as _), Wparam(wp), Lparam(lp), &root) };
    Some(r.0)
}

/// Where one is among the others: from the window, the place in each list.
#[derive(Clone)]
struct Node {
    hwnd: isize,
    id: WindowId,
    contents: bool,
    path: Vec<usize>,
}

/// What is there.
enum What<'a> {
    Window,
    Bar(&'a (usize, Vec<Element>)),
    Element(&'a Element),
}

fn none() -> windows::core::Error {
    windows::core::Error::from_hresult(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

impl Node {
    fn with<R>(&self, f: impl FnOnce(&Told, What) -> R) -> Result<R> {
        let all = lock(&WINDOWS);
        let w = all.iter().find(|w| w.id == self.id).ok_or_else(none)?;
        let mut path = &self.path[..];
        let mut among = &w.inside;
        if !self.contents {
            let [bar, rest @ ..] = path else {
                return Ok(f(w, What::Window));
            };
            let b = w.bars.get(*bar).ok_or_else(none)?;
            if rest.is_empty() {
                return Ok(f(w, What::Bar(b)));
            }
            (path, among) = (rest, &b.1);
        }
        let mut here = None;
        for i in path {
            let e = among.get(*i).ok_or_else(none)?;
            (here, among) = (Some(e), &e.children);
        }
        Ok(f(w, here.map_or(What::Window, What::Element)))
    }
    fn children(&self) -> usize {
        let count = |w: &Told, what: What| match what {
            What::Window if self.contents => w.inside.len(),
            What::Window => w.bars.len(),
            What::Bar(b) => b.1.len(),
            What::Element(e) => e.children.len(),
        };
        self.with(count).unwrap_or(0)
    }
    fn child(&self, i: usize) -> Self {
        let mut n = self.clone();
        n.path.push(i);
        n
    }
    fn role(&self) -> Option<ElementRole> {
        let role = |_: &Told, what: What| match what {
            What::Element(e) => Some(e.role),
            _ => None,
        };
        self.with(role).ok().flatten()
    }
    fn value(&self) -> String {
        let value = |_: &Told, what: What| match what {
            What::Element(e) => e.value.clone(),
            _ => String::new(),
        };
        self.with(value).unwrap_or_default()
    }
    fn number(&self) -> f64 {
        let v = self.value();
        let end = v.find(|c: char| !(c.is_ascii_digit() || "+-.".contains(c)));
        v[..end.unwrap_or(v.len())].parse().unwrap_or(0.0)
    }

    /// Of the window's contents, in logical pixels.
    fn area(&self) -> Option<Area> {
        let area = |_: &Told, what: What| match what {
            What::Window => None,
            What::Element(e) => Some(e.area),
            What::Bar(b) => {
                let mut all = b.1.iter().map(|e| e.area);
                let first = all.next()?;
                Some(all.fold(first, |a, b| {
                    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
                    let r = (a.x + a.width).max(b.x + b.width);
                    let u = (a.y + a.height).max(b.y + b.height);
                    Area::new(x, y, r - x, u - y)
                }))
            }
        };
        self.with(area).ok().flatten()
    }
    fn corner(&self) -> (f64, f64, f64) {
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: questions any thread may ask.
        let dpi = unsafe {
            ClientToScreen(self.hwnd as HWND, &mut p);
            GetDpiForWindow(self.hwnd as HWND).max(96)
        };
        (p.x.into(), p.y.into(), f64::from(dpi) / 96.0)
    }

    fn act(&self, action: ElementAction) -> Result<()> {
        let of = |w: &Told, what: What| match what {
            What::Element(e) => Some((w.bars.get(self.path[0]).map(|b| b.0), e.id.clone())),
            _ => None,
        };
        let Some((bar, id)) = self.with(of)? else {
            return Ok(());
        };
        let window_id = self.id;
        match bar.filter(|_| !self.contents) {
            Some(b) => run(move || super::super::press(window_id, b, &id)),
            None => tell(DesktopEvent::Element {
                window_id,
                id,
                action,
            }),
        }
        Ok(())
    }

    fn property(&self, which: UIA_PROPERTY_ID) -> VARIANT {
        let words = |s: &str| VARIANT::from(s);
        let role = self.role();
        let get = |w: &Told, what: What| match (which, what) {
            (UIA_NamePropertyId, What::Window) if self.contents && !w.label.is_empty() => {
                words(&w.label)
            }
            (UIA_NamePropertyId, What::Window) => words(&w.title),
            (UIA_NamePropertyId, What::Element(e)) => match (e.role, &*e.value) {
                // These say their value themselves.
                (ElementRole::CheckBox | ElementRole::Slider, _) | (_, "") => words(&e.label),
                (_, v) => words(&format!("{}, {v}", e.label)),
            },
            (UIA_HelpTextPropertyId, What::Element(e)) => words(&e.help),
            (UIA_AutomationIdPropertyId, What::Element(e)) => words(&e.id),
            (UIA_ControlTypePropertyId, What::Bar(_)) => UIA_ToolBarControlTypeId.0.into(),
            (UIA_ControlTypePropertyId, What::Element(_)) => match role.unwrap_or_default() {
                ElementRole::Group => UIA_GroupControlTypeId,
                ElementRole::Button => UIA_ButtonControlTypeId,
                ElementRole::Image => UIA_ImageControlTypeId,
                ElementRole::Text => UIA_TextControlTypeId,
                ElementRole::Slider => UIA_SliderControlTypeId,
                ElementRole::CheckBox => UIA_CheckBoxControlTypeId,
                ElementRole::Link => UIA_HyperlinkControlTypeId,
                ElementRole::Field => UIA_EditControlTypeId,
            }
            .0
            .into(),
            (
                UIA_IsControlElementPropertyId
                | UIA_IsContentElementPropertyId
                | UIA_IsEnabledPropertyId,
                _,
            ) => true.into(),
            _ => VARIANT::default(),
        };
        self.with(get).unwrap_or_default()
    }

    /// What can be done with it.
    fn pattern(&self, which: UIA_PATTERN_ID) -> Option<IUnknown> {
        use ElementRole as R;
        let role = self.role()?;
        let has = match which {
            UIA_InvokePatternId => matches!(role, R::Button | R::Link | R::Image | R::Field),
            UIA_TogglePatternId => role == R::CheckBox,
            UIA_RangeValuePatternId => role == R::Slider,
            _ => false,
        };
        has.then(|| {
            let u: IRawElementProviderSimple = Part(self.clone()).into();
            u.cast().ok()
        })?
    }

    fn up(&self) -> Option<Self> {
        let mut n = self.clone();
        n.path.pop().map(|_| n)
    }
    fn part(&self) -> IRawElementProviderFragment {
        if self.path.is_empty() {
            Root(self.clone()).into()
        } else {
            Part(self.clone()).into()
        }
    }
    fn navigate(&self, way: NavigateDirection) -> Option<Self> {
        let last = *self.path.last().unwrap_or(&0);
        let beside = |i: Option<usize>| {
            let up = self.up()?;
            let i = i.filter(|i| *i < up.children())?;
            Some(up.child(i))
        };
        match way {
            NavigateDirection_Parent => self.up(),
            NavigateDirection_NextSibling => beside(Some(last + 1)),
            NavigateDirection_PreviousSibling => beside(last.checked_sub(1)),
            NavigateDirection_FirstChild => (self.children() > 0).then(|| self.child(0)),
            NavigateDirection_LastChild => self.children().checked_sub(1).map(|i| self.child(i)),
            _ => None,
        }
    }
    /// The innermost that is there.
    fn at(&self, x: f64, y: f64) -> Self {
        let inside = |n: &Self| {
            n.area()
                .is_some_and(|a| x >= a.x && y >= a.y && x < a.x + a.width && y < a.y + a.height)
        };
        let found = (0..self.children())
            .rev()
            .map(|i| self.child(i))
            .find(inside);
        found.map_or_else(|| self.clone(), |n| n.at(x, y))
    }
}

/// A window's whole, and what is in it.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot
)]
struct Root(Node);
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider,
    IRangeValueProvider
)]
struct Part(Node);

/// Nothing is there: no error, and no object.
fn nothing<T>() -> Result<T> {
    Err(windows::core::Error::empty())
}

macro_rules! element {
    ($t:ident, $host:expr) => {
        #[allow(non_snake_case)]
        impl IRawElementProviderSimple_Impl for $t {
            fn ProviderOptions(&self) -> Result<ProviderOptions> {
                Ok(ProviderOptions_ServerSideProvider)
            }
            fn GetPatternProvider(&self, which: UIA_PATTERN_ID) -> Result<IUnknown> {
                self.0.pattern(which).map_or_else(nothing, Ok)
            }
            fn GetPropertyValue(&self, which: UIA_PROPERTY_ID) -> Result<VARIANT> {
                Ok(self.0.property(which))
            }
            fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
                if !$host {
                    return nothing();
                }
                // SAFETY: a window of ours.
                unsafe { UiaHostProviderFromHwnd(Hwnd(self.0.hwnd as _)) }
            }
        }
        #[allow(non_snake_case)]
        impl IRawElementProviderFragment_Impl for $t {
            fn Navigate(&self, way: NavigateDirection) -> Result<IRawElementProviderFragment> {
                let to = self.0.navigate(way);
                to.map_or_else(nothing, |n| Ok(n.part()))
            }
            fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
                if $host {
                    // The window's own.
                    return Ok(std::ptr::null_mut());
                }
                let mut all = vec![UiaAppendRuntimeId as i32, i32::from(self.0.contents)];
                all.extend(self.0.path.iter().map(|i| *i as i32));
                // SAFETY: an array as long as what is put in it.
                unsafe {
                    let a = SafeArrayCreateVector(VT_I4, 0, all.len() as u32);
                    for (i, v) in all.iter().enumerate() {
                        SafeArrayPutElement(a, &(i as i32), std::ptr::from_ref(v).cast())?;
                    }
                    Ok(a)
                }
            }
            fn BoundingRectangle(&self) -> Result<UiaRect> {
                let (x, y, k) = self.0.corner();
                Ok(self.0.area().map_or_else(UiaRect::default, |a| UiaRect {
                    left: x + a.x * k,
                    top: y + a.y * k,
                    width: a.width * k,
                    height: a.height * k,
                }))
            }
            fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
                Ok(std::ptr::null_mut())
            }
            fn SetFocus(&self) -> Result<()> {
                // In a bar it would be pressed.
                if self.0.contents && !self.0.path.is_empty() {
                    self.0.act(ElementAction::Focus)?;
                }
                Ok(())
            }
            fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
                let mut n = self.0.clone();
                n.path.clear();
                Ok(Root(n).into())
            }
        }
    };
}
element!(Root_Impl, true);
element!(Part_Impl, false);

#[allow(non_snake_case)]
impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let (left, top, k) = self.0.corner();
        Ok(self.0.at((x - left) / k, (y - top) / k).part())
    }
    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        nothing()
    }
}

#[allow(non_snake_case)]
impl IInvokeProvider_Impl for Part_Impl {
    fn Invoke(&self) -> Result<()> {
        self.0.act(ElementAction::Press)
    }
}

#[allow(non_snake_case)]
impl IToggleProvider_Impl for Part_Impl {
    fn Toggle(&self) -> Result<()> {
        self.0.act(ElementAction::Press)
    }
    fn ToggleState(&self) -> Result<ToggleState> {
        let off = matches!(&*self.0.value(), "" | "0" | "off");
        Ok(if off { ToggleState_Off } else { ToggleState_On })
    }
}

/// Its ends are not known: a step is all that is asked of the program.
#[allow(non_snake_case)]
impl IRangeValueProvider_Impl for Part_Impl {
    fn SetValue(&self, v: f64) -> Result<()> {
        self.0.act(if v >= self.0.number() {
            ElementAction::Increment
        } else {
            ElementAction::Decrement
        })
    }
    fn Value(&self) -> Result<f64> {
        Ok(self.0.number())
    }
    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(false.into())
    }
    fn Maximum(&self) -> Result<f64> {
        Ok(self.0.number().max(99.0) + 1.0)
    }
    fn Minimum(&self) -> Result<f64> {
        Ok(self.0.number().min(1.0) - 1.0)
    }
    fn LargeChange(&self) -> Result<f64> {
        Ok(10.0)
    }
    fn SmallChange(&self) -> Result<f64> {
        Ok(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tree_is_walked() {
        let id = WindowId(u64::MAX - 5);
        let area = Area::new(10.0, 10.0, 100.0, 50.0);
        let one = Element::new("a", ElementRole::Slider, "Size", area).value("40 %");
        let two = Element::new("b", ElementRole::Button, "Go", area);
        set(
            id,
            "Scene".into(),
            vec![
                Element::new("g", ElementRole::Group, "G", area).child(one),
                two,
            ],
        );
        let root = Node {
            hwnd: 0,
            id,
            contents: true,
            path: vec![],
        };
        let first = root.navigate(NavigateDirection_FirstChild).unwrap();
        assert_eq!(
            first.navigate(NavigateDirection_NextSibling).unwrap().path,
            [1]
        );
        assert!(first.navigate(NavigateDirection_PreviousSibling).is_none());
        let slider = first.child(0);
        assert_eq!(slider.number(), 40.0);
        assert_eq!(slider.navigate(NavigateDirection_Parent).unwrap().path, [0]);
        assert_eq!(root.at(20.0, 20.0).path, [1], "the last is on top");
        assert_eq!(first.at(20.0, 20.0).path, [0, 0]);
        // As Windows asks it.
        let p: IRawElementProviderSimple = Part(slider).into();
        // SAFETY: an object of ours.
        unsafe {
            let name = p.GetPropertyValue(UIA_NamePropertyId).unwrap();
            assert_eq!(BSTR::try_from(&name).unwrap(), "Size");
            assert!(p.GetPatternProvider(UIA_InvokePatternId).is_err());
            let range = p.GetPatternProvider(UIA_RangeValuePatternId).unwrap();
            let range: IRangeValueProvider = range.cast().unwrap();
            assert_eq!(range.Value().unwrap(), 40.0);
        }
        gone(id);
        assert_eq!(root.children(), 0);
    }
}
