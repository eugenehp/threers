//! A Linux app: the program, its `.desktop` file, icon and the kinds of files
//! it opens, as `bin` and `share` are laid out.

use std::path::{Path, PathBuf};

use super::{bad, inside_itself, png::png, tool, write, Bundle, Error, Picture};

/// In each file made here: others are left alone.
const MARK: &str = "X-Threers=true";

/// A value of a `.desktop` file, on one line.
fn plain(s: &str) -> String {
    s.replace('\\', "\\\\").replace(['\n', '\r'], " ")
}

/// One argument of its `Exec`.
fn argument(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        if "\"`$\\".contains(c) {
            // Once for the argument, once for the value it is in.
            out.push_str("\\\\");
        }
        if c == '%' {
            out.push('%');
        }
        out.push(c);
    }
    out + "\""
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The system's name for files with this ending, and whether it has one.
fn kind(globs: &str, ending: &str, id: &str) -> (String, bool) {
    let want = format!("*.{}", ending.to_lowercase());
    // `50:model/stl:*.stl`, the surest first.
    let known = globs.lines().filter(|l| !l.starts_with('#')).find_map(|l| {
        let mut p = l.split(':').skip(1);
        let (name, glob) = (p.next()?, p.next()?);
        (glob == want).then(|| name.to_owned())
    });
    match known {
        Some(k) => (k, true),
        None => (
            format!(
                "application/x-{}-{}",
                id.to_lowercase(),
                ending.to_lowercase()
            ),
            false,
        ),
    }
}

/// The files that go with the program, by where they are in `share`.
fn files(b: &Bundle, program: &str, globs: &str) -> Vec<(String, Vec<u8>)> {
    let id = &b.id;
    let start = format!(
        "env {} {} {}",
        argument(&format!("THREERS_APP_ID={id}")),
        argument(&format!("THREERS_APP_NAME={}", b.name)),
        argument(program),
    );
    let kinds: Vec<_> = b.types.iter().map(|t| (t, kind(globs, t, id))).collect();
    let own = b.own_scheme();
    let schemes = b
        .schemes
        .iter()
        .chain((!b.actions.is_empty()).then_some(&own));
    let opens: String = kinds
        .iter()
        .map(|k| k.1 .0.clone())
        .chain(schemes.map(|s| format!("x-scheme-handler/{}", s.to_lowercase())))
        .map(|k| k + ";")
        .collect();
    let mut d = format!(
        "[Desktop Entry]\nType=Application\nVersion=1.5\nName={}\nExec={start} %U\nIcon={id}\n\
         StartupWMClass={id}\nStartupNotify=true\nTerminal=false\n\
         {MARK}\n",
        plain(&b.name)
    );
    if !b.about.is_empty() {
        d += &format!("Comment={}\n", plain(&b.about));
    }
    if !b.categories.is_empty() {
        d += &format!("Categories={};\n", plain(&b.categories.join(";")));
    }
    if !opens.is_empty() {
        d += &format!("MimeType={opens}\n");
    }
    // Those that ask for something have no place to ask it.
    let actions: Vec<_> = b.actions.iter().filter(|a| a.asks.is_empty()).collect();
    if !actions.is_empty() {
        let ids: String = actions.iter().map(|a| format!("{};", a.id)).collect();
        d += &format!("Actions={ids}\n");
        for a in actions {
            d += &format!(
                "\n[Desktop Action {}]\nName={}\nExec={start} --desktop-action {}\n",
                a.id,
                plain(&a.title),
                a.id
            );
        }
    }
    let mut all = vec![(format!("applications/{id}.desktop"), d.into_bytes())];

    let new: String = kinds
        .iter()
        .filter(|k| !k.1 .1)
        .map(|(ending, (name, _))| {
            format!(
                "  <mime-type type=\"{}\">\n    <comment>{}</comment>\n    \
                 <glob pattern=\"*.{}\"/>\n  </mime-type>\n",
                xml(name),
                xml(&format!("{} file", ending.to_uppercase())),
                xml(ending)
            )
        })
        .collect();
    if !new.is_empty() {
        let whole = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- {MARK} -->\n<mime-info \
             xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n{new}</mime-info>\n"
        );
        all.push((format!("mime/packages/{id}.xml"), whole.into_bytes()));
    }
    // GNOME asks it while it runs, and does not start it for that.
    all.push((
        format!("gnome-shell/search-providers/{id}.ini"),
        format!(
            "# {MARK}\n[Shell Search Provider]\nDesktopId={id}.desktop\nBusName={id}\n\
             ObjectPath=/{}/SearchProvider\nVersion=2\nAutoStart=false\n",
            id.replace('.', "/").replace('-', "_")
        )
        .into_bytes(),
    ));
    all
}

