//! A Mac app: the folder, what the system reads in it, and Apple's tools for
//! the icon, the plug-in, the extensions and the signature.

use std::path::{Path, PathBuf};

use super::{
    bad, inside_itself, png::png, tool, write, Bundle, Error, Info, ParamKind, Picture, HOST,
};

const MARK: &str = "ThreersBundle";

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl Info {
    fn xml(&self, out: &mut String) {
        match self {
            Info::Text(s) => *out += &format!("<string>{}</string>\n", xml(s)),
            Info::On(on) => *out += if *on { "<true/>\n" } else { "<false/>\n" },
            Info::Number(n) => *out += &format!("<integer>{n}</integer>\n"),
            Info::List(all) => {
                *out += "<array>\n";
                all.iter().for_each(|i| i.xml(out));
                *out += "</array>\n";
            }
            Info::Table(all) => {
                *out += "<dict>\n";
                for (k, v) in all {
                    *out += &format!("<key>{}</key>\n", xml(k));
                    v.xml(out);
                }
                *out += "</dict>\n";
            }
        }
    }
}

fn table<const N: usize>(all: [(&str, Info); N]) -> Info {
    Info::Table(all.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

/// A property list, the last value of a key before the others.
fn plist(all: &[(String, Info)]) -> String {
    let mut once: Vec<(String, Info)> = Vec::new();
    for (k, v) in all {
        once.retain(|o| o.0 != *k);
        once.push((k.clone(), v.clone()));
    }
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n",
    );
    Info::Table(once).xml(&mut out);
    out + "</plist>\n"
}

fn min(b: &Bundle) -> String {
    let new = !b.actions.is_empty() || b.widget.is_some();
    b.min_macos
        .clone()
        .unwrap_or_else(|| if new { "14.0" } else { "12.0" }.into())
}

fn group(b: &Bundle) -> String {
    b.group
        .clone()
        .unwrap_or_else(|| format!("{}.shared", b.id))
}

/// What each of the app's parts has.
fn common(b: &Bundle, id: &str, name: &str, program: &str, kind: &str) -> Vec<(String, Info)> {
    let all: [(&str, Info); 10] = [
        ("CFBundleIdentifier", id.into()),
        ("CFBundleName", name.into()),
        ("CFBundleDisplayName", name.into()),
        ("CFBundleExecutable", program.into()),
        ("CFBundlePackageType", kind.into()),
        ("CFBundleShortVersionString", b.version.as_str().into()),
        ("CFBundleVersion", b.version.as_str().into()),
        ("CFBundleInfoDictionaryVersion", "6.0".into()),
        ("CFBundleDevelopmentRegion", "en".into()),
        ("LSMinimumSystemVersion", min(b).into()),
    ];
    all.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn info(b: &Bundle, program: &str) -> Vec<(String, Info)> {
    let mut all = common(b, &b.id, &b.name, program, "APPL");
    let mut put = |k: &str, v: Info| all.push((k.into(), v));
    put(MARK, true.into());
    put("NSHighResolutionCapable", true.into());
    put("NSPrincipalClass", "NSApplication".into());
    put("NSSupportsAutomaticGraphicsSwitching", true.into());
    if b.no_dock {
        put("LSUIElement", true.into());
    }
    if b.widget.is_some() {
        put("ThreersGroup", group(b).into());
    }
    if !b.types.is_empty() {
        let one = |t: &String| {
            table([
                (
                    "CFBundleTypeName",
                    format!("{} file", t.to_uppercase()).into(),
                ),
                ("CFBundleTypeRole", "Editor".into()),
                ("LSHandlerRank", "Alternate".into()),
                ("CFBundleTypeExtensions", vec![t.as_str()].into()),
            ])
        };
        put(
            "CFBundleDocumentTypes",
            Info::List(b.types.iter().map(one).collect()),
        );
    }
    let mut schemes = b.schemes.clone();
    if !b.actions.is_empty() {
        schemes.push(b.own_scheme());
    }
    if !schemes.is_empty() {
        let one = table([
            ("CFBundleURLName", b.id.as_str().into()),
            ("CFBundleURLSchemes", schemes.into()),
        ]);
        put("CFBundleURLTypes", Info::List(vec![one]));
    }
    if !b.activities.is_empty() {
        put("NSUserActivityTypes", b.activities.clone().into());
    }
    if !b.services.is_empty() {
        let one = |(id, title): &(String, String)| {
            table([
                ("NSMessage", "threersService".into()),
                ("NSPortName", b.name.as_str().into()),
                ("NSUserData", id.as_str().into()),
                ("NSMenuItem", table([("default", title.as_str().into())])),
                ("NSSendTypes", vec!["public.utf8-plain-text"].into()),
                ("NSRequiredContext", table([])),
            ])
        };
        put(
            "NSServices",
            Info::List(b.services.iter().map(one).collect()),
        );
    }
    if b.dock_at_rest {
        put("NSDockTilePlugIn", "DockTile.docktileplugin".into());
    }
    all
}

/// Text, as Swift's source has it.
fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out += &format!("\\u{{{:x}}}", u32::from(c)),
            c => out.push(c),
        }
    }
    out + "\""
}

