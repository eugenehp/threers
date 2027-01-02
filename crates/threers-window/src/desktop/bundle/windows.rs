//! A Windows app: the program with its icon, its name and its version in it;
//! installed for this user, it is in the Start menu and among the system's
//! installed apps, and is what its files are opened with.

use std::ffi::OsStr;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows_sys::Win32::Foundation::{FreeLibrary, SetHandleInformation, HANDLE_FLAG_INHERIT};
use windows_sys::Win32::System::LibraryLoader::{
    BeginUpdateResourceW, EndUpdateResourceW, FindResourceW, LoadLibraryExW, UpdateResourceW,
    LOAD_LIBRARY_AS_DATAFILE,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{bad, inside_itself, tool, write, Bundle, Error, Picture};
use crate::desktop::Icon;
use crate::platform::app;

/// Its key in the list of installed apps.
fn listed(id: &str) -> String {
    format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{id}")
}
const CLASSES: &str = r"Software\Classes";

fn file_name(program: &Path) -> Result<&OsStr, Error> {
    program
        .file_name()
        .ok_or_else(|| Error::new("the program has no name"))
}

/// A picture as a PNG in each size Windows shows one.
type Sizes = Vec<(u32, Vec<u8>)>;

fn icon(b: &Bundle) -> Result<Option<Sizes>, Error> {
    let (icon, what) = match &b.icon {
        None => return Ok(None),
        Some(Picture::Pixels(w, h, p)) => (
            Icon::from_rgba(*w, *h, p.clone())
                .map_err(|_| Error::new("the icon's pixels are not of its size"))?,
            "the icon".into(),
        ),
        Some(Picture::File(f)) => {
            let bytes =
                std::fs::read(f).map_err(|e| Error::new(format!("{}: {e}", f.display())))?;
            (Icon::from_bytes(bytes), f.display().to_string())
        }
    };
    let all = app::pictures(&icon);
    all.map(Some)
        .ok_or_else(|| Error::new(format!("{what}: an icon is a PNG or an .ico here")))
}

// What is in the program's file.

/// A block of a version's, as `VS_VERSIONINFO` is made of them: its length,
/// its value's, whether that is text, its name, its value, and those in it.
fn block(name: &str, text: bool, value: &[u8], inside: &[Vec<u8>]) -> Vec<u8> {
    let pad = |b: &mut Vec<u8>| b.resize(b.len().next_multiple_of(4), 0);
    let length = if text { value.len() / 2 } else { value.len() };
    let mut b = vec![0, 0];
    b.extend((length as u16).to_le_bytes());
    b.extend(u16::from(text).to_le_bytes());
    b.extend(utf16(name));
    pad(&mut b);
    b.extend(value);
    for i in inside {
        pad(&mut b);
        b.extend(i);
    }
    let all = b.len() as u16;
    b[..2].copy_from_slice(&all.to_le_bytes());
    b
}

fn utf16(s: &str) -> Vec<u8> {
    let all = s.encode_utf16().chain([0]);
    all.flat_map(u16::to_le_bytes).collect()
}

/// `2.1` is 2, 1, 0, 0.
fn numbers(version: &str) -> [u16; 4] {
    let mut all = version
        .split(|c: char| !c.is_ascii_digit())
        .map(|p| p.parse().unwrap_or(0));
    std::array::from_fn(|_| all.next().unwrap_or(0))
}

fn version(b: &Bundle, file: &str) -> Vec<u8> {
    let n = numbers(&b.version);
    let pair = |a: u16, b: u16| u32::from(a) << 16 | u32::from(b);
    let (high, low) = (pair(n[0], n[1]), pair(n[2], n[3]));
    // `VS_FIXEDFILEINFO`: an app, of 32-bit Windows as it is still called.
    let fixed = [
        0xfeef_04bd,
        0x10000,
        high,
        low,
        high,
        low,
        0x3f,
        0,
        0x40004,
        1,
        0,
        0,
        0u32,
    ];
    let fixed: Vec<u8> = fixed.into_iter().flat_map(u32::to_le_bytes).collect();
    let about = if b.about.is_empty() {
        &b.name
    } else {
        &b.about
    };
    // What the task manager and the system's questions call it.
    let text: Vec<_> = [
        ("FileDescription", &*b.name),
        ("ProductName", &b.name),
        ("Comments", about),
        ("FileVersion", &b.version),
        ("ProductVersion", &b.version),
        ("OriginalFilename", file),
    ]
    .map(|(k, v)| block(k, true, &utf16(v), &[]))
    .into();
    // In English, in Unicode.
    let table = block("040904B0", true, &[], &text);
    let all = [
        block("StringFileInfo", true, &[], &[table]),
        block(
            "VarFileInfo",
            true,
            &[],
            &[block("Translation", false, &[9, 4, 0xb0, 4], &[])],
        ),
    ];
    block("VS_VERSION_INFO", false, &fixed, &all)
}

/// The dialogs as Windows draws them now, and sizes in real pixels.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
      processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
  </windowsSettings></application>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
</assembly>
"#;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const RT_MANIFEST: u16 = 24;

fn by_number(n: u16) -> *const u16 {
    std::ptr::without_provenance(n.into())
}

fn has_manifest(at: &Path) -> bool {
    // SAFETY: opened to be looked in, and closed.
    unsafe {
        let m = LoadLibraryExW(
            app::wide(&at.to_string_lossy()).as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE,
        );
        if m.is_null() {
            return false;
        }
        let found = !FindResourceW(m, by_number(1), by_number(RT_MANIFEST)).is_null();
        FreeLibrary(m);
        found
    }
}

fn put_in(at: &Path, all: &[(u16, u16, u16, Vec<u8>)]) -> std::io::Result<()> {
    let failed = || Err(std::io::Error::last_os_error());
    // SAFETY: bytes that outlive the update.
    unsafe {
        let u = BeginUpdateResourceW(app::wide(&at.to_string_lossy()).as_ptr(), 0);
        if u.is_null() {
            return failed();
        }
        for (kind, number, language, what) in all {
            let (kind, number) = (by_number(*kind), by_number(*number));
            let (p, n) = (what.as_ptr().cast(), what.len() as u32);
            if UpdateResourceW(u, kind, number, *language, p, n) == 0 {
                let e = failed();
                EndUpdateResourceW(u, 1);
                return e;
            }
        }
        if EndUpdateResourceW(u, 0) == 0 {
            return failed();
        }
    }
    Ok(())
}

/// The program is started with no terminal.
fn no_terminal(at: &Path) -> Result<(), Error> {
    let mut b = std::fs::read(at).map_err(bad)?;
    let odd = || Error::new("the program is no Windows program");
    let head = b.get(0x3c..0x40).ok_or_else(odd)?;
    let head = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
    if b.get(head..head + 4) != Some(b"PE\0\0") {
        return Err(odd());
    }
    // Its subsystem: 3 has a terminal, 2 has none.
    let kind = b.get_mut(head + 0x5c..head + 0x5e).ok_or_else(odd)?;
    if *kind == [3, 0] {
        kind.copy_from_slice(&[2, 0]);
        std::fs::write(at, b).map_err(bad)?;
    }
    Ok(())
}

/// The program as the app, with what it needs beside it.
fn make(b: &Bundle, program: &Path, to: &Path) -> Result<PathBuf, Error> {
    std::fs::create_dir_all(to).map_err(bad)?;
    let name = file_name(program)?;
    let at = to.join(name);
    // By its bytes: a copy has the marks of a download too.
    write(&at, std::fs::read(program).map_err(bad)?)?;
    no_terminal(&at)?;
    let mut all = vec![(RT_VERSION, 1, 0x409, version(b, &name.to_string_lossy()))];
    if !has_manifest(&at) {
        all.push((RT_MANIFEST, 1, 0x409, MANIFEST.into()));
    }
    if let Some(pictures) = icon(b)? {
        // The list of them, each by its number.
        let mut list = vec![0, 0, 1, 0];
        list.extend((pictures.len() as u16).to_le_bytes());
        for (n, (size, png)) in (1u16..).zip(&pictures) {
            list.extend([*size as u8, *size as u8, 0, 0, 1, 0, 32, 0]);
            list.extend((png.len() as u32).to_le_bytes());
            list.extend(n.to_le_bytes());
        }
        all.push((RT_GROUP_ICON, 1, 0x409, list));
        let each = (1u16..).zip(pictures);
        all.extend(each.map(|(n, (_, png))| (RT_ICON, n, 0x409, png)));
        // Notifications take a picture from a file.
        if let Some((_, png)) = all
            .iter()
            .find(|r| r.0 == RT_ICON)
            .map(|r| (r.1, r.3.clone()))
        {
            write(&to.join(PICTURE), png)?;
        }
    }
    // Who looks for viruses may have it open just now.
    let mut tries = 0;
    while let Err(e) = put_in(&at, &all) {
        tries += 1;
        if tries == 10 {
            return Err(Error::new(format!("{}: {e}", at.display())));
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    // What compiles shaders, if the program has it.
    for dll in ["dxcompiler.dll", "dxil.dll"] {
        let from = program.with_file_name(dll);
        if from.exists() {
            std::fs::copy(from, to.join(dll)).map_err(bad)?;
        }
    }
    sign(b, &at)?;
    write(&to.join(app::MARK), format!("{}\n{}\n", b.id, b.name))?;
    Ok(at)
}

const PICTURE: &str = "icon.png";

/// With a certificate of this user's, by its name.
fn sign(b: &Bundle, at: &Path) -> Result<(), Error> {
    let said = std::env::var("THREERS_SIGN").ok();
    let Some(who) = said.or_else(|| b.identity.clone()) else {
        return Ok(());
    };
    // One for Macs: the same program says both.
    if ["Developer ID", "Apple ", "-"]
        .iter()
        .any(|m| who.starts_with(m))
    {
        return Ok(());
    }
    let time = "http://timestamp.digicert.com";
    let args = [
        "sign", "/n", &who, "/fd", "SHA256", "/td", "SHA256", "/tr", time,
    ];
    let args = args.iter().map(OsStr::new).chain([at.as_os_str()]);
    tool("signtool", args).map(|_| ())
}

/// A folder that is new, or was made here for this very app.
fn empty(b: &Bundle, program: &Path, to: &Path) -> Result<(), Error> {
    inside_itself(program, to)?;
    if !to.exists() {
        return Ok(());
    }
    // What is left of one whose folder something was still in.
    let bare = std::fs::read_dir(to).is_ok_and(|mut d| d.next().is_none());
    if bare {
        return Ok(());
    }
    if !ours(b, to) {
        return Err(Error::new(format!(
            "{} is there, and was not made here",
            to.display()
        )));
    }
    take_away(to)
}
fn ours(b: &Bundle, at: &Path) -> bool {
    let mark = std::fs::read_to_string(at.join(app::MARK)).unwrap_or_default();
    mark.lines().next() == Some(&b.id)
}

/// A program that runs cannot be deleted, but can be moved: it goes when it
/// has ended.
fn take_away(dir: &Path) -> Result<(), Error> {
    let aside = std::env::temp_dir().join(format!("threers-gone-{}", std::process::id()));
    let mut kept = false;
    for (n, f) in std::fs::read_dir(dir).map_err(bad)?.flatten().enumerate() {
        let at = f.path();
        if at.is_dir() {
            std::fs::remove_dir_all(&at).map_err(bad)?;
        } else if std::fs::remove_file(&at).is_err() {
            std::fs::create_dir_all(&aside).map_err(bad)?;
            std::fs::rename(&at, aside.join(format!("{n}.old"))).map_err(bad)?;
            kept = true;
        }
    }
    // A program may be at work in it, or a terminal. Empty, it is in no one's way.
    if let Err(e) = std::fs::remove_dir(dir) {
        log::warn!("{} stays, and is empty: {e}", dir.display());
    }
    if kept {
        // By its name alone, which has nothing in it a shell would read.
        let name = aside.file_name().unwrap_or_default().to_string_lossy();
        // For some minutes, if it goes on running.
        let line = format!(
            "/d /q /c \"for /l %i in (1,1,100) do (ping -n 3 127.0.0.1 >nul & \
             rmdir /s /q {name} 2>nul & if not exist {name} exit)\""
        );
        // Who reads what this program says would wait for that one too: a child
        // gets all that can be handed on, whatever its own output is.
        for h in [
            std::io::stdout().as_raw_handle(),
            std::io::stderr().as_raw_handle(),
        ] {
            // SAFETY: a handle of this process, or none, which it says no to.
            unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) };
        }
        let gone = Command::new(system("cmd.exe"))
            .raw_arg(line)
            .current_dir(std::env::temp_dir())
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(e) = gone {
            log::warn!("{} stays: {e}", aside.display());
        }
    }
    Ok(())
}

/// A tool of Windows' own, whatever else has its name.
fn system(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    Path::new(&root).join("System32").join(name)
}

pub(super) fn package(b: &Bundle, program: &Path, folder: &Path) -> Result<PathBuf, Error> {
    let to = folder.join(&b.name);
    empty(b, program, &to)?;
    make(b, program, &to)?;
    let zip = folder.join(format!("{}-{}.zip", b.name, b.version));
    let _ = std::fs::remove_file(&zip);
    let tar = system("tar.exe");
    let args = [
        OsStr::new("-a"),
        OsStr::new("-c"),
        OsStr::new("-f"),
        zip.as_os_str(),
        OsStr::new("-C"),
        folder.as_os_str(),
        OsStr::new(&b.name),
    ];
    tool(&tar.to_string_lossy(), args)?;
    Ok(to)
}

fn place(b: &Bundle) -> Result<PathBuf, Error> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let base = base.filter(|p| p.is_absolute());
    let base = base.ok_or_else(|| Error::new("there is no folder for this user's apps"))?;
    Ok(base.join("Programs").join(&b.name))
}