fn icon(b: &Bundle) -> Result<Option<(String, Vec<u8>)>, Error> {
    let at = |size: &str, end: &str| format!("icons/hicolor/{size}/apps/{}.{end}", b.id);
    let (bytes, width) = match &b.icon {
        None => return Ok(None),
        Some(Picture::Pixels(w, h, p)) => (
            png(*w, *h, p).ok_or_else(|| Error::new("the icon's pixels are not of its size"))?,
            *w,
        ),
        Some(Picture::File(f)) => {
            let bytes =
                std::fs::read(f).map_err(|e| Error::new(format!("{}: {e}", f.display())))?;
            if f.extension().is_some_and(|e| e == "svg") {
                return Ok(Some((at("scalable", "svg"), bytes)));
            }
            if !bytes.starts_with(b"\x89PNG") || bytes.len() < 24 {
                return Err(Error::new(format!(
                    "{}: an icon is a PNG or an SVG here",
                    f.display()
                )));
            }
            let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
            (bytes, w)
        }
    };
    // The folder is the largest there is that is not larger than it: a
    // desktop makes the smaller ones of it.
    let size = [512, 256, 128, 64, 48, 32, 16]
        .into_iter()
        .find(|s| width >= *s)
        .unwrap_or(16);
    Ok(Some((at(&format!("{size}x{size}"), "png"), bytes)))
}

fn globs() -> String {
    std::fs::read_to_string("/usr/share/mime/globs2").unwrap_or_default()
}

fn bin(program: &Path) -> Result<String, Error> {
    let name = program.file_name().and_then(|n| n.to_str());
    name.map(str::to_owned)
        .ok_or_else(|| Error::new("the program has no name"))
}

/// Lays it all out in a folder that is new, or was made here before.
fn lay_out(b: &Bundle, program: &Path, to: &Path, prefix: &str) -> Result<(), Error> {
    let bin = bin(program)?;
    let at = format!("{prefix}/bin/{bin}");
    for (path, what) in files(b, &at, &globs()).into_iter().chain(icon(b)?) {
        write(&to.join("share").join(path), what)?;
    }
    std::fs::create_dir_all(to.join("bin")).map_err(bad)?;
    std::fs::copy(program, to.join("bin").join(bin)).map_err(bad)?;
    Ok(())
}

pub(super) fn package(b: &Bundle, program: &Path, folder: &Path) -> Result<PathBuf, Error> {
    let to = folder.join(format!("{}-{}", b.id, b.version));
    let mark = to.join("threers-bundle");
    inside_itself(program, &to)?;
    if to.exists() {
        if !mark.exists() {
            return Err(Error::new(format!(
                "{} is there, and was not made here",
                to.display()
            )));
        }
        std::fs::remove_dir_all(&to).map_err(bad)?;
    }
    // As `/usr` is laid out: to be copied there, or packed by a distribution.
    lay_out(b, program, &to, "/usr")?;
    write(&mark, format!("{}\n", b.name))?;
    if std::process::Command::new("dpkg-deb")
        .arg("--version")
        .output()
        .is_ok()
    {
        deb(b, program, folder)?;
    }
    Ok(to)
}

/// For Debian, Ubuntu and their like.
fn deb(b: &Bundle, program: &Path, folder: &Path) -> Result<(), Error> {
    let arch = tool("dpkg-deb", ["--print-architecture"])
        .or_else(|_| tool("dpkg", ["--print-architecture"]))?;
    let name = b.id.to_lowercase().replace('_', "-");
    let root = folder.join(format!(".{name}-deb"));
    let _ = std::fs::remove_dir_all(&root);
    lay_out(b, program, &root.join("usr"), "/usr")?;
    // A line that begins with a space goes on with the one before.
    let about = plain(if b.about.is_empty() {
        &b.name
    } else {
        &b.about
    });
    let version = if b.version.starts_with(|c: char| c.is_ascii_digit()) {
        &b.version
    } else {
        "0"
    };
    write(
        &root.join("DEBIAN/control"),
        format!(
            "Package: {name}\nVersion: {version}\nArchitecture: {arch}\nMaintainer: {name}\n\
             Section: misc\nPriority: optional\nRecommends: libcairo2, libpango-1.0-0, \
             libpangocairo-1.0-0, xdg-desktop-portal\nDescription: {about}\n"
        ),
    )?;
    let to = folder.join(format!("{name}_{version}_{arch}.deb"));
    let args = [
        "--root-owner-group".as_ref(),
        "--build".as_ref(),
        root.as_os_str(),
        to.as_os_str(),
    ];
    let done = tool("dpkg-deb", args);
    let _ = std::fs::remove_dir_all(&root);
    done.map(|_| ())
}