/// The actions, as the system wants them: compiled Swift, whose text it reads
/// at the time it is compiled. Each opens a URL of the app's.
fn actions(b: &Bundle) -> String {
    let scheme = quoted(&b.own_scheme());
    let host = quoted(HOST);
    let mut out = format!(
        "import AppIntents\nimport AppKit\nimport ExtensionFoundation\n\n\
         func tell(_ id: String, _ values: [(String, String)]) async throws {{\n    \
         var url = URLComponents()\n    url.scheme = {scheme}\n    url.host = {host}\n    \
         url.path = \"/\" + id\n    \
         if !values.isEmpty {{\n        \
         let all = CharacterSet(charactersIn: \"&=+%#?\").inverted.intersection(.urlQueryAllowed)\n        \
         url.percentEncodedQuery = values.map {{\n            \
         $0.0 + \"=\" + ($0.1.addingPercentEncoding(withAllowedCharacters: all) ?? \"\")\n        \
         }}.joined(separator: \"&\")\n    }}\n    \
         guard let url = url.url else {{ return }}\n    \
         _ = try await NSWorkspace.shared.open(url, configuration: NSWorkspace.OpenConfiguration())\n}}\n"
    );
    for (n, a) in b.actions.iter().enumerate() {
        for (i, p) in a.asks.iter().enumerate() {
            let ParamKind::Choice(all) = &p.kind else {
                continue;
            };
            let (mut cases, mut names) = (String::new(), String::new());
            for (c, title) in all.iter().enumerate() {
                cases += &format!("    case c{c} = {c}\n");
                names += &format!(".c{c}: {}, ", quoted(title));
            }
            out += &format!(
                "\nenum Choice{n}x{i}: Int, AppEnum {{\n{cases}    \
                 static let typeDisplayRepresentation: TypeDisplayRepresentation = {}\n    \
                 static let caseDisplayRepresentations: [Self: DisplayRepresentation] = [{names}]\n}}\n",
                quoted(&p.title)
            );
        }
        out += &format!("\nstruct Action{n}: AppIntent {{\n    static let title: LocalizedStringResource = {}\n", quoted(&a.title));
        if !a.about.is_empty() {
            out += &format!(
                "    static let description = IntentDescription({})\n",
                quoted(&a.about)
            );
        }
        let mut values = String::new();
        for (i, p) in a.asks.iter().enumerate() {
            let (kind, letter, text) = match &p.kind {
                ParamKind::Text => ("String".to_owned(), 't', format!("p{i}")),
                ParamKind::Number => ("Double".to_owned(), 'n', format!("String(p{i})")),
                ParamKind::Toggle => ("Bool".to_owned(), 'b', format!("p{i} ? \"1\" : \"0\"")),
                ParamKind::Choice(_) => (
                    format!("Choice{n}x{i}"),
                    'c',
                    format!("String(p{i}.rawValue)"),
                ),
            };
            out += &format!(
                "    @Parameter(title: {}) var p{i}: {kind}\n",
                quoted(&p.title)
            );
            values += &format!("({}, {text}), ", quoted(&format!("{letter}.{}", p.id)));
        }
        out += &format!(
            "    func perform() async throws -> some IntentResult {{\n        \
             try await tell({}, [{values}])\n        return .result()\n    }}\n}}\n",
            quoted(&a.id)
        );
    }
    out + "\n@main struct Actions: AppIntentsExtension {}\n"
}