/// What opens its files.
fn kind(b: &Bundle) -> String {
    format!(r"{CLASSES}\{}.file", b.id)
}
/// Every scheme that comes to it.
fn schemes(b: &Bundle) -> Vec<String> {
    let own = (!b.actions.is_empty()).then(|| b.own_scheme());
    b.schemes
        .iter()
        .map(|s| s.to_lowercase())
        .chain(own)
        .collect()
}

pub(super) fn install(b: &Bundle, program: &Path) -> Result<PathBuf, Error> {
    let to = place(b)?;
    empty(b, program, &to)?;
    let at = make(b, program, &to)?;
    let exe = at.display().to_string();
    let set = app::set_value;

    let opens = format!("\"{exe}\" \"%1\"");
    let handler = |key: &str, title: &str| {
        set(key, "", title)?;
        set(&format!(r"{key}\DefaultIcon"), "", &format!("\"{exe}\",0"))?;
        set(&format!(r"{key}\shell\open\command"), "", &opens)
    };
    if !b.types.is_empty() {
        let kind = kind(b);
        handler(&kind, &format!("{} file", b.name))?;
        set(&kind, "AppUserModelID", &b.id)?;
        // Offered for them: which one opens them is the user's to say.
        let name = kind.rsplit('\\').next().unwrap_or_default().to_owned();
        for t in &b.types {
            let t = t.to_lowercase();
            set(&format!(r"{CLASSES}\.{t}\OpenWithProgids"), &name, "")?;
        }
    }
    for s in schemes(b) {
        let key = format!(r"{CLASSES}\{s}");
        handler(&key, &format!("URL:{}", b.name))?;
        set(&key, "URL Protocol", "")?;
    }

    let toasts = app::toasts(&b.id);
    set(&toasts, "DisplayName", &b.name)?;
    let picture = to.join(PICTURE);
    if picture.exists() {
        set(&toasts, "IconUri", &picture.display().to_string())?;
    }

    let list = listed(&b.id);
    for (k, v) in [
        ("DisplayName", b.name.clone()),
        ("DisplayVersion", b.version.clone()),
        ("DisplayIcon", exe.clone()),
        ("Comments", b.about.clone()),
        ("InstallLocation", to.display().to_string()),
        ("UninstallString", format!("\"{exe}\" --uninstall")),
    ] {
        if !v.is_empty() {
            set(&list, k, &v)?;
        }
    }
    for k in ["NoModify", "NoRepair"] {
        app::set_number(&list, k, 1)?;
    }

    let link = app::start_menu(&b.name).ok_or_else(|| Error::new("there is no Start menu"))?;
    std::fs::create_dir_all(link.parent().unwrap_or(&to)).map_err(bad)?;
    app::Link {
        program: &at,
        arguments: "",
        title: "",
        about: &b.about,
        id: Some(&b.id),
        icon: None,
    }
    .save(&link)?;
    Ok(at)
}