fn share() -> Result<PathBuf, Error> {
    let said = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    Ok(match said {
        Some(p) => p,
        None => super::home()?.join(".local/share"),
    })
}

/// What was installed, a path in each line.
fn list(b: &Bundle) -> Result<PathBuf, Error> {
    Ok(share()?.join(&b.id).join("installed"))
}

pub(super) fn install(b: &Bundle, program: &Path) -> Result<PathBuf, Error> {
    let share = share()?;
    // Beside the app's own files: `~/.local/bin` is not for what has a
    // `.desktop` file, and may hold another program of this name.
    let to = share.join(&b.id).join("bin").join(bin(program)?);
    inside_itself(program, &to)?;
    let path = to
        .to_str()
        .ok_or_else(|| Error::new("the home folder has an odd name"))?;
    let all: Vec<_> = files(b, path, &globs())
        .into_iter()
        .chain(icon(b)?)
        .collect();
    for (at, _) in &all {
        let at = share.join(at);
        let text = std::fs::read(&at).unwrap_or_default();
        let ours = text.windows(MARK.len()).any(|w| w == MARK.as_bytes());
        // An icon has no mark, and goes with the rest.
        if at.extension().is_some_and(|e| e == "desktop") && !text.is_empty() && !ours {
            return Err(Error::new(format!(
                "{} is there, and was not made here",
                at.display()
            )));
        }
    }
    uninstall(b)?;
    let mut put = vec![to.clone()];
    for (at, what) in all {
        write(&share.join(&at), what)?;
        put.push(share.join(at));
    }
    std::fs::create_dir_all(to.parent().unwrap_or(&share)).map_err(bad)?;
    std::fs::copy(program, &to).map_err(bad)?;
    let lines: Vec<String> = put
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    write(&list(b)?, lines.join("\n"))?;
    told(&share);
    Ok(share.join(format!("applications/{}.desktop", b.id)))
}

pub(super) fn uninstall(b: &Bundle) -> Result<(), Error> {
    let (share, list) = (share()?, list(b)?);
    let Ok(all) = std::fs::read_to_string(&list) else {
        return Ok(());
    };
    for p in all.lines().map(Path::new).filter(|p| p.starts_with(&share)) {
        match std::fs::remove_file(p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(bad(e)),
            _ => {}
        }
    }
    std::fs::remove_file(list).map_err(bad)?;
    // Gone if there is nothing else in them.
    let own = share.join(&b.id);
    let _ = std::fs::remove_dir(own.join("bin"));
    let _ = std::fs::remove_dir(own);
    told(&share);
    Ok(())
}

/// The desktop looks up kinds of files in lists it makes of these. Where a
/// tool is not there, the desktop has none to be told.
fn told(share: &Path) {
    for (name, folder) in [
        ("update-desktop-database", "applications"),
        ("update-mime-database", "mime"),
    ] {
        if let Err(e) = tool(name, [share.join(folder)]) {
            log::debug!("{e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_file_says_what_the_app_is() {
        let globs = "# a comment\n50:model/stl:*.stl\n";
        let all = files(&super::super::example(), "/usr/bin/a \"b", globs);
        let of = |end: &str| {
            let f = all.iter().find(|f| f.0.ends_with(end)).unwrap();
            String::from_utf8(f.1.clone()).unwrap()
        };
        let d = of(".desktop");
        let start = "env \"THREERS_APP_ID=com.example.parts\" \"THREERS_APP_NAME=Parts & Co\" \"/usr/bin/a \\\\\"b\"";
        assert!(d.contains(&format!("\nExec={start} %U\n")), "{d}");
        assert!(d.contains("\nName=Parts & Co\n"));
        assert!(d.contains("MimeType=model/stl;application/x-com.example.parts-prt9;x-scheme-handler/parts;x-scheme-handler/com.example.parts;\n"));
        // Only the one that asks for nothing.
        assert!(
            d.contains("Actions=new;\n\n[Desktop Action new]\nName=New Part\n"),
            "{d}"
        );
        assert!(!d.contains("Action show"));
        let m = of(".xml");
        assert!(m.contains("*.prt9") && !m.contains("stl"));
        assert!(of(".ini").contains("ObjectPath=/com/example/parts/SearchProvider\n"));
        let i = icon(&super::super::example()).unwrap().unwrap();
        assert_eq!(i.0, "icons/hicolor/16x16/apps/com.example.parts.png");
    }
}