/// The widget: it shows the picture in the folder it shares with the app.
fn widget(b: &Bundle, w: &super::Widget) -> String {
    format!(
        r#"import AppKit
import SwiftUI
import WidgetKit

struct Shown: TimelineEntry {{
    let date: Date
    let picture: NSImage?
}}

struct Pictures: TimelineProvider {{
    func now() -> Shown {{
        let folder = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: {group})
        let file = folder?.appendingPathComponent("widget.png")
        return Shown(date: .now, picture: file.flatMap {{ NSImage(contentsOf: $0) }})
    }}
    func placeholder(in context: Context) -> Shown {{ Shown(date: .now, picture: nil) }}
    func getSnapshot(in context: Context, completion: @escaping (Shown) -> Void) {{
        completion(now())
    }}
    func getTimeline(in context: Context, completion: @escaping (Timeline<Shown>) -> Void) {{
        completion(Timeline(entries: [now()], policy: .after(.now + 900)))
    }}
}}

@main struct Picture: Widget {{
    var body: some WidgetConfiguration {{
        StaticConfiguration(kind: "picture", provider: Pictures()) {{ shown in
            Group {{
                if let picture = shown.picture {{
                    Image(nsImage: picture).resizable().scaledToFit()
                }} else {{
                    Image(systemName: "photo").font(.largeTitle)
                }}
            }}
            .containerBackground(.fill.tertiary, for: .widget)
        }}
        .configurationDisplayName({title})
        .description({about})
    }}
}}
"#,
        group = quoted(&group(b)),
        title = quoted(&w.title),
        about = quoted(&w.about),
    )
}

/// What `set_widget` has the system do: only Swift can say it.
const RELOAD: &str = "import WidgetKit\n\n@_cdecl(\"threers_reload_widgets\")\n\
    public func reload() { WidgetCenter.shared.reloadAllTimelines() }\n";

/// What the compiler writes down of the actions, for the system to read.
const PROTOCOLS: &str = r#"["AppIntent", "EntityQuery", "AppEntity", "TransientEntity", "AppEnum",
 "AppShortcutProviding", "AppShortcutsProvider", "AnyResolverProviding",
 "AppIntentsPackage", "DynamicOptionsProvider", "_IntentValueRepresentable"]"#;

/// Takes an app away that was made here, and no other.
pub(super) fn remove(app: &Path) -> Result<(), Error> {
    if !app.exists() {
        return Ok(());
    }
    let info = std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap_or_default();
    if !info.contains(MARK) {
        return Err(Error::new(format!(
            "{} is there, and was not made here",
            app.display()
        )));
    }
    std::fs::remove_dir_all(app).map_err(bad)
}

/// A folder to work in, gone at the end.
struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn package(b: &Bundle, program: &Path, folder: &Path) -> Result<PathBuf, Error> {
    std::fs::create_dir_all(folder).map_err(bad)?;
    let app = folder.join(format!("{}.app", b.name));
    inside_itself(program, &app)?;
    remove(&app)?;
    let work = Work(folder.join(format!(".{}-{}", b.id, std::process::id())));
    std::fs::create_dir_all(&work.0).map_err(bad)?;
    let made = Making {
        b,
        app: &app,
        work: &work.0,
        min: min(b),
        archs: tool("lipo", ["-archs".as_ref(), program.as_os_str()])?
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
    }
    .all(program);
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&app);
    }
    made.map(|()| app)
}

/// Has the system look at it now: its files, URLs, services and actions.
pub(super) fn told(app: &Path) {
    let at = "/System/Library/Frameworks/CoreServices.framework/Frameworks/\
              LaunchServices.framework/Support/lsregister";
    if let Err(e) = tool(at, ["-f".as_ref(), app.as_os_str()]) {
        log::debug!("{e}");
    }
}

struct Making<'a> {
    b: &'a Bundle,
    app: &'a Path,
    work: &'a Path,
    min: String,
    archs: Vec<String>,
}