pub(super) fn uninstall(b: &Bundle) -> Result<(), Error> {
    let to = place(b)?;
    if !ours(b, &to) {
        return Ok(());
    }
    // Where it is said to be: another app may have taken a scheme since.
    let inside = format!("\"{}\\", to.display());
    for s in schemes(b) {
        let key = format!(r"{CLASSES}\{s}");
        let to = app::value(&format!(r"{key}\shell\open\command"), "");
        if to.is_some_and(|c| c.starts_with(&inside)) {
            app::remove_key(&key)?;
        }
    }
    let kind = kind(b);
    let name = kind.rsplit('\\').next().unwrap_or_default();
    for t in &b.types {
        let t = t.to_lowercase();
        app::remove_value(&format!(r"{CLASSES}\.{t}\OpenWithProgids"), name)?;
    }
    app::remove_key(&kind)?;
    app::remove_key(&app::toasts(&b.id))?;
    app::remove_value(app::RUN, &b.id)?;
    app::forget_menu(&b.id);
    if let Some(link) = app::start_menu(&b.name) {
        let _ = std::fs::remove_file(&link);
    }
    take_away(&to)?;
    // Last: while it is listed it can be tried again.
    app::remove_key(&listed(&b.id))?;
    app::told(&to);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_made_an_app() {
        let b = super::super::example();
        let dir = std::env::temp_dir().join(format!("threers-bundle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let program = std::env::current_exe().unwrap();
        let to = package(&b, &program, &dir).unwrap();
        let exe = to.join(program.file_name().unwrap());
        assert!(has_manifest(&exe));
        let bytes = std::fs::read(&exe).unwrap();
        let has = |s: &str| {
            let s = utf16(s);
            bytes.windows(s.len()).any(|w| w == s)
        };
        assert!(has("Parts & Co") && has("2.1"));
        assert!(dir.join("Parts & Co-2.1.zip").exists());
        // Again, over itself; and not over what is another's.
        package(&b, &program, &dir).unwrap();
        std::fs::remove_file(to.join(app::MARK)).unwrap();
        assert!(package(&b, &program, &dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_that_is_in_use_is_emptied() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("threers-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        const A_FOLDER: u32 = 0x0200_0000; // FILE_FLAG_BACKUP_SEMANTICS
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3) // to read and to write, not to delete
            .custom_flags(A_FOLDER)
            .open(&dir)
            .unwrap();
        take_away(&dir).unwrap();
        let b = Bundle::new("Held", "dev.threers.held");
        let again = empty(&b, Path::new("x.exe"), &dir);
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
        again.unwrap();
        drop(held);
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn a_version_is_numbers() {
        assert_eq!(numbers("2.1"), [2, 1, 0, 0]);
        assert_eq!(numbers("1.4.0-beta3"), [1, 4, 0, 0]);
        let v = version(&super::super::example(), "parts.exe");
        assert_eq!(usize::from(u16::from_le_bytes([v[0], v[1]])), v.len());
        assert_eq!(v[40..44], 0xfeef_04bdu32.to_le_bytes());
    }
}