impl Making<'_> {
    fn all(&self, program: &Path) -> Result<(), Error> {
        let b = self.b;
        let name = program.file_name().and_then(|n| n.to_str());
        let name = name.ok_or_else(|| Error::new("the program has no name"))?;
        let inside = self.app.join("Contents");
        std::fs::create_dir_all(inside.join("MacOS")).map_err(bad)?;
        std::fs::create_dir_all(inside.join("Resources")).map_err(bad)?;
        std::fs::copy(program, inside.join("MacOS").join(name)).map_err(bad)?;
        write(&inside.join("PkgInfo"), "APPL????")?;
        let mut info = info(b, name);
        let more = self.icon(&mut info)?;
        info.extend(b.info.clone());
        let at = inside.join("Info.plist");
        write(&at, plist(&info))?;
        if let Some(more) = more {
            // Its plist is what it says it is, not what this could know.
            tool(
                "/usr/libexec/PlistBuddy",
                [
                    "-c",
                    &format!("Merge {}", more.display()),
                    &at.to_string_lossy(),
                ],
            )?;
        }
        if b.dock_at_rest {
            self.dock_tile()?;
        }
        if !b.actions.is_empty() || b.widget.is_some() {
            // The command line tools alone cannot make these.
            match tool("xcodebuild", ["-version"]) {
                Ok(_) => {
                    if !b.actions.is_empty() {
                        self.actions()?;
                    }
                    if let Some(w) = &b.widget {
                        self.widget(w)?;
                    }
                }
                Err(_) => eprintln!(
                    "{}: no Xcode here, so this app has no actions in Shortcuts and no widget",
                    b.name
                ),
            }
        }
        self.sign()
    }

    /// Returns a plist to put in, if its tool makes one.
    fn icon(&self, info: &mut Vec<(String, Info)>) -> Result<Option<PathBuf>, Error> {
        let to = self.app.join("Contents/Resources");
        let png = match &self.b.icon {
            None => return Ok(None),
            Some(Picture::Pixels(w, h, p)) => {
                let bytes = png(*w, *h, p);
                let at = self.work.join("icon.png");
                write(
                    &at,
                    bytes.ok_or_else(|| Error::new("the icon's pixels are not of its size"))?,
                )?;
                at
            }
            Some(Picture::File(f)) => {
                if !f.exists() {
                    return Err(Error::new(format!("there is no icon {}", f.display())));
                }
                f.clone()
            }
        };
        let end = png.extension().and_then(|e| e.to_str()).unwrap_or_default();
        if end == "icon" {
            let partial = self.work.join("icon.plist");
            let name = png.file_stem().unwrap_or_default();
            let all: Vec<&std::ffi::OsStr> = vec![
                "actool".as_ref(),
                png.as_os_str(),
                "--compile".as_ref(),
                to.as_os_str(),
                "--platform".as_ref(),
                "macosx".as_ref(),
                "--minimum-deployment-target".as_ref(),
                self.min.as_ref(),
                "--app-icon".as_ref(),
                name,
                "--include-all-app-icons".as_ref(),
                "--output-partial-info-plist".as_ref(),
                partial.as_os_str(),
                "--errors".as_ref(),
            ];
            tool("xcrun", all)?;
            return Ok(Some(partial));
        }
        info.push(("CFBundleIconFile".into(), "AppIcon".into()));
        let icns = to.join("AppIcon.icns");
        if end == "icns" {
            std::fs::copy(&png, icns).map_err(bad)?;
            return Ok(None);
        }
        let set = self.work.join("AppIcon.iconset");
        std::fs::create_dir_all(&set).map_err(bad)?;
        for n in [16, 32, 128, 256, 512] {
            for (size, name) in [
                (n, format!("icon_{n}x{n}.png")),
                (2 * n, format!("icon_{n}x{n}@2x.png")),
            ] {
                let (size, out) = (size.to_string(), set.join(name));
                let all: [&std::ffi::OsStr; 9] = [
                    "-s".as_ref(),
                    "format".as_ref(),
                    "png".as_ref(),
                    "-z".as_ref(),
                    size.as_ref(),
                    size.as_ref(),
                    png.as_os_str(),
                    "--out".as_ref(),
                    out.as_os_str(),
                ];
                tool("sips", all)?;
            }
        }
        let all: [&std::ffi::OsStr; 5] = [
            "-c".as_ref(),
            "icns".as_ref(),
            set.as_os_str(),
            "-o".as_ref(),
            icns.as_os_str(),
        ];
        tool("iconutil", all)?;
        Ok(None)
    }

    /// The Dock loads it while the app does not run. The Dock is the Mac's
    /// own kind of program, whatever the app is.
    fn dock_tile(&self) -> Result<(), Error> {
        let to = self
            .app
            .join("Contents/PlugIns/DockTile.docktileplugin/Contents");
        let source = self.work.join("DockTile.m");
        write(&source, include_str!("DockTile.m"))?;
        std::fs::create_dir_all(to.join("MacOS")).map_err(bad)?;
        let min = format!("-mmacosx-version-min={}", self.min);
        let out = to.join("MacOS/DockTile");
        let words = "clang -fobjc-arc -O2 -bundle -arch arm64 -arch x86_64 -framework AppKit";
        let mut all: Vec<&std::ffi::OsStr> = words.split(' ').map(AsRef::as_ref).collect();
        all.extend([
            min.as_ref(),
            source.as_os_str(),
            "-o".as_ref(),
            out.as_os_str(),
        ]);
        tool("xcrun", all)?;
        let id = format!("{}.docktile", self.b.id);
        let mut info = common(self.b, &id, "DockTile", "DockTile", "BNDL");
        info.push(("NSPrincipalClass".into(), "ThreersDockTilePlugIn".into()));
        write(&to.join("Info.plist"), plist(&info))
    }

    /// Compiles Swift for each kind of Mac the program is for.
    fn swift(&self, source: &str, module: &str, more: &[&str], out: &Path) -> Result<(), Error> {
        let here = self.work.join(module);
        let file = here.join(format!("{module}.swift"));
        write(&file, source)?;
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let mut slices = Vec::new();
        for arch in &self.archs {
            let (slice, target) = (
                s(&here.join(arch)),
                format!("{arch}-apple-macos{}", self.min),
            );
            let words = "swiftc -O -wmo -parse-as-library -module-name";
            let mut all: Vec<String> = words.split(' ').map(str::to_owned).collect();
            all.extend([module.into(), "-target".into(), target]);
            all.extend(
                more.iter().map(|m| {
                    m.replace("{arch}", &s(&here.join(format!("{arch}.swiftconstvalues"))))
                }),
            );
            all.extend([s(&file), "-o".into(), slice.clone()]);
            tool("xcrun", all)?;
            slices.push(slice);
        }
        if let Some(d) = out.parent() {
            std::fs::create_dir_all(d).map_err(bad)?;
        }
        slices.insert(0, "-create".into());
        slices.extend(["-output".into(), s(out)]);
        tool("lipo", slices).map(|_| ())
    }

    fn extension(&self, module: &str, folder: &str, point: (&str, Info)) -> Result<PathBuf, Error> {
        let to = self
            .app
            .join(format!("Contents/{folder}/{module}.appex/Contents"));
        std::fs::create_dir_all(to.join("Resources")).map_err(bad)?;
        let id = format!("{}.{module}", self.b.id);
        let mut info = common(self.b, &id, &self.b.name, module, "XPC!");
        info.push((point.0.into(), point.1));
        write(&to.join("Info.plist"), plist(&info))?;
        Ok(to)
    }

    fn actions(&self) -> Result<(), Error> {
        let point = table([(
            "EXExtensionPointIdentifier",
            "com.apple.appintents-extension".into(),
        )]);
        let to = self.extension("Actions", "Extensions", ("EXAppExtensionAttributes", point))?;
        let protocols = self.work.join("protocols.json");
        write(&protocols, PROTOCOLS)?;
        let program = to.join("MacOS/Actions");
        let gather = protocols.to_string_lossy();
        let more = [
            "-application-extension",
            "-framework",
            "AppIntents",
            "-framework",
            "AppKit",
            "-Xfrontend",
            "-emit-const-values-path",
            "-Xfrontend",
            "{arch}",
            "-Xfrontend",
            "-const-gather-protocols-file",
            "-Xfrontend",
            &*gather,
        ];
        self.swift(&actions(self.b), "Actions", &more, &program)?;
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let here = self.work.join("Actions");
        let (sources, values) = (self.work.join("sources"), self.work.join("values"));
        write(&sources, s(&here.join("Actions.swift")) + "\n")?;
        let each = self
            .archs
            .iter()
            .map(|a| s(&here.join(format!("{a}.swiftconstvalues"))) + "\n");
        write(&values, each.collect::<String>())?;
        let compiler = PathBuf::from(tool("xcrun", ["--find", "swiftc"])?);
        // …/XcodeDefault.xctoolchain/usr/bin/swiftc
        let chain = compiler.ancestors().nth(3).unwrap_or(&compiler);
        let version = tool("xcodebuild", ["-version"])?;
        let version = version
            .split_whitespace()
            .last()
            .unwrap_or_default()
            .to_owned();
        let arch = self.archs.first().map_or("arm64", |a| a);
        let resources = to.join("Resources");
        let said = tool(
            "xcrun",
            [
                "appintentsmetadataprocessor".to_owned(),
                "--output".into(),
                s(&resources),
                "--toolchain-dir".into(),
                s(chain),
                "--module-name".into(),
                "Actions".into(),
                "--sdk-root".into(),
                tool("xcrun", ["--show-sdk-path"])?,
                "--xcode-version".into(),
                version,
                "--platform-family".into(),
                "macOS".into(),
                "--deployment-target".into(),
                self.min.clone(),
                "--target-triple".into(),
                format!("{arch}-apple-macos{}", self.min),
                "--bundle-identifier".into(),
                format!("{}.Actions", self.b.id),
                "--binary-file".into(),
                s(&program),
                "--source-file-list".into(),
                s(&sources),
                "--swift-const-vals-list".into(),
                s(&values),
            ],
        )?;
        if !resources.join("Metadata.appintents").exists() {
            return Err(Error::new(format!("Xcode found no actions: {said}")));
        }
        Ok(())
    }

    fn widget(&self, w: &super::Widget) -> Result<(), Error> {
        let point = table([(
            "NSExtensionPointIdentifier",
            "com.apple.widgetkit-extension".into(),
        )]);
        let to = self.extension("Widget", "PlugIns", ("NSExtension", point))?;
        let words =
            "-application-extension -framework WidgetKit -framework SwiftUI -framework AppKit \
                     -Xlinker -e -Xlinker _NSExtensionMain";
        let more: Vec<&str> = words.split_whitespace().collect();
        self.swift(
            &widget(self.b, w),
            "Widget",
            &more,
            &to.join("MacOS/Widget"),
        )?;
        let more = [
            "-emit-library",
            "-framework",
            "WidgetKit",
            "-Xlinker",
            "-install_name",
            "-Xlinker",
            "@rpath/libThreersWidgets.dylib",
        ];
        let to = self.app.join("Contents/Frameworks/libThreersWidgets.dylib");
        self.swift(RELOAD, "ThreersWidgets", &more, &to)
    }

    /// From the inside out. An extension is in a sandbox, or the system does
    /// not run it.
    fn sign(&self) -> Result<(), Error> {
        let b = self.b;
        let said = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
        let identity = b.identity.clone().or_else(|| said("THREERS_SIGN"));
        let notary = b.notary.clone().or_else(|| said("THREERS_NOTARY"));
        if notary.is_some() && identity.is_none() {
            return Err(Error::new(
                "Apple checks only what is signed for other Macs: see Bundle::sign",
            ));
        }
        let sign = |what: &Path, entitlements: Option<&Path>| {
            let mut all: Vec<&std::ffi::OsStr> = vec!["--force".as_ref(), "--sign".as_ref()];
            all.push(identity.as_deref().unwrap_or("-").as_ref());
            if identity.is_some() {
                all.extend([
                    "--options".as_ref(),
                    "runtime".as_ref(),
                    "--timestamp".as_ref(),
                ] as [&std::ffi::OsStr; 3]);
            }
            if let Some(e) = entitlements {
                all.extend(["--entitlements".as_ref(), e.as_os_str()]);
            }
            all.push(what.as_os_str());
            tool("codesign", all).map(|_| ())
        };
        let groups = || {
            (
                "com.apple.security.application-groups".to_owned(),
                Info::from(vec![group(b)]),
            )
        };
        let mut boxed = vec![("com.apple.security.app-sandbox".to_owned(), Info::On(true))];
        let mut own = Vec::new();
        if b.widget.is_some() {
            boxed.push(groups());
            // Without a team's name this would keep the app from starting.
            own.extend(identity.is_some().then(groups));
        }
        own.extend(b.entitlements.clone());
        let boxed_at = self.work.join("box.plist");
        write(&boxed_at, plist(&boxed))?;
        let inside = self.app.join("Contents");
        for folder in ["Frameworks", "PlugIns", "Extensions"] {
            for one in std::fs::read_dir(inside.join(folder))
                .into_iter()
                .flatten()
                .flatten()
            {
                let at = one.path();
                let extension = at.extension().is_some_and(|e| e == "appex");
                sign(&at, extension.then_some(&*boxed_at))?;
            }
        }
        let own_at = self.work.join("own.plist");
        write(&own_at, plist(&own))?;
        sign(self.app, (!own.is_empty()).then_some(&*own_at))?;
        let args = [
            "--verify".as_ref(),
            "--deep".as_ref(),
            "--strict".as_ref(),
            self.app.as_os_str(),
        ];
        tool("codesign", args)?;
        if let Some(profile) = notary {
            let zip = self.work.join("app.zip");
            tool(
                "ditto",
                [
                    "-c".as_ref(),
                    "-k".as_ref(),
                    "--keepParent".as_ref(),
                    self.app.as_os_str(),
                    zip.as_os_str(),
                ],
            )?;
            let all: [&std::ffi::OsStr; 6] = [
                "notarytool".as_ref(),
                "submit".as_ref(),
                zip.as_os_str(),
                "--keychain-profile".as_ref(),
                profile.as_ref(),
                "--wait".as_ref(),
            ];
            tool("xcrun", all)?;
            tool(
                "xcrun",
                ["stapler".as_ref(), "staple".as_ref(), self.app.as_os_str()],
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_quoted_in_each_language() {
        let b = super::super::example().info("LSMinimumSystemVersion", "15.0");
        let mut all = info(&b, "parts");
        all.extend(b.info.clone());
        let p = plist(&all);
        assert!(p.contains("<string>Parts &amp; Co</string>"));
        assert!(p.contains("Measure &lt;this&gt;"));
        assert!(
            p.contains("<string>com.example.parts</string>\n</array>"),
            "{p}"
        );
        // The program's own word is the last.
        assert!(p.contains("15.0") && !p.contains("14.0"));
        let s = actions(&b);
        assert!(
            s.contains(r#"LocalizedStringResource = "Show \"Part\"""#),
            "{s}"
        );
        assert!(s.contains(r#"("c.unit", String(p3.rawValue))"#));
        assert_eq!(quoted("a\\(b)\n"), "\"a\\\\(b)\\u{a}\"");
    }

    /// With the real tools: needs Xcode, and a minute.
    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "compiles Swift with Xcode: cargo test -p threers-window -- --ignored"]
    fn a_whole_app_is_made() {
        let folder = std::env::temp_dir().join(format!("threers-bundle-{}", std::process::id()));
        let b = super::super::example().dock_at_rest(true);
        let app = b.package(Path::new("/usr/bin/true"), &folder).unwrap();
        for part in [
            "Extensions/Actions.appex/Contents/Resources/Metadata.appintents",
            "PlugIns/Widget.appex/Contents/MacOS/Widget",
            "PlugIns/DockTile.docktileplugin",
            "Frameworks/libThreersWidgets.dylib",
            "Resources/AppIcon.icns",
        ] {
            assert!(app.join("Contents").join(part).exists(), "{part}");
        }
        // Over itself; but not over what is another's.
        b.package(Path::new("/usr/bin/true"), &folder).unwrap();
        write(&app.join("Contents/Info.plist"), "<plist/>").unwrap();
        assert!(b.package(Path::new("/usr/bin/true"), &folder).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
