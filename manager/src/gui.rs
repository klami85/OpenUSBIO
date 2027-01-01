use crate::i18n::{self, t};
use crate::{
    driver, instrument, manager_data, proxy, release, save_manual, scan, windows_app, Installation,
    ScanResults,
};
use eframe::egui::{self, Color32, RichText};
use native_windows_gui as nwg;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

const MIN_WINDOW_WIDTH: f32 = 1020.0;
const MIN_WINDOW_HEIGHT: f32 = 690.0;
const INITIAL_WINDOW_HEIGHT: f32 = 900.0;

struct Palette {
    background: Color32,
    panel: Color32,
    card: Color32,
    border: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
    selected: Color32,
    positive: Color32,
}

impl Palette {
    fn new(dark: bool) -> Self {
        let colors = if dark {
            [
                0x11151d, 0x171d28, 0x1b2330, 0x303d50, 0xf0f4fa, 0xa8b5c8, 0x9fe5db, 0x233d44,
                0x8be4b7,
            ]
        } else {
            [
                0xf0f4f9, 0xf8fafd, 0xffffff, 0xcdd8e5, 0x192a3c, 0x495d74, 0x11655c, 0xd8eeeb,
                0x246442,
            ]
        };
        let [background, panel, card, border, text, muted, accent, selected, positive] = colors
            .map(|rgb: u32| Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8));
        Self {
            background,
            panel,
            card,
            border,
            text,
            muted,
            accent,
            selected,
            positive,
        }
    }

    fn frame(&self, fill: Color32) -> egui::Frame {
        egui::Frame::new()
            .fill(fill)
            .stroke(egui::Stroke::new(1.0_f32, self.border))
            .corner_radius(10)
            .inner_margin(16)
    }
}

#[derive(Clone, Copy)]
enum DialogTone {
    Neutral,
    Cancel,
    Proceed,
    Destructive,
    Warning,
}

fn dialog_button(label: &str, tone: DialogTone) -> egui::Button<'_> {
    let fill = match tone {
        DialogTone::Neutral => None,
        DialogTone::Cancel => None,
        DialogTone::Proceed => Some(Color32::from_rgb(0x46, 0x78, 0x58)),
        DialogTone::Destructive => Some(Color32::from_rgb(0x92, 0x50, 0x50)),
        DialogTone::Warning => Some(Color32::from_rgb(0xA2, 0x76, 0x43)),
    };
    let mut button = egui::Button::new(RichText::new(label).size(14.5)).min_size(egui::vec2(128.0, 40.0));
    if let Some(fill) = fill {
        let text = if matches!(tone, DialogTone::Warning) {
            Color32::from_rgb(0x17, 0x17, 0x17)
        } else {
            Color32::WHITE
        };
        button = egui::Button::new(RichText::new(label).size(14.5).strong().color(text))
            .fill(fill)
            .min_size(egui::vec2(128.0, 40.0));
    }
    button
}

// Shared modal layout: uniform surface, spacing, header and footer.
fn manager_modal(id: &str, dark: bool) -> egui::Modal {
    let colors = Palette::new(dark);
    egui::Modal::new(egui::Id::new(id))
        .frame(colors.frame(colors.card).inner_margin(20))
}

fn dialog_width(ui: &mut egui::Ui, width: f32) {
    ui.set_width(width.min((ui.ctx().content_rect().width() - 64.0).max(240.0)));
    ui.spacing_mut().item_spacing = egui::vec2(10.0, 6.0);
    ui.style_mut().override_font_id = Some(egui::FontId::proportional(14.5));
}

fn dialog_header(ui: &mut egui::Ui, title: &str) -> bool {
    let close = ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = 34.0;
        ui.label(RichText::new(title).size(21.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_sized([34.0, 34.0], egui::Button::new(RichText::new("×").size(23.0)).frame(false))
                .on_hover_text(t("Close"))
                .clicked()
        }).inner
    }).inner;
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);
    close
}

fn dialog_footer(ui: &mut egui::Ui) {
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(8.0);
}

fn dialog_warning(ui: &mut egui::Ui, title: &str, message: &str, dark: bool) {
    let (fill, stroke, heading) = if dark {
        (Color32::from_rgb(57, 43, 29), Color32::from_rgb(119, 88, 52), Color32::from_rgb(255, 195, 117))
    } else {
        (Color32::from_rgb(255, 244, 224), Color32::from_rgb(219, 177, 108), Color32::from_rgb(112, 64, 15))
    };
    egui::Frame::new().fill(fill).stroke(egui::Stroke::new(1.0, stroke))
        .corner_radius(8).inner_margin(12).show(ui, |ui| {
            // Reserve the available width inside the frame so wrapped text remains readable.
            ui.set_min_width(ui.available_width());
        ui.label(RichText::new(title).size(16.0).strong().color(heading));
        dialog_text(ui, message, Palette::new(dark).text);
        });
}

#[derive(Clone, Copy)]
enum ZadigAction {
    None,
    Cancel,
    Import,
    Download,
    Open,
}

enum Job {
    Imported(String),
    Scan {
        results: ScanResults,
        proxy_error: Option<io::Error>,
    },
    Prepared(driver::Prepared),
    ZadigClosed,
    Message(String),
    PermissionDenied(AdminOperation),
    AdminAccepted,
}

enum Source {
    Bundled,
    Repair,
    Release(release::Version),

}

enum Confirm {
    ManualSdk(PathBuf, PathBuf),
    Proxy {
        confirmed: bool,
        targets: Vec<PathBuf>,
        hide: Option<PathBuf>,
        action: ProxyAction,
        source: Source,
    },
    Administrator(AdminOperation),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Install,
    Update,
    Reinstall,
    Uninstall,
    Remove,
    Hide,
}

impl Operation {
    fn from_selection(action: ProxyAction, source: &Source, empty: bool) -> Self {
        match action {
            ProxyAction::Remove if empty => Self::Hide,
            ProxyAction::Remove => Self::Remove,
            ProxyAction::Install if matches!(source, Source::Repair) => Self::Reinstall,
            ProxyAction::Install => Self::Install,
            ProxyAction::Update => Self::Update,
            ProxyAction::Uninstall => Self::Uninstall,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Update => "update",
            Self::Reinstall => "reinstall",
            Self::Uninstall => "uninstall",
            Self::Remove => "remove",
            Self::Hide => "hide",
        }
    }

    fn elevated(key: &str, hide: bool, entries: &[(PathBuf, Option<PathBuf>)]) -> Option<Self> {
        [Self::Install, Self::Update, Self::Reinstall, Self::Uninstall, Self::Remove]
            .into_iter().find(|op| {
                let installing = !matches!(*op, Self::Uninstall | Self::Remove);
                op.key() == key && hide == (*op == Self::Remove) && !entries.is_empty()
                    && entries.iter().all(|(_, payload)| payload.is_some() == installing)
            })
    }

    fn title(self) -> &'static str {
        match self {
            Self::Install => t("Install OpenUSBIO Proxy"),
            Self::Update => t("Update OpenUSBIO Proxy"),
            Self::Reinstall => t("Reinstall OpenUSBIO Proxy"),
            Self::Uninstall => t("Uninstall OpenUSBIO Proxy"),
            Self::Remove => t("Uninstall proxy and remove from list"),
            Self::Hide => t("Remove from list"),
        }
    }

    fn progress(self) -> &'static str {
        match self {
            Self::Install => t("Installing OpenUSBIO Proxy…"),
            Self::Update => t("Updating OpenUSBIO Proxy…"),
            Self::Reinstall => t("Reinstalling OpenUSBIO Proxy…"),
            Self::Uninstall => t("Uninstalling OpenUSBIO Proxy…"),
            Self::Remove => t("Uninstalling the proxy and removing the application from the list…"),
            Self::Hide => t("Removing the application from the list…"),
        }
    }

    fn done(self) -> &'static str {
        match self {
            Self::Install => t("OpenUSBIO Proxy installed."),
            Self::Update => t("OpenUSBIO Proxy updated."),
            Self::Reinstall => t("OpenUSBIO Proxy reinstalled."),
            Self::Uninstall => t("OpenUSBIO Proxy uninstalled."),
            Self::Remove => t("Proxy uninstalled. Application removed from the list."),
            Self::Hide => t("Application removed from the list."),
        }
    }
}

#[derive(Default)]
struct Summary {
    plan: Vec<FolderPlan>,
    details: String,
    warnings: Vec<(String, String)>,
}

struct AdminOperation {
    keep_settings: Option<bool>,
    kind: Operation,
    hide: Option<PathBuf>,
    confirmed: bool,
    entries: Vec<(PathBuf, Option<PathBuf>)>,
}

impl AdminOperation {
    fn run(self, prompt_for_admin: bool) -> io::Result<Job> {
        self.run_with_scan(prompt_for_admin, scan)
    }

    fn run_with_scan(
        self,
        prompt_for_admin: bool,
        scan_applications: impl FnOnce() -> io::Result<ScanResults>,
    ) -> io::Result<Job> {
        if self.hide.is_some() && crate::scan_hidden(&manager_data()?.join("hidden.json"))?.1 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, t(crate::INVALID_HIDDEN)));
        }
        let result = if self.entries.is_empty() { Ok(()) } else {
            proxy::apply_with_settings(self.confirmed, &self.entries, self.keep_settings == Some(false))
        };
        let proxy_error = match result {
            Ok(()) => match &self.hide {
                Some(exe) => manager_data().and_then(|dir| crate::set_hidden(&dir, exe, true)).err().map(|error| {
                    if self.kind == Operation::Remove {
                        io::Error::other(format!("{} {error}", t("Proxy uninstalled, but the application could not be removed from the list.")))
                    } else { error }
                }),
                None => None,
            },
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied && prompt_for_admin && !self.entries.is_empty() => {
                return Ok(Job::PermissionDenied(self));
            }
            Err(error) => Some(error),
        };
        let results = scan_applications().map_err(|scan_error| match &proxy_error {
            Some(error) => io::Error::other(format!(
                "{}\n\n{} {scan_error}",
                proxy_error_message(error),
                t("Could not refresh the application list."),
            )),
            None => io::Error::other(format!("{} {} {scan_error}", self.kind.done(), t("Could not refresh the application list."))),
        })?;
        Ok(Job::Scan { results, proxy_error })
    }
}

fn proxy_error_message(error: &io::Error) -> String {
    if matches!(error.raw_os_error(), Some(32 | 33)) {
        format!(
            "{}\n\n{error}",
            t("Close the application or service using this library, then try again.")
        )
    } else {
        error.to_string()
    }
}

#[derive(Clone, Copy)]
enum ProxyAction {
    Install,
    Update,
    Uninstall,
    Remove,
}

struct FolderPlan {
    directory: PathBuf,
    libraries: Vec<LibraryChange>,
    extra: Vec<(&'static str, String)>,
}

struct LibraryChange {
    name: String,
    action: String,
    backup: Option<(&'static str, String)>,
    replaced: bool,
}

fn change_label(current: Option<&str>, version: &str, channel: Option<&str>) -> String {
    let label = match current {
        None => format!("{} {version}", t("Install proxy")),
        Some(old) if release::version_key(old) == release::version_key(version) =>
            format!("{} {version}", t("Reinstall")),
        Some(old) => format!("{old} → {version}"),
    };
    match channel {
        Some(channel) => format!("{label} · {channel}"),
        None => label,
    }
}

fn operation_plan(targets: &[PathBuf], uninstall: bool, source: &Source) -> Vec<FolderPlan> {
    let mut groups = BTreeMap::<PathBuf, Vec<&Path>>::new();
    for path in targets {
        if let Some(dir) = path.parent() {
            groups.entry(dir.to_owned()).or_default().push(path);
        }
    }
    let mut plan = Vec::new();
    for (dir, paths) in groups {
        let mut libraries = Vec::new();
        let mut extra = Vec::new();
        let mut dependencies = BTreeSet::new();
        for path in &paths {
            let Some(arch) = proxy::sdk_architecture(path) else { continue };
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let family = if proxy::is_legacy(path) { "Legacy" } else { "XRGA" };
            let backup = proxy::original_path(path, arch);
            let original = backup.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let current = proxy::installed(path);
            let native = current.is_none() && path.exists();
            let mut row = LibraryChange {
                name: format!("{name} · {family}"),
                action: String::new(),
                backup: None,
                replaced: native && (backup.is_file() || proxy::saved_proxy(path).is_file()),
            };
            if native {
                if let (Ok(old), Ok(new)) = (std::fs::read(&backup), std::fs::read(path)) {
                    if old != new {
                        if let Ok(hash) = proxy::hash(&old) {
                            extra.push(("Archive previous backup", format!("{original} → {original}.{hash}.bak")));
                        }
                    }
                }
            }
            if uninstall {
                if native {
                    row.action = t("Keep current SDK").to_owned();
                } else if backup.is_file() {
                    row.action = t("Restore original SDK").to_owned();
                    row.backup = Some(("Restore from", original));
                } else {
                    row.action = t("Original SDK backup missing").to_owned();
                    row.backup = Some(("Expected file", original));
                }
                libraries.push(row);
                continue;
            }

            let bundled = || release::bundled_payload(path).ok().and_then(|p| proxy::installed(&p));
            let (version, channel) = match source {
                Source::Release(v) => (v.tag.trim_start_matches("proxy-v").trim_start_matches('v').to_owned(), Some(v.channel())),
                Source::Repair => (current.as_ref().map(|v| v.version.clone())
                    .or_else(|| proxy::installed(&proxy::saved_proxy(path)).or_else(bundled).map(|p| p.version))
                    .unwrap_or_else(|| "—".into()), None),
                Source::Bundled => (bundled().map_or_else(|| "—".into(), |v| v.version), Some(release::BUNDLED_CHANNEL)),
            };
            row.action = change_label(current.as_ref().map(|p| p.version.as_str()), &version, channel);
            row.backup = Some((if native { "Back up SDK as" } else if backup.is_file() {
                "Keep backup"
            } else { "Missing backup" }, original));
            libraries.push(row);
            let runtime = proxy::configured_runtime(path);
            if !runtime.exists() && (proxy::runtime_snapshot(path).is_file()
                || release::bundled_runtime(arch).ok().flatten().is_some()) {
                dependencies.insert(runtime.file_name().unwrap_or_default().to_string_lossy().into_owned());
            }
        }
        for file in dependencies {
            extra.push(("Install dependency", file));
        }
        // Keep shared runtimes until the final proxy in this directory is removed.
        if uninstall && !crate::SDK_NAMES.iter().any(|name| {
            let p = dir.join(name);
            !paths.iter().any(|target| target.file_name().is_some_and(|f| f.eq_ignore_ascii_case(std::ffi::OsStr::new(name))))
                && (proxy::installed(&p).is_some() || proxy::has_proxy_files(&p))
        }) {
            for (name, snapshot) in proxy::RUNTIME_FILES {
                let runtime = dir.join(name);
                if let Ok(bytes) = std::fs::read(dir.join(snapshot)) {
                    if std::fs::read(&runtime).ok() == Some(bytes) {
                        if runtime.with_extension("dll.openusbio-replaced").exists() {
                            extra.push(("Restore dependency", format!("{name}.openusbio-replaced → {name}")));
                        } else {
                            extra.push(("Remove dependency", name.to_owned()));
                        }
                    }
                }
            }
        }
        plan.push(FolderPlan { directory: dir, libraries, extra });
    }
    plan
}

fn dialog_text(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(14.5).color(color)).wrap().selectable(true));
}

fn show_folder(ui: &mut egui::Ui, folder: &FolderPlan, colors: &Palette) {
    ui.label(RichText::new(t("Installation directory")).size(15.0).strong());
    dialog_text(ui, &folder.directory.display().to_string(), colors.muted);
    ui.add_space(8.0);
    colors.frame(colors.panel).inner_margin(12).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        for (i, row) in folder.libraries.iter().enumerate() {
            if i > 0 { ui.separator(); }
            ui.columns(2, |cols| {
                cols[0].label(RichText::new(&row.name).size(16.0).strong());
                dialog_text(&mut cols[1], &row.action, colors.accent);
            });
            if let Some((label, file)) = &row.backup {
                dialog_text(ui, &format!("{}  ·  {file}", t(label)), colors.muted);
            }
        }
        if !folder.extra.is_empty() { ui.separator(); }
        for (action, file) in &folder.extra {
            dialog_text(ui, &format!("{}  ·  {file}", t(action)), colors.text);
        }
    });
}


fn settings_choice(kind: Operation, targets: &[PathBuf]) -> Option<bool> {
    (matches!(kind, Operation::Reinstall | Operation::Uninstall | Operation::Remove)
        && targets.iter().any(|target| target.with_file_name(proxy::SETTINGS_FILE).is_file()))
        .then_some(false)
}

struct Prompt {
    keep_settings: Option<bool>,
    plan: Vec<FolderPlan>,
    title: &'static str,
    details: String,
    paths: Vec<PathBuf>,
    warnings: Vec<(String, String)>,
    action: Confirm,
}

struct Manager {
    dark: bool,
    advanced: bool,
    results: Option<ScanResults>,
    selected: Option<PathBuf>,
    selected_library: Option<PathBuf>,
    selected_launch: Option<PathBuf>,
    icons: BTreeMap<PathBuf, egui::TextureHandle>,
    pending: Option<Receiver<io::Result<Job>>>,
    driver_packages: BTreeSet<driver::Package>,
    setup_open: bool,
    setup_acquire_zadig: bool,
    minimum_window_height: Option<f32>,
    bundled_proxy_versions: BTreeMap<String, String>,
    prompt: Option<Prompt>,
    operation: Option<Operation>,
    summary: Summary,
    status: String,
    error: Option<String>,
    show_missing: bool,
    instruments: Vec<instrument::Instrument>,
    driver_scan_failed: bool,
    next_device_check: std::time::Instant,
    library: release::Library,
    catalog: Option<release::Catalog>,
    catalog_pending: Option<Receiver<io::Result<release::Catalog>>>,
    version_selection: Option<String>,
    version_app: Option<PathBuf>,
    updating: bool,
    compatibility_report: Option<crate::report::Report>,
    device_watch: Option<instrument::Watch>,
}

impl Manager {
    fn new(ctx: &egui::Context, elevated: Option<(PathBuf, AdminOperation)>) -> Self {
        let dark = manager_data()
            .ok()
            .and_then(|path| std::fs::read_to_string(path.join("theme.txt")).ok())
            .is_none_or(|value| value.trim() != "light");
        apply_theme(ctx, dark);
        let mut driver_packages: BTreeSet<_> = driver::Package::ALL
            .into_iter()
            .filter(|package| *package != driver::Package::LibusbK && package.cached())
            .collect();
        if [crate::Architecture::X86, crate::Architecture::X64]
            .iter()
            .all(|arch| release::bundled_runtime(*arch).is_ok_and(|bytes| bytes.is_some()))
        {
            driver_packages.insert(driver::Package::LibusbK);
        }
        let mut manager = Self {
            dark,
            advanced: false,
            results: None,
            selected: None,
            selected_library: None,
            selected_launch: None,
            icons: BTreeMap::new(),
            pending: None,
            driver_packages,
            setup_open: false,
            setup_acquire_zadig: false,
            minimum_window_height: None,
            bundled_proxy_versions: release::bundled_versions(),
            prompt: None,
            operation: None,
            summary: Summary::default(),
            status: String::new(),
            error: None,
            show_missing: false,
            instruments: Vec::new(),
            driver_scan_failed: false,
            next_device_check: std::time::Instant::now(),
            library: release::Library::read(),
            catalog: None,
            catalog_pending: None,
            version_selection: None,
            version_app: None,
            updating: false,
            compatibility_report: None,
            device_watch: instrument::Watch::new(ctx),
        };
        if let Some((acknowledgement, operation)) = elevated {
            manager.selected_library = operation.entries.first().map(|(target, _)| target.clone());
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(acknowledgement)
            {
                Ok(_) => {
                    manager.operation = Some(operation.kind);
                    manager.work(ctx, operation.kind.progress(), move || {
                        operation.run(false)
                    });
                }
                Err(error) => {
                    manager.error = Some(error.to_string());
                    manager.refresh(ctx);
                }
            }
        } else {
            manager.refresh(ctx);
        }
        let (sender, receiver) = mpsc::channel();
        manager.catalog_pending = Some(receiver);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(release::catalog());
            ctx.request_repaint();
        });
        manager
    }

    fn work(
        &mut self,
        ctx: &egui::Context,
        status: &str,
        task: impl FnOnce() -> io::Result<Job> + Send + 'static,
    ) {
        if self.pending.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.pending = Some(receiver);
        self.status = status.to_owned();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(task());
            ctx.request_repaint();
        });
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        self.probe_instruments();
        self.work(ctx, t("Scanning applications…"), || {
            crate::catalog::refresh();
            scan().map(|results| Job::Scan {
                results,
                proxy_error: None,
            })
        });
    }

    fn probe_instruments(&mut self) {
        match instrument::connected() {
            Ok(instruments) => {
                self.instruments = instruments;
                self.driver_scan_failed = false;
            }
            Err(_) => {
                self.instruments.clear();
                self.driver_scan_failed = true;
            }
        }
        self.next_device_check = std::time::Instant::now() + std::time::Duration::from_secs(3);
    }

    fn proxy_status(&self, ui: &mut egui::Ui, colors: &Palette) {
        let targets = self.targets();
        let (installed, repair) = proxy::installation_state(&targets);
        ui.vertical(|ui| {
            ui.label(RichText::new("OpenUSBIO Proxy").strong());
            if repair {
                ui.colored_label(colors.accent, format!("{} · {}/{}", t("Repair needed"), installed.len(), targets.len()));
            } else if installed.is_empty() {
                ui.colored_label(colors.muted, t("Not installed"));
            } else {
                let versions: BTreeSet<_> = installed.iter().map(|proxy| proxy.version.as_str()).collect();
                ui.colored_label(colors.positive, format!("{} · {}", t("Installed"),
                    versions.into_iter().collect::<Vec<_>>().join(", ")));
            }
        });
    }

    fn driver_indicator(&self, ui: &mut egui::Ui, colors: &Palette) {
        let device = self
            .instruments
            .iter()
            .find(|device| !instrument::service_matches(&device.service, proxy::Backend::Auto))
            .or_else(|| self.instruments.iter().find(|device| !device.ready()))
            .or_else(|| self.instruments.first());
        let supported =
            device.map(|device| instrument::service_matches(&device.service, proxy::Backend::Auto));
        let status = match supported {
            Some(true) => t("Supported"),
            Some(false) => t("Unsupported"),
            None => "",
        };
        let title = format!("{} {status}", t("USB driver")).trim_end().to_owned();
        let label = device.map_or_else(|| "—".to_owned(), instrument::Instrument::driver_label);
        let contrast = if self.dark { colors.background } else { Color32::WHITE };
        let (fill, text) = match supported {
            Some(true) => (colors.positive, contrast),
            Some(false) => (error_color(self.dark), contrast),
            None => (colors.border, colors.text),
        };
        Self::two_line_status_indicator(ui, 184.0, &title, &label, fill, text)
            .on_hover_text(label);
    }

    fn two_line_status_indicator(
        ui: &mut egui::Ui,
        width: f32,
        title: &str,
        subtitle: &str,
        fill: Color32,
        text: Color32,
    ) -> egui::Response {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, 34.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 4, fill);
        let painter = painter.with_clip_rect(rect.shrink2(egui::vec2(5.0, 0.0)));
        for (line, offset, size) in [(title, 2.0, 13.0), (subtitle, 18.0, 11.0)] {
            painter.text(
                rect.center_top() + egui::vec2(0.0, offset),
                egui::Align2::CENTER_TOP,
                line,
                egui::FontId::proportional(size),
                text,
            );
        }
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{title}\n{subtitle}"))
        });
        response
    }

    fn xrite_guid_ok(&self) -> bool {
        !self.instruments.is_empty()
            && self.instruments.iter().all(|device| device.xrite_interface == Some(true))
    }

    fn instrument_indicator(&self, ui: &mut egui::Ui, colors: &Palette) {
        let contrast = if self.dark {
            colors.background
        } else {
            Color32::WHITE
        };
        let (label, fill, text) =
            if self.driver_scan_failed || self.instruments.iter().any(|device| !device.ready()) {
                (t("i1 error"), error_color(self.dark), contrast)
            } else if self.instruments.is_empty() {
                (t("i1 disconnected"), colors.border, colors.text)
            } else {
                (t("i1 ready"), colors.positive, contrast)
            };
        Self::status_indicator(ui, label, fill, text);
        let guid = if self.instruments.iter().any(|device| device.xrite_interface == Some(false)) {
            Self::two_line_status_indicator(
                ui,
                216.0,
                t("GUID not OK"),
                t("Set up detection for X-Rite apps"),
                error_color(self.dark),
                contrast,
            )
        } else if self.xrite_guid_ok() {
            Self::status_indicator(ui, t("GUID OK"), colors.positive, contrast)
        } else {
            Self::status_indicator(ui, t("GUID unavailable"), colors.border, colors.text)
        };
        guid.on_hover_text(t("Windows interface used by X-Rite Device Services. Configure it again after changing the USB driver or port."));
    }

    fn status_indicator(
        ui: &mut egui::Ui,
        label: &str,
        fill: Color32,
        text: Color32,
    ) -> egui::Response {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(128.0, 34.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 4, fill);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(14.0),
            text,
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, label));
        response
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(receiver) = &self.catalog_pending {
            match receiver.try_recv() {
                Err(TryRecvError::Empty) => {}
                result => {
                    self.catalog_pending = None;
                    self.library = release::Library::read();
                self.catalog = result.ok().and_then(Result::ok);
                }
            }
        }
        let Some(receiver) = &self.pending else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(error) => Err(io::Error::other(error)),
        };
        self.pending = None;
        let kind = self.operation.take();
        let summary = std::mem::take(&mut self.summary);
        match result {
            Ok(Job::Imported(id)) => {
                self.library = release::Library::read();
                let versions = self.library.choices(self.catalog.as_ref(), &self.targets());
                self.status = if versions.iter().any(|v| v.id().eq_ignore_ascii_case(&id)) {
                    self.version_selection = Some(id);
                    t("ZIP imported. The local version is selected.").to_owned()
                } else {
                    t("ZIP imported. This package does not cover all libraries of the selected application.").to_owned()
                };
            }
            Ok(Job::Scan { results, proxy_error }) => {
                self.library = release::Library::read();
                self.probe_instruments();
                self.updating = false;
                self.version_selection = None;
                if self.selected.is_none() {
                    if let Some(library) = &self.selected_library {
                        self.selected = results
                            .applications()
                            .find(|app| app.libraries.contains(library))
                            .map(|app| app.candidate.executable.clone());
                    }
                }
                if self.selected.as_ref().is_none_or(|path| {
                    !results
                        .applications()
                        .any(|app| &app.candidate.executable == path)
                }) {
                    self.selected = results
                        .applications()
                        .next()
                        .map(|app| app.candidate.executable.clone());
                }
                self.icons.clear();
                for path in results.applications().flat_map(|app| {
                    std::iter::once(&app.candidate.executable).chain(app.launches.iter())
                }) {
                    if !self.icons.contains_key(path) {
                        if let Some(icon) = windows_app::icon(path) {
                            self.icons.insert(
                                path.clone(),
                                ctx.load_texture(
                                    path.to_string_lossy(),
                                    icon,
                                    egui::TextureOptions::LINEAR,
                                ),
                            );
                        }
                    }
                }
                self.status = format!(
                    "{} {}",
                    t("Detected installations:"),
                    results.applications().count()
                );
                if let Some(op) = kind {
                    self.status = op.done().to_owned();
                }
                self.results = Some(results);
                if let Some(error) = proxy_error {
                    self.status = if error.get_ref().is_some_and(|error| error.is::<crate::service::RestartRequired>()) {
                        t("Measurement service restart required")
                    } else {
                        t("Operation failed.")
                    }.to_owned();
                    self.error = Some(proxy_error_message(&error));
                }
            }
            Ok(Job::Prepared(prepared)) => {
                self.status = format!(
                    "{} · {}",
                    prepared.package.name(),
                    t("SHA-256 verified. Package ready.")
                );
                if !prepared.signature.is_empty() {
                    self.status.push_str(&format!(" · {}", prepared.signature));
                }
                self.driver_packages.insert(prepared.package);
                if prepared.package == driver::Package::LibusbK {
                    self.status = t("libusbK x86 and x64 are ready. Reinstall the proxy in applications that are missing the runtime.").to_owned();
                }
            }
            Ok(Job::ZadigClosed) => {
                self.driver_packages.insert(driver::Package::Zadig);
                self.probe_instruments();
                self.status = t("Zadig closed. Check the detected USB driver.").to_owned();
            }
            Ok(Job::Message(message)) => {
                self.probe_instruments();
                self.status = message;
            }
            Ok(Job::PermissionDenied(operation)) => {
                let title = operation.kind.title();
                self.status = format!("{title} · {}", t("Administrator rights required"));
                self.prompt = Some(Prompt {
                    keep_settings: operation.keep_settings,
                    title,
                    details: format!("{}\n\n{}", t("Keep measurement applications closed. Approve the Windows prompt to reopen the Manager as administrator and continue."), summary.details),
                    plan: summary.plan,
                    paths: Vec::new(),
                    warnings: summary.warnings,
                    action: Confirm::Administrator(operation),
                });
            }
            Ok(Job::AdminAccepted) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(error) => {
                self.status = t("Operation failed.").to_owned();
                self.error = Some(error.to_string());
            }
        }
        if let Some(op) = kind {
            if let Some(message) = &mut self.error {
                if self.status == t("Operation failed.") {
                    self.status = format!("{} · {}", op.title(), self.status);
                }
                *message = format!("{}\n\n{}", op.title(), t(message));
            }
        }
    }

    fn active(&self) -> Option<&Installation> {
        let selected = self.selected.as_ref()?;
        self.results
            .as_ref()?
            .applications()
            .find(|app| &app.candidate.executable == selected)
    }

    fn target(&self) -> Option<PathBuf> {
        let libraries = &self.active()?.libraries;
        self.selected_library
            .as_ref()
            .filter(|path| libraries.contains(path) && proxy::sdk_architecture(path).is_some())
            .cloned()
            .or_else(|| proxy::selected_target(libraries))
    }

    fn targets(&self) -> Vec<PathBuf> {
        let Some(app) = self.active() else {
            return Vec::new();
        };
        let preferred = self.target();
        Self::application_targets(app, preferred.as_deref())
    }

    fn application_targets(app: &Installation, preferred: Option<&Path>) -> Vec<PathBuf> {
        let mut targets = BTreeMap::new();
        for path in &app.libraries {
            if proxy::sdk_architecture(path).is_none() {
                continue;
            }
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            if preferred == Some(path.as_path()) {
                targets.insert(name, path.clone());
            } else {
                targets.entry(name).or_insert_with(|| path.clone());
            }
        }
        targets.into_values().collect()
    }

    fn bundled_version_for(&self, targets: &[PathBuf]) -> Option<&str> {
        let versions: Option<Vec<_>> = targets
            .iter()
            .map(|path| {
                let name = path.file_name()?.to_str()?.to_ascii_lowercase();
                self.bundled_proxy_versions.get(&name).map(String::as_str)
            })
            .collect();
        versions?.into_iter().min_by_key(|version| release::version_key(version))
    }

    fn proxy_update_available(&self, app: &Installation, preferred: Option<&Path>) -> bool {
        let targets = Self::application_targets(app, preferred);
        let installed: Vec<_> = app.proxies.iter()
            .filter(|proxy| targets.contains(&proxy.path))
            .map(|proxy| release::version_key(&proxy.version))
            .collect();
        self.bundled_version_for(&targets)
            .is_some_and(|version| release::is_proxy_update(release::version_key(version), &installed))
            || self.catalog.as_ref().is_some_and(|catalog| catalog.has_proxy_update(&targets, &installed))
            || self.library.choices(None, &targets).iter().any(|v| !v.prerelease && release::is_proxy_update(release::version_key(&v.tag), &installed))
    }

    fn change_theme(&mut self, ctx: &egui::Context) {
        self.dark = !self.dark;
        apply_theme(ctx, self.dark);
        let write = manager_data().and_then(|folder| {
            proxy::write_staged(
                &folder.join("theme.txt"),
                if self.dark { b"dark\n" } else { b"light\n" },
            )
        });
        self.report(write);
    }

    fn report<T, E: std::fmt::Display>(&mut self, result: Result<T, E>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.error = Some(error.to_string());
                None
            }
        }
    }

    fn review_sdk(&mut self, exe: PathBuf, dll: PathBuf) -> io::Result<()> {
        crate::validate_manual(&exe, &dll)?;
        let warning = proxy::sdk_warning(&dll)?;
        self.prompt = Some(Prompt {
            keep_settings: None,
            title: t("Select SDK manually…"),
            plan: Vec::new(),
            paths: vec![dll.clone()],
            details: if warning.is_none() {
                format!("{}\n{}", exe.display(), t("Recognized SDK version."))
            } else { exe.display().to_string() },
            warnings: warning.into_iter().map(|message|
                (t("SDK compatibility warning").to_owned(), t(message).to_owned())).collect(),
            action: Confirm::ManualSdk(exe, dll),
        });
        Ok(())
    }

    fn add_application(&mut self, ctx: &egui::Context, folder: bool) {
        let result = (|| -> Result<bool, Box<dyn std::error::Error>> {
            let directory = if folder {
                let Some(directory) = pick_path(t("Select installation folder"), None, None)?
                else {
                    return Ok(false);
                };
                Some(directory)
            } else {
                None
            };
            let executable = if let Some(exe) = directory.as_deref().and_then(crate::known_installation) {
                exe
            } else {
                let Some(exe) = pick_path(
                    t("Select application executable"),
                    Some((t("Apps (.exe)"), "*.exe")),
                    directory.as_deref(),
                )? else {
                    return Ok(false);
                };
                crate::known_installation(&exe).unwrap_or(exe)
            };
            let library = if crate::needs_library_picker(&executable)? {
                let sdk_filter = crate::SDK_NAMES.join(";");
                pick_path(
                    t("Select the measurement library (optional)"),
                    Some((t("OpenUSBIO SDK libraries"), &sdk_filter)),
                    executable.parent(),
                )?
            } else {
                None
            };
            if let Some(dll) = library {
                self.review_sdk(executable, dll)?;
                return Ok(false);
            }
            save_manual(&executable, None)?;
            self.selected = Some(std::path::absolute(executable)?);
            self.show_missing = false;
            Ok(true)
        })();
        if self.report(result) == Some(true) {
            self.refresh(ctx);
        }
    }

    fn select_proxy(&mut self, mut targets: Vec<PathBuf>, action: ProxyAction, source: Source) {
        if matches!(action, ProxyAction::Uninstall | ProxyAction::Remove) {
            targets
                .retain(|target| proxy::has_proxy_files(target) || proxy::installed(target).is_some());
        }
        let hide = if matches!(action, ProxyAction::Remove) {
            let Some(app) = self.active().filter(|a| a.shared.is_none()) else { return };
            Some(app.candidate.executable.clone())
        } else { None };
        if targets.is_empty() && hide.is_none() { return; }
        let title = Operation::from_selection(action, &source, targets.is_empty()).title();
        let uninstall = matches!(action, ProxyAction::Uninstall | ProxyAction::Remove);
        let mut warnings = Vec::new();
        if let Source::Release(version) = &source {
            if version.packages.iter().any(|p| p.imported()) {
                warnings.push((t("Local proxy package").to_owned(),
                    t("Only import ZIP files you trust. If included, OpenUSBIO.ini will be installed only when missing.").to_owned()));
            }
        }
        let mut details = String::new();
        if let Some(exe) = &hide {
            let note = t("Rescan will skip this installation. Use Add manually to restore it. The application stays installed.");
            details = format!("{}\n\n{note}", exe.display());
        }
        if !uninstall {
            for target in &targets {
                if let Some(arch) = proxy::sdk_architecture(target) {
                    let backup = proxy::original_path(target, arch);
                    if proxy::installed(target).is_some() && !backup.is_file() {
                        warnings.push((t("Original SDK backup missing").to_owned(),
                            format!("{}\n{}: {}", target.display(),
                                t("The original library backup is missing. Expected filename"),
                                backup.display())));
                    }
                }
            }
        }
        let restart_hints = self.results.as_ref().map_or_else(Vec::new, |results| {
            [crate::SharedSdk::Efi, crate::SharedSdk::EfiLegacy, crate::SharedSdk::XRite]
                .into_iter()
                .filter(|shared| targets.iter().any(|target| results.shared_for_library(target) == Some(*shared)))
                .map(|shared| t(shared.service_hint()))
                .collect::<Vec<_>>()
        });
        if hide.is_some() && !targets.is_empty() {
            if let Some(results) = &self.results {
                let affected: Vec<_> = results.applications().filter(|other| {
                    Some(&other.candidate.executable) != hide.as_ref() &&
                    other.libraries.iter().any(|dll| targets.iter().any(|target|
                        dll.as_os_str().eq_ignore_ascii_case(target.as_os_str())))
                }).map(|other| other.name.clone()).collect();
                if !affected.is_empty() {
                    warnings.push((t("Shared SDK").to_owned(), affected.join(", ")));
                }
            }
        }
        if !restart_hints.is_empty() {
            warnings.push((t("Shared SDK").to_owned(), format!("{}\n{}", 
                t("Changes to a shared SDK affect all applications using it."),
                restart_hints.join("\n"))));
        }
        let mut confirmed = false;
        if !uninstall {
            for target in &targets {
                match proxy::sdk_warning(target) {
                    Ok(Some(message)) => {
                        confirmed = true;
                        warnings.push((t("SDK compatibility warning").to_owned(),
                            format!("{}\n{}\n{}", target.display(), t(message),
                                t("Use Uninstall to restore the original SDK if the application stops working."))));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        self.error = Some(format!("{}\n\n{error}", target.display()));
                        return;
                    }
                }
            }
        }
        self.prompt = Some(Prompt {
            keep_settings: settings_choice(Operation::from_selection(action, &source, targets.is_empty()), &targets),
            title,
            details,
            paths: Vec::new(),
            plan: operation_plan(&targets, uninstall, &source),
            warnings,
            action: Confirm::Proxy { confirmed, targets, hide, action, source },
        });
    }

    // Keep the approved file plan available if Windows requires elevation.
    fn execute(&mut self, ctx: &egui::Context, prompt: Prompt) {
        match prompt.action {
            Confirm::ManualSdk(exe, dll) => {
                if self.report(save_manual(&exe, Some(&dll))).is_some() {
                    self.selected = Some(crate::windows_path(&exe));
                    self.selected_library = Some(crate::windows_path(&dll));
                    self.show_missing = false;
                    self.refresh(ctx);
                }
            }
            Confirm::Proxy {
                confirmed,
                targets,
                hide,
                action,
                source,
            } => {
                let kind = Operation::from_selection(action, &source, targets.is_empty());
                let keep_settings = prompt.keep_settings;
                self.operation = Some(kind);
                self.summary = Summary {
                    plan: prompt.plan,
                    warnings: prompt.warnings,
                    details: prompt.details,
                };
                self.work(ctx, kind.progress(), move || {
                    let mut entries = Vec::with_capacity(targets.len());
                    for (index, target) in targets.into_iter().enumerate() {
                        let payload = if matches!(action, ProxyAction::Uninstall | ProxyAction::Remove) {
                            None
                        } else {
                            let path = match &source {
                                Source::Release(version) => {
                                    release::load_version(&target, &version.packages[index])?
                                }
                                Source::Bundled => release::bundled_payload(&target)?,
                                Source::Repair => [target.clone(), proxy::saved_proxy(&target)]
                                    .into_iter()
                                    .find(|candidate| proxy::installed(candidate).is_some())
                                    .map_or_else(|| release::bundled_payload(&target), Ok)?,
                            };
                            Some(path)
                        };
                        entries.push((target, payload));
                    }
                    AdminOperation {
                        keep_settings,
                        kind,
                        hide,
                        confirmed,
                        entries,
                    }
                    .run(true)
                });
            }
            Confirm::Administrator(operation) => {
                let kind = operation.kind;
                self.operation = Some(kind);
                let waiting = format!("{} · {}", kind.title(), t("Waiting for Windows administrator approval…"));
                self.work(ctx, &waiting, move || {
                    match crate::elevation::handoff(kind.key(), operation.confirmed, prompt.keep_settings == Some(false), &operation.entries, operation.hide.as_deref()) {
                        Ok(()) => Ok(Job::AdminAccepted),
                        Err(error) if error.raw_os_error() == Some(1223) => Ok(Job::Message(
                            format!("{} · {}", kind.title(), t("Administrator request cancelled.")),
                        )),
                        Err(error) => Err(error),
                    }
                });
            }
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, colors: &Palette) {
        ui.heading(t("Applications"));
        if self.results.as_ref().is_some_and(|r| r.invalid_hidden) {
            ui.label(RichText::new(t(crate::INVALID_HIDDEN)).strong().color(colors.accent));
        }
        ui.add_space(12.0);
        egui::Panel::bottom("application-actions")
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(colors.panel).inner_margin(egui::Margin::symmetric(0, 6)))
            .show(ui, |ui| self.sidebar_actions(ui));
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        egui::ScrollArea::vertical()
            .id_salt("application-list")
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show(ui, |ui| self.application_list(ui, colors));
    }

    fn application_list(&mut self, ui: &mut egui::Ui, colors: &Palette) {
        if let Some(results) = &self.results {
            let mut groups = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
            for app in results.applications() {
                let index = match results.shared_for_installation(app) {
                    None => 0,
                    Some(crate::SharedSdk::XRite) => 1,
                    Some(crate::SharedSdk::Efi) => 2,
                    Some(crate::SharedSdk::EfiLegacy) => 3,
                };
                groups[index].push(app);
            }
            let mut selected = None;
            let group_titles = [None, Some("Shared X-Rite SDK"), Some("Shared EFI SDK"), Some("EFI ES-1000 SDK")];
            for (title, applications) in group_titles.into_iter().zip(groups) {
                if applications.is_empty() {
                    continue;
                }
                if let Some(title) = title {
                    if !Self::application_group_header(ui, colors, title, applications.len()) {
                        continue;
                    }
                }
                for app in applications {
                    if self.application_row(ui, colors, app, results.display_name(app)) {
                        selected = Some(app.candidate.executable.clone());
                    }
                }
            }
            if let Some(path) = selected {
                self.selected = Some(path);
                self.selected_launch = None;
                self.selected_library = None;
                self.show_missing = false;
            }
            let missing = results.missing.len() + results.unavailable_manual_entries.len();
            if missing > 0
                && ui
                    .link(format!("{} ({missing})", t("Needs attention")))
                    .clicked()
            {
                self.show_missing = true;
            }
        }
    }

    fn application_group_header(
        ui: &mut egui::Ui,
        colors: &Palette,
        title: &str,
        application_count: usize,
    ) -> bool {
        let id = ui.make_persistent_id(title);
        let mut group = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(), id, true,
        );
        let collapsible = application_count > 2;
        if !collapsible {
            group.set_open(true);
        }
        ui.add_space(8.0);
        colors.frame(colors.card).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(t(title)).strong());
                if collapsible {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let action = if group.is_open() {
                            t("Collapse group")
                        } else {
                            t("Expand group")
                        };
                        let response = group.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, action)
                        });
                        response.on_hover_text(action);
                    });
                }
            });
            ui.label(RichText::new(t("These applications use the same SDK library.")).color(colors.muted));
        });
        group.store(ui.ctx());
        if group.is_open() {
            ui.add_space(4.0);
        }
        group.is_open()
    }

    fn application_row(
        &self,
        ui: &mut egui::Ui,
        colors: &Palette,
        app: &Installation,
        name: String,
    ) -> bool {
        let path = &app.candidate.executable;
        let selected = self.selected.as_ref() == Some(path) && !self.show_missing;
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 60.0),
            egui::Sense::click(),
        );
        if selected || response.hovered() {
            ui.painter().rect_filled(
                rect,
                7,
                if selected {
                    colors.selected
                } else {
                    colors.card
                },
            );
        }
        if selected {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(
                    rect.min + egui::vec2(0.0, 8.0),
                    egui::vec2(3.0, 44.0),
                ),
                1,
                colors.accent,
            );
        }
        let preferred = if selected { self.target() } else { proxy::selected_target(&app.libraries) };
        let targets = Self::application_targets(app, preferred.as_deref());
        let (installed, repair) = proxy::installation_state(&targets);
        let (status, color) = if repair {
            (t("Proxy needs repair"), colors.accent)
        } else if !installed.is_empty() {
            if self.proxy_update_available(app, preferred.as_deref()) {
                (t("Proxy update available"), colors.accent)
            } else {
                (t("Proxy installed"), colors.positive)
            }
        } else {
            (t("No proxy"), colors.muted)
        };
        let status = format!("{} · {status}", app.architecture);
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                true,
                selected,
                format!("{name}, {status}"),
            )
        });
        let painter = ui.painter().with_clip_rect(rect.shrink(5.0));
        draw_icon(
            &painter,
            egui::Rect::from_center_size(
                egui::pos2(rect.left() + 26.0, rect.center().y),
                egui::Vec2::splat(30.0),
            ),
            self.icons.get(path),
            colors,
        );
        painter.text(
            rect.min + egui::vec2(50.0, 12.0),
            egui::Align2::LEFT_TOP,
            name,
            egui::FontId::proportional(14.0),
            colors.text,
        );
        painter.text(
            rect.min + egui::vec2(50.0, 32.0),
            egui::Align2::LEFT_TOP,
            status,
            egui::FontId::proportional(12.0),
            color,
        );
        ui.add_space(5.0);
        response.clicked()
    }

    fn sidebar_actions(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.add_enabled_ui(self.pending.is_none(), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.spacing_mut().button_padding.x = 3.0;
                let width = (ui.available_width() - 2.0 * ui.spacing().item_spacing.x).floor();
                if ui
                    .add_sized([width * 0.23, 30.0], egui::Button::new(t("Rescan")))
                    .clicked()
                {
                    self.refresh(&ctx);
                }
                egui::Popup::menu(
                    &ui.add_sized([width * 0.37, 30.0], egui::Button::new(t("Add manually…"))),
                )
                .show(|ui| {
                    if ui.button(t("Installation folder…")).clicked() {
                        ui.close();
                        self.add_application(&ctx, true);
                    }
                    if ui.button(t("Executable…")).clicked() {
                        ui.close();
                        self.add_application(&ctx, false);
                    }
                });
                let can_remove = !self.show_missing && self.results.as_ref().is_some_and(|r| !r.invalid_hidden) && self.active().is_some_and(|app| app.shared.is_none());
                let remove = egui::Button::new(t("Remove from list…"))
                    .min_size(egui::vec2(width * 0.40, 30.0));
                if ui.add_enabled(can_remove, remove).clicked() {
                    self.select_proxy(self.targets(), ProxyAction::Remove, Source::Bundled);
                }
            });
        });
    }

    fn details(&mut self, ui: &mut egui::Ui, colors: &Palette) {
        if self.show_missing {
            if let Some(results) = &self.results {
                ui.heading(t("Needs attention"));
                for path in &results.missing {
                    ui.label(t("No matching library"));
                    path_label(ui, path, colors);
                    ui.add_space(8.0);
                }
                for reason in &results.unavailable_manual_entries {
                    ui.label(reason);
                }
            }
            return;
        }
        let Some(app) = self.active() else {
            ui.heading(if self.pending.is_some() {
                t("Scanning applications…")
            } else {
                t("No applications found")
            });
            if self.pending.is_none() {
                ui.label(t(
                    "Choose Add manually to select an executable and a library.",
                ));
            }
            return;
        };
        let path = app.candidate.executable.clone();
        let title = self
            .results
            .as_ref()
            .map_or_else(|| app.name.clone(), |results| results.display_name(app));
        let architecture = app.architecture;
        let uses_shared_library = self.results.as_ref()
            .and_then(|results| results.shared_for_installation(app))
            .is_some();
        let uses_xrite_detection = app.uses_xrite_detection();
        let launches = app.launches.clone();
        if self.version_app.as_ref() != Some(&path) {
            self.version_app = Some(path.clone());
            self.version_selection = None;
            self.updating = false;
        }
        let launch_path = self
            .selected_launch
            .as_ref()
            .filter(|path| launches.contains(path))
            .cloned()
            .unwrap_or_else(|| launches.first().unwrap_or(&path).clone());
        let mut launch = false;
        colors.frame(colors.card).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                app_icon(ui, self.icons.get(&launch_path).or_else(|| self.icons.get(&path)), colors, 56.0);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.heading(RichText::new(title).size(27.0));
                    ui.label(
                        RichText::new(format!("Windows  ·  {architecture}")).color(colors.muted),
                    );
                });
            });
            ui.add_space(12.0);
            let launch_text = RichText::new(t("Launch")).strong().color(if self.dark {
                colors.background
            } else {
                Color32::WHITE
            });
            let button = egui::Button::new((egui::Atom::grow(), launch_text, egui::Atom::grow()))
                .fill(colors.accent)
                .min_size(egui::vec2(132.0, 36.0));
            ui.horizontal_wrapped(|ui| {
                launch = ui.add_enabled(self.pending.is_none(), button).clicked();
                ui.add_space(12.0);
                if launches.len() > 1 {
                    ui.scope(|ui| {
                        ui.spacing_mut().interact_size.y = 36.0;
                        ui.spacing_mut().button_padding = egui::vec2(10.0, 5.0);
                        let widgets = &mut ui.visuals_mut().widgets;
                        widgets.inactive.weak_bg_fill = colors.selected;
                        widgets.inactive.bg_stroke = egui::Stroke::new(1.0, colors.accent);
                        widgets.inactive.fg_stroke.color = colors.text;
                        egui::ComboBox::from_id_salt(("launch-module", &path))
                            .width(210.0)
                            .selected_text(RichText::new(module_name(&launch_path)).size(14.0).strong().color(colors.text))
                            .show_ui(ui, |ui| {
                                for module in &launches {
                                    let label = RichText::new(module_name(module)).size(14.0);
                                    if ui.selectable_label(module == &launch_path, label).clicked() {
                                        self.selected_launch = Some(module.clone());
                                    }
                                }
                            });
                    });
                    ui.add_space(12.0);
                }
                if uses_xrite_detection {
                    self.xrite_detection_button(ui);
                    ui.add_space(12.0);
                }
                self.proxy_status(ui, colors);
            });
            ui.add_space(8.0);
            let description = if uses_shared_library {
                t("Changes to a shared SDK affect all applications using it.")
            } else {
                t("Once the proxy is installed, you can launch the application normally without the Manager. If you have problems, use the Manager to verify the proxy installation and USB driver.")
            };
            ui.label(RichText::new(description).color(colors.muted));
        });
        if launch {
            self.probe_instruments();
            let result = if launch_path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            {
                windows_app::launch(&path, Some(&launch_path))
            } else {
                windows_app::launch(&launch_path, None)
            };
            if let Some(started) = self.report(result) {
                self.status = if started {
                    t("Application launched.")
                } else {
                    t("This installation is already running.")
                }
                .to_owned();
            }
        }
        ui.add_space(12.0);
        let target = self.target();
        let targets = self.targets();
        let Some(app) = self.active() else { return };
        let mut proxy_action = None;
        let mut select_sdk = false;
        let mut select_archive = false;
        let mut toggle_versions = false;
        let mut report = false;
        let mut open_folder = None;
        let mut version_selection = self.version_selection.clone();
        let versions = self.library.choices(self.catalog.as_ref(), &targets);
        colors.frame(colors.card).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.heading(t("Summary"));
            ui.add_space(8.0);
            ui.label(RichText::new(t("Executable")).color(colors.muted));
            path_label(ui, &path, colors);
            if ui.button(t("Open EXE folder")).clicked() {
                open_folder = Some(path.clone());
            }
            ui.add_space(8.0);
            ui.label(RichText::new(t("Measurement libraries")).color(colors.muted));
            if app.libraries.is_empty() {
                select_sdk = ui.add_enabled(self.pending.is_none(), egui::Button::new(t("Select SDK manually…"))).clicked();
            }
            if let Some(results) = &self.results {
                for shared in [crate::SharedSdk::Efi, crate::SharedSdk::EfiLegacy, crate::SharedSdk::XRite] {
                    if targets.iter().any(|target| results.shared_for_library(target) == Some(shared)) {
                        ui.label(t(shared.service_hint()));
                    }
                }
            }
            for library in &app.libraries {
                path_label(ui, library, colors);
                let version = proxy::file_version(library).unwrap_or_else(|| "—".to_owned());
                if let (Ok(arch), Ok(metadata)) =
                    (crate::pe_architecture(library, true), library.metadata())
                {
                    ui.label(
                        RichText::new(format!("{version} · {arch} · {} bytes", metadata.len()))
                            .color(colors.muted),
                    );
                }
                if proxy::sdk_architecture(library).is_none() {
                    ui.label(RichText::new(t("No OpenUSBIO proxy for this SDK")).color(colors.muted));
                } else if proxy::installed(library).is_some()
                    && proxy::runtime_missing(library)
                {
                    ui.colored_label(colors.accent, t("libusbK runtime missing or invalid (required for libusb-win32). Download missing libraries in Configuration, then Reinstall."));
                }
            }
            if let Some(target) = target.as_deref() {
                if ui.button(t("Open DLL folder")).clicked() {
                    open_folder = Some(target.to_owned());
                }
            }
            ui.add_space(8.0);
            let existing = targets.iter().any(|path| proxy::has_proxy_files(path) || proxy::installed(path).is_some());
            ui.spacing_mut().interact_size.y = 34.0;
            ui.add_enabled_ui(!targets.is_empty() && self.pending.is_none(), |ui| {
                if existing {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(t("Reinstall…")).clicked() {
                            proxy_action = Some((ProxyAction::Install, Source::Repair));
                        }
                        if ui.button(t("Update proxy…")).clicked() {
                            toggle_versions = true;
                        }
                        if ui.button(t("Uninstall…")).clicked() {
                            proxy_action = Some((ProxyAction::Uninstall, Source::Bundled));
                        }
                        report = ui.button(t("Report compatibility")).clicked();
                    });
                }
                if !existing || self.updating {
                    let default = versions.iter().find(|version| !version.prerelease).filter(|version| {
                        self.bundled_version_for(&targets).is_none_or(|bundled| {
                            release::version_key(&version.tag) > release::version_key(bundled)
                        })
                    });
                    let selected = match &version_selection {
                        None => default,
                        Some(tag) => versions.iter().find(|version| version.id().eq_ignore_ascii_case(tag)),
                    };
                    let selected_tag = selected.map(|version| version.id());
                    let bundled_version = self.bundled_version_for(&targets);
                    let bundled = bundled_version.map_or_else(
                        || t("Bundled proxy").to_owned(),
                        |version| format!("{version} · {} ({})", release::BUNDLED_CHANNEL, t("Bundled")),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_sized([105.0, 34.0], egui::Button::new(t("Install…"))).clicked() {
                            let source = selected.cloned().map_or(Source::Bundled, Source::Release);
                            let action = if self.updating { ProxyAction::Update } else { ProxyAction::Install };
                            proxy_action = Some((action, source));
                        }
                        egui::ComboBox::from_id_salt("proxy-version")
                            .width(295.0)
                            .selected_text(selected.map_or_else(|| bundled.clone(), |v| v.label(&versions, bundled_version)))
                            .show_ui(ui, |ui| {
                                for version in &versions {
                                    let label = version.label(&versions, bundled_version);
                                    if ui.selectable_label(selected_tag == Some(version.id()), label).on_hover_text(&version.name).clicked() {
                                        version_selection = Some(version.id().to_owned());
                                    }
                                }
                                if ui.selectable_label(selected_tag.is_none(), bundled).clicked() {
                                    version_selection = Some(String::new());
                                }
                            });
                        select_archive = ui.button(t("Import ZIP…")).clicked();
                    });
                    if self.catalog_pending.is_some() {
                        ui.label(t("Checking GitHub Releases…"));
                    } else if self.catalog.is_none() {
                        ui.label(RichText::new(t("GitHub Releases is unavailable. Use the bundled version or a downloaded ZIP.")).color(colors.muted));
                        ui.hyperlink_to(t("Open GitHub Releases"), release::RELEASES_PAGE);
                    }
                }
            });
        });
        if report {
            self.compatibility_report = Some(crate::report::Report::new(
                app,
                target.as_deref(),
                &self.instruments,
            ));
        }
        if select_sdk {
            let filter = crate::SDK_NAMES.join(";");
            let picked = pick_path(t("Select SDK manually…"), Some((t("OpenUSBIO SDK libraries"), &filter)), path.parent());
            if let Some(Some(dll)) = self.report(picked) {
                let review = self.review_sdk(path.clone(), dll);
                self.report(review);
            }
        }
        if let Some(path) = open_folder {
            self.report(windows_app::open_parent(&path));
        }
        self.version_selection = version_selection;
        if toggle_versions {
            self.updating = true;
            self.version_selection = None;
        }
        if select_archive {
            let picked = pick_file(
                t("Select the downloaded OpenUSBIO Windows ZIP"),
                t("ZIP archives (.zip)"),
                "*.zip",
            );
            if let Some(Some(archive)) = self.report(picked) {
                self.work(ui.ctx(), t("Importing proxy package…"), move || {
                    release::import_zip(&archive).map(Job::Imported)
                });
            }
        }
        if let Some((action, source)) = proxy_action {
            self.select_proxy(targets, action, source);
        }
    }

    fn configuration_panel(&mut self, ui: &mut egui::Ui, colors: &Palette) -> bool {
        colors.frame(colors.card).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let configuration = egui::CollapsingHeader::new(t("Configuration"))
                .id_salt("configuration")
                .default_open(false)
                .show(ui, |ui| self.configuration(ui, colors));
            configuration.fully_open() || configuration.fully_closed()
        }).inner
    }

    fn fit_window_to_content(&mut self, ctx: &egui::Context, content_height: f32, visible_height: f32) {
        let window_size = ctx.content_rect().size();
        let chrome = window_size.y - visible_height;
        let required = (content_height + chrome).ceil().max(MIN_WINDOW_HEIGHT);
        let (height_limit, maximized) = ctx.input(|input| {
            let viewport = input.viewport();
            let decorations = viewport.outer_rect.zip(viewport.inner_rect)
                .map_or(0.0, |(outer, inner)| (outer.height() - inner.height()).max(0.0));
            // Leave room for window decorations and the taskbar on smaller displays.
            let limit = viewport.monitor_size
                .filter(|monitor| monitor.y > 0.0)
                .map_or(f32::INFINITY, |monitor| monitor.y - decorations - 56.0);
            (limit, viewport.maximized == Some(true))
        });
        let minimum = required.min(height_limit).max(1.0);
        if self.minimum_window_height != Some(minimum) {
            self.minimum_window_height = Some(minimum);
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(MIN_WINDOW_WIDTH, minimum)));
            if !maximized && window_size.y + 1.0 < minimum {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(window_size.x, minimum)));
            }
        }
    }

    fn driver_setup_label(&self) -> &'static str {
        if self.advanced {
            t("Choose a compatible driver to install")
        } else {
            t("Install libusb driver")
        }
    }

    fn install_driver_button(&mut self, ui: &mut egui::Ui, colors: &Palette) {
        if ui
            .add(
                egui::Button::new(RichText::new(self.driver_setup_label()).strong())
                    .fill(colors.selected)
                    .min_size(egui::vec2(156.0, 40.0)),
            )
            .clicked()
        {
            if driver::Package::Zadig.cached() {
                self.driver_packages.insert(driver::Package::Zadig);
            } else {
                self.driver_packages.remove(&driver::Package::Zadig);
            }
            self.setup_acquire_zadig = false;
            self.setup_open = true;
        }
    }

    fn configuration(&mut self, ui: &mut egui::Ui, colors: &Palette) {
        ui.checkbox(&mut self.advanced, t("Advanced"));
        ui.horizontal_wrapped(|ui| {
            self.install_driver_button(ui, colors);
            if !self.driver_packages.contains(&driver::Package::LibusbK)
                && ui.add_enabled(
                    self.pending.is_none(),
                    egui::Button::new(RichText::new(t("Download missing libraries")).strong())
                        .fill(colors.selected)
                        .min_size(egui::vec2(156.0, 40.0)),
                ).clicked()
            {
                let ctx = ui.ctx().clone();
                self.work(&ctx, t("Preparing package and checking SHA-256…"), || {
                    driver::prepare(driver::Package::LibusbK, None).map(Job::Prepared)
                });
            }
        });
        ui.add_space(8.0);
        for package in driver::Package::ALL {
            package_status(
                ui,
                package,
                self.driver_packages.contains(&package),
                colors,
                self.dark,
            );
        }
    }

    fn xrite_detection_button(&mut self, ui: &mut egui::Ui) {
        let configured = self.xrite_guid_ok();
        if ui.add_enabled(
            self.pending.is_none() && !configured,
            egui::Button::new(t("Configure X-Rite device detection"))
                .min_size(egui::vec2(0.0, 36.0)),
        ).on_hover_text(t("Connect one instrument and close measurement apps first. Use this again after changing the USB driver or port."))
         .on_disabled_hover_text(t(if configured { "X-Rite device interface verified." } else { "Configuring X-Rite device detection…" }))
         .clicked() {
            self.work(ui.ctx(), t("Configuring X-Rite device detection… Approve the Windows prompt to continue."), || {
                let result = crate::elevation::configure_xrite_interface();
                let message = match result {
                    Ok(0) => t("X-Rite device interface verified."),
                    Ok(2) => return Err(io::Error::other(t("Connect exactly one i1 instrument."))),
                    Ok(3) => return Err(io::Error::other(t("Install libusb-win32 1.4.0.0 or WinUSB first."))),
                    Ok(4) => return Err(io::Error::other(t("Windows reports a device error. Check the USB driver."))),
                    Ok(5) => t("Reconnect the instrument to apply the interface change. Restart Windows if required."),
                    Ok(_) => return Err(io::Error::other(t("Could not configure the X-Rite device interface."))),
                    Err(error) if error.raw_os_error() == Some(1223) => t("X-Rite device configuration cancelled."),
                    Err(error) => return Err(error),
                };
                Ok(Job::Message(message.to_owned()))
            });
        }
    }

    fn setup_dialog(&mut self, ctx: &egui::Context) {
        let colors = Palette::new(self.dark);
        let available = self.driver_packages.contains(&driver::Package::Zadig);
        let acquiring = self.setup_acquire_zadig;
        let modal = manager_modal("environment-setup", self.dark).show(ctx, |ui| {
            dialog_width(ui, 690.0);
            if dialog_header(ui, if acquiring { t("Get Zadig") } else { self.driver_setup_label() }) {
                return ZadigAction::Cancel;
            }
            if acquiring {
                ui.label(t("Download the verified Zadig package or import a local copy. Zadig will open after verification."));
            } else {
                colors.frame(colors.card).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new("libusb-win32 1.4.0.0").color(colors.positive).size(18.0).strong());
                    ui.label(RichText::new(t("Recommended driver for i1pro and i1pro2")).strong());
                    ui.label(t("Works with ArgyllCMS and X-Rite SDK applications."));
                });
                if self.advanced {
                    ui.add_space(8.0);
                    colors.frame(colors.card).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(RichText::new(t("Microsoft WinUSB (alternative)")).color(colors.accent).size(16.0).strong());
                        ui.label(RichText::new(t("Compatible with i1pro2 only")).strong());
                        ui.label(t("Use with applications that access the X-Rite SDK through OpenUSBIO."));
                    });
                }
                ui.add_space(8.0);
                ui.label(if self.advanced {
                    t("Connect the instrument and close measurement apps. In Zadig, select the instrument and install the chosen driver. If the instrument is hidden, use Options > List All Devices.")
                } else {
                    t("Connect the instrument and close measurement apps. In Zadig, select the instrument and install libusb-win32 1.4.0.0. If the instrument is hidden, use Options > List All Devices.")
                });
            }
            dialog_footer(ui);
            ui.horizontal(|ui| {
                let cancel = ui.add(dialog_button(t("Cancel"), DialogTone::Cancel)).clicked();
                let import = !available
                    && ui.add_enabled(self.pending.is_none(), dialog_button(t("Import Zadig…"), DialogTone::Neutral)).clicked();
                let primary = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if acquiring { t("Download Zadig") } else { t("Open Zadig to install/replace driver") };
                    let width = if acquiring { 210.0 } else { 350.0 };
                    ui.add_enabled(self.pending.is_none(), dialog_button(label, DialogTone::Proceed)
                        .min_size(egui::vec2(width, 40.0))).clicked()
                }).inner;
                if cancel { ZadigAction::Cancel }
                else if import { ZadigAction::Import }
                else if primary && acquiring { ZadigAction::Download }
                else if primary { ZadigAction::Open }
                else { ZadigAction::None }
            }).inner
        });
        let action = if modal.should_close() { ZadigAction::Cancel } else { modal.inner };
        let source = match action {
            ZadigAction::None => return,
            ZadigAction::Cancel => {
                if acquiring {
                    self.setup_acquire_zadig = false;
                } else {
                    self.setup_open = false;
                }
                return;
            }
            ZadigAction::Open if !driver::Package::Zadig.cached() => {
                self.driver_packages.remove(&driver::Package::Zadig);
                self.setup_acquire_zadig = true;
                return;
            }
            ZadigAction::Import => {
                let picked = pick_file(t("Select a verified setup package"), t("Apps (.exe)"), "*.exe");
                let Some(Some(path)) = self.report(picked) else { return };
                Some(path)
            }
            ZadigAction::Download | ZadigAction::Open => None,
        };
        self.setup_open = false;
        self.setup_acquire_zadig = false;
        self.work(ctx, t("Preparing and opening Zadig…"), move || {
            let prepared = driver::prepare(driver::Package::Zadig, source.as_deref())?;
            driver::run_installer(prepared)?;
            Ok(Job::ZadigClosed)
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let colors = Palette::new(self.dark);
        if let Some(message) = self.error.clone() {
            let modal = manager_modal("manager-error", self.dark).show(ctx, |ui| {
                dialog_width(ui, 570.0);
                let restart = t("Measurement service restart required");
                if dialog_header(ui, if self.status == restart { restart } else { t("Operation failed") }) {
                    return true;
                }
                egui::ScrollArea::vertical().max_height(ui.ctx().content_rect().height() * 0.55).show(ui, |ui| {
                    colors.frame(colors.panel).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        dialog_text(ui, t(&message), colors.text);
                    });
                });
                if let Some(url) = message.lines().find(|line| line.starts_with("https://")) {
                    ui.hyperlink_to(t("Download from the official source"), url);
                }
                dialog_footer(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(dialog_button(t("Close"), DialogTone::Neutral)).clicked()
                }).inner
            });
            if modal.inner || modal.should_close() {
                self.error = None;
            }
        } else if let Some(prompt) = &mut self.prompt {
            let modal = manager_modal("manager-confirm", self.dark).show(ctx, |ui| {
                dialog_width(ui, 620.0);
                if dialog_header(ui, prompt.title) {
                    return (false, true);
                }
                let kind = match &prompt.action {
                    Confirm::Proxy { action, source, targets, .. } =>
                        Some(Operation::from_selection(*action, source, targets.is_empty())),
                    Confirm::Administrator(op) => Some(op.kind),
                    Confirm::ManualSdk(..) => None,
                };
                let elevated = matches!(&prompt.action, Confirm::Administrator(_));
                let reserve = if prompt.keep_settings.is_some() { 340.0 } else { 246.0 };
                let height = (ui.ctx().content_rect().height() - reserve).clamp(135.0, 560.0);
                egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    let replaced = prompt.plan.iter().flat_map(|f| &f.libraries).any(|r| r.replaced);
                    let intro = match kind {
                        Some(Operation::Uninstall | Operation::Remove) =>
                            Some("The original SDK will be restored where the proxy is installed."),
                        Some(Operation::Reinstall) if replaced =>
                            Some("The application replaced part or all of the proxy with its SDK."),
                        Some(Operation::Reinstall) => Some("The Manager will reinstall the proxy and check its dependencies."),
                        Some(Operation::Update) => Some("Review the proxy versions before updating."),
                        Some(Operation::Install) => Some("The Manager will back up the SDK before installing the proxy."),
                        _ => None,
                    };
                    if let Some(text) = intro {
                        dialog_text(ui, t(text), colors.text);
                        ui.add_space(10.0);
                    }
                    if elevated {
                        ui.label(RichText::new(t("Administrator rights required")).size(16.0).strong().color(colors.accent));
                        dialog_text(ui, prompt.details.trim(), colors.text);
                        ui.add_space(10.0);
                    }
                    for (i, folder) in prompt.plan.iter().enumerate() {
                        if i > 0 { ui.add_space(12.0); }
                        show_folder(ui, folder, &colors);
                    }
                    if !prompt.paths.is_empty() {
                        ui.label(RichText::new(t("Target libraries")).size(16.0).strong());
                        for path in &prompt.paths {
                            dialog_text(ui, &path.display().to_string(), colors.text);
                        }
                    }
                    if !elevated && !prompt.details.is_empty() {
                        ui.add_space(10.0);
                        dialog_text(ui, &prompt.details, colors.text);
                    }
                    for (title, message) in &prompt.warnings {
                        ui.add_space(10.0);
                        dialog_warning(ui, title, message, self.dark);
                    }
                });
                if let Some(keep) = &mut prompt.keep_settings {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.checkbox(keep, RichText::new(t("Keep settings")).size(15.0).strong());
                    let warning = if self.dark { Color32::from_rgb(255, 195, 117) } else { Color32::from_rgb(137, 65, 12) };
                    if *keep {
                        dialog_text(ui, t("OpenUSBIO.ini will be preserved."), colors.muted);
                    } else {
                        dialog_text(ui, t("OpenUSBIO.ini will be deleted, including your changes."), warning);
                    }
                }
                if !elevated && !prompt.plan.is_empty() {
                    ui.add_space(8.0);
                    dialog_text(ui, t("Close all measurement applications. Administrator privileges may be required."), colors.muted);
                }
                dialog_footer(ui);
                ui.horizontal(|ui| {
                    let cancel = ui.add(dialog_button(t("Cancel"), DialogTone::Cancel)).clicked();
                    let (label, tone) = match &prompt.action {
                        Confirm::ManualSdk(..) => (t("Use this SDK"), DialogTone::Proceed),
                        Confirm::Administrator(op) => (t("Continue as administrator"), if matches!(op.kind, Operation::Uninstall | Operation::Remove) {
                            DialogTone::Destructive
                        } else { DialogTone::Proceed }),
                        Confirm::Proxy { action: ProxyAction::Remove, targets, .. } if targets.is_empty() =>
                            (t("Remove from list"), DialogTone::Destructive),
                        Confirm::Proxy { action: ProxyAction::Remove, .. } =>
                            (t("Uninstall and remove"), DialogTone::Destructive),
                        Confirm::Proxy { source: Source::Repair, .. } => (t("Reinstall"), DialogTone::Proceed),
                            Confirm::Proxy { action: ProxyAction::Uninstall, .. } =>
                            (t("Uninstall"), DialogTone::Destructive),
                        Confirm::Proxy { action: ProxyAction::Update, confirmed: true, .. } => (t("Update anyway"), DialogTone::Warning),
                            Confirm::Proxy { confirmed: true, .. } => (t("Install anyway"), DialogTone::Warning),
                        Confirm::Proxy { action: ProxyAction::Update, .. } => (t("Update"), DialogTone::Proceed),
                        _ => (t("Install"), DialogTone::Proceed),
                    };
                    let proceed = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(dialog_button(label, tone)).clicked()
                    }).inner;
                    (proceed, cancel)
                }).inner
            });
            if modal.inner.0 {
                if let Some(prompt) = self.prompt.take() {
                    self.execute(ctx, prompt);
                }
            } else if modal.inner.1 || modal.should_close() {
                if let Some(Prompt { action: Confirm::Administrator(op), .. }) = &self.prompt {
                    self.status = format!("{} · {}", op.kind.title(), t("Administrator request cancelled."));
                }
                self.prompt = None;
            }
        } else if let Some(report) = &mut self.compatibility_report {
            let modal = manager_modal("compatibility-report", self.dark).show(ctx, |ui| {
                dialog_width(ui, 720.0);
                if dialog_header(ui, t("Report compatibility")) {
                    return (false, true);
                }
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                    for (works, label, tone) in [(true, t("Works"), DialogTone::Proceed), (false, t("Report a problem"), DialogTone::Warning)] {
                        let selected = report.works == works;
                        let label = if selected { format!("●  {label}") } else { format!("○  {label}") };
                        let button = dialog_button(&label, if selected { tone } else { DialogTone::Neutral });
                        if ui.add_sized([width, 48.0], button).clicked() {
                            report.works = works;
                        }
                    }
                });
                ui.add_space(12.0);
                ui.label(RichText::new(t("Short result description")).size(16.0).strong());
                ui.add(egui::TextEdit::multiline(&mut report.description)
                    .desired_width(f32::INFINITY).desired_rows(12).char_limit(1000));
                ui.add_space(8.0);
                dialog_text(ui, t("The browser opens a draft for review. Avoid serial numbers, activation data, and private paths."), colors.muted);
                dialog_footer(ui);
                ui.horizontal(|ui| {
                    let close = ui.add(dialog_button(t("Cancel"), DialogTone::Cancel)).clicked();
                    let open = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(dialog_button(t("Open issue draft"), DialogTone::Proceed)).clicked()
                    }).inner;
                    (open, close)
                }).inner
            });
            if modal.inner.0 {
                ctx.open_url(egui::OpenUrl::new_tab(report.url()));
                self.compatibility_report = None;
            } else if modal.inner.1 || modal.should_close() {
                self.compatibility_report = None;
            }
        } else if self.setup_open {
            self.setup_dialog(ctx);
        }
    }
}

impl eframe::App for Manager {
    fn ui(&mut self, root: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        self.poll(ctx);
        if self
            .device_watch
            .as_ref()
            .is_some_and(instrument::Watch::changed)
            || std::time::Instant::now() >= self.next_device_check
        {
            self.probe_instruments();
        }
        ctx.request_repaint_after(
            self.next_device_check
                .saturating_duration_since(std::time::Instant::now()),
        );
        let colors = Palette::new(self.dark);
        egui::Panel::top("toolbar")
            .frame(egui::Frame::new().fill(colors.panel).inner_margin(14))
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} {}", crate::PRODUCT_NAME, display_version()))
                            .size(21.0)
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().interact_size.y = 34.0;
                        if ui
                            .add_sized(
                                [105.0, 34.0],
                                egui::Button::new(if self.dark {
                                    t("Light theme")
                                } else {
                                    t("Dark theme")
                                }),
                            )
                            .clicked()
                        {
                            self.change_theme(ctx);
                        }
                        egui::ComboBox::from_id_salt("language")
                            .width(90.0)
                            .selected_text(if i18n::is_polish() {
                                "Polski"
                            } else {
                                "English"
                            })
                            .show_ui(ui, |ui| {
                                for (polish, label) in [(false, "English"), (true, "Polski")] {
                                    if ui
                                        .horizontal(|ui| {
                                            language_flag(ui, polish);
                                            ui.selectable_label(i18n::is_polish() == polish, label)
                                                .clicked()
                                        })
                                        .inner
                                    {
                                        self.report(i18n::set_polish(polish));
                                    }
                                }
                            })
                            .response
                            .on_hover_text(t("Language"));
                        language_flag(ui, i18n::is_polish());
                        self.instrument_indicator(ui, &colors);
                        self.driver_indicator(ui, &colors);
                    });
                });
            });
        let support_fill = if self.dark {
            Color32::from_rgb(0x26, 0x3b, 0x31)
        } else {
            Color32::from_rgb(0xdc, 0xe8, 0xdf)
        };
        egui::Panel::bottom("support")
            .frame(egui::Frame::new().fill(support_fill).inner_margin(8))
            .show(root, |ui| {
                ui.vertical_centered(|ui| {
                    ui.hyperlink_to(
                        RichText::new(t("If you like my work, consider supporting the project."))
                            .size(15.0)
                            .strong(),
                        "https://github.com/klami85/OpenUSBIO#support-the-project",
                    );
                });
            });
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(colors.panel).inner_margin(10))
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    if self.pending.is_some() {
                        ui.spinner();
                    }
                    ui.label(RichText::new(&self.status).color(colors.muted));
                });
            });
        egui::Panel::right("apps")
            .resizable(false)
            .exact_size(374.0)
            .frame(egui::Frame::new().fill(colors.panel).inner_margin(16))
            .show(root, |ui| {
                self.sidebar(ui, &colors);
            });
        let content = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(colors.background).inner_margin(18))
            .show(root, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("application-details")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.details(ui, &colors);
                        ui.add_space(12.0);
                        self.configuration_panel(ui, &colors)
                    })
            }).inner;
        if content.inner {
            self.fit_window_to_content(ctx, content.content_size.y, content.inner_rect.height());
        }
        self.dialogs(ctx);
    }
}

fn display_version() -> &'static str {
    concat!(env!("CARGO_PKG_VERSION"), " Beta")
}

fn package_status(
    ui: &mut egui::Ui,
    package: driver::Package,
    detected: bool,
    colors: &Palette,
    dark: bool,
) {
    let name = match package {
        driver::Package::Zadig => "Zadig",
        driver::Package::LibusbK => "libusbK",
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(name).strong());
        if detected {
            ui.colored_label(
                colors.positive,
                format!("{} · {}", t("Detected"), package.version()),
            );
        } else {
            ui.colored_label(error_color(dark), t("Missing"));
        }
    });
}

fn error_color(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(255, 143, 143)
    } else {
        Color32::from_rgb(162, 34, 34)
    }
}

fn language_flag(ui: &mut egui::Ui, polish: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 12.0), egui::Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    let red = Color32::from_rgb(204, 22, 56);
    if polish {
        painter.rect_filled(rect, 0, Color32::WHITE);
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(rect.left(), rect.center().y), rect.max),
            0,
            red,
        );
    } else {
        painter.rect_filled(rect, 0, Color32::from_rgb(1, 33, 105));
        for diagonal in [
            [rect.left_top(), rect.right_bottom()],
            [rect.left_bottom(), rect.right_top()],
        ] {
            painter.line_segment(diagonal, egui::Stroke::new(2.6_f32, Color32::WHITE));
            painter.line_segment(diagonal, egui::Stroke::new(0.9_f32, red));
        }
        for cross in [
            [
                egui::pos2(rect.center().x, rect.top()),
                egui::pos2(rect.center().x, rect.bottom()),
            ],
            [
                egui::pos2(rect.left(), rect.center().y),
                egui::pos2(rect.right(), rect.center().y),
            ],
        ] {
            painter.line_segment(cross, egui::Stroke::new(4.0_f32, Color32::WHITE));
            painter.line_segment(cross, egui::Stroke::new(2.1_f32, red));
        }
    }
}

fn app_icon(ui: &mut egui::Ui, texture: Option<&egui::TextureHandle>, colors: &Palette, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    draw_icon(ui.painter(), rect, texture, colors);
}

fn draw_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    texture: Option<&egui::TextureHandle>,
    colors: &Palette,
) {
    painter.rect_filled(rect, 7, colors.background);
    if let Some(texture) = texture {
        painter.image(
            texture.id(),
            rect.shrink(4.0),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "EXE",
            egui::FontId::proportional(10.0),
            colors.muted,
        );
    }
}

fn path_label(ui: &mut egui::Ui, path: &Path, colors: &Palette) {
    ui.add(
        egui::Label::new(
            RichText::new(path.display().to_string())
                .size(13.5)
                .color(colors.text),
        )
        .wrap(),
    )
    .on_hover_text(path.display().to_string());
}

fn apply_theme(ctx: &egui::Context, dark: bool) {
    let colors = Palette::new(dark);
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.override_text_color = Some(colors.text);
    visuals.panel_fill = colors.panel;
    visuals.window_fill = colors.card;
    visuals.window_stroke = egui::Stroke::new(1.0_f32, colors.border);
    visuals.hyperlink_color = colors.accent;
    visuals.selection.bg_fill = colors.selected;
    visuals.widgets.inactive.weak_bg_fill = colors.card.lerp_to_gamma(colors.border, 0.5);
    visuals.widgets.inactive.bg_fill = visuals.widgets.inactive.weak_bg_fill;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, colors.border);
    visuals.widgets.hovered.weak_bg_fill = colors.selected;
    ctx.set_visuals(visuals);
    ctx.global_style_mut(|style| style.spacing.button_padding = egui::vec2(9.0, 5.0));
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if dark {
        egui::SystemTheme::Dark
    } else {
        egui::SystemTheme::Light
    }));
}

fn pick_file(title: &str, label: &str, pattern: &str) -> Result<Option<PathBuf>, nwg::NwgError> {
    pick_path(title, Some((label, pattern)), None)
}

fn pick_path(
    title: &str,
    filter: Option<(&str, &str)>,
    directory: Option<&Path>,
) -> Result<Option<PathBuf>, nwg::NwgError> {
    let mut dialog = nwg::FileDialog::default();
    let mut builder = nwg::FileDialog::builder().title(title);
    builder = if let Some((label, pattern)) = filter {
        builder
            .action(nwg::FileDialogAction::Open)
            .filters(format!("{label}({pattern})"))
    } else {
        builder.action(nwg::FileDialogAction::OpenDirectory)
    };
    if let Some(directory) = directory {
        builder = builder.default_folder(directory.to_string_lossy().as_ref());
    }
    builder.build(&mut dialog)?;
    let owner = unsafe { winapi::um::winuser::GetActiveWindow() };
    if dialog.run((!owner.is_null()).then_some(nwg::ControlHandle::Hwnd(owner))) {
        dialog
            .get_selected_item()
            .map(|path| Some(PathBuf::from(path)))
    } else {
        Ok(None)
    }
}

fn module_name(path: &Path) -> &str {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Executable");
    match name.to_ascii_lowercase().as_str() {
        "postershop.exe" | "ripqueue.exe" => "RIP-Queue",
        "mediamanager.exe" => "Media Manager",
        "preflightlauncher.exe" => "Job Editor",
        _ => name,
    }
}

// Let the Windows font mapper (also under Wine) substitute a local TrueType face.
fn system_fonts() -> io::Result<egui::FontDefinitions> {
    use std::ptr::null_mut;
    use winapi::um::wingdi::*;
    let family: Vec<u16> = "Segoe UI".encode_utf16().chain([0]).collect();
    let mut bytes = Vec::new();
    // The memory DC and selected font are private to this call.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() { return Err(io::Error::last_os_error()); }
        let font = CreateFontW(-16, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET,
            OUT_TT_ONLY_PRECIS, 0, 0, 0, family.as_ptr());
        if !font.is_null() {
            let previous = SelectObject(dc, font.cast());
            if !previous.is_null() {
                let length = GetFontData(dc, 0, 0, null_mut(), 0);
                if (1..=64 * 1024 * 1024).contains(&length) {
                    bytes.resize(length as usize, 0);
                    if GetFontData(dc, 0, 0, bytes.as_mut_ptr().cast(), length) != length {
                        bytes.clear();
                    }
                }
                SelectObject(dc, previous);
            }
            DeleteObject(font.cast());
        }
        DeleteDC(dc);
    }
    if bytes.is_empty() {
        return Err(io::Error::other(t("Could not load a system TrueType font.")));
    }
    let mut fonts = egui::FontDefinitions::empty();
    fonts.font_data.insert("System UI".into(), egui::FontData::from_owned(bytes).into());
    for faces in fonts.families.values_mut() {
        faces.push("System UI".into());
    }
    Ok(fonts)
}

pub fn run() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if matches!(args.as_slice(), [flag] if flag == "--configure-xrite-interface") {
        std::process::exit(driver::configure_xrite_interface().unwrap_or(1));
    }
    i18n::initialize();
    let elevated = if args
        .first()
        .is_some_and(|flag| flag == "--elevated-operation")
    {
        let invalid = || {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid administrator handoff.",
            )
        };
        let [_, key, consent, settings, acknowledgement, hidden_exe, files @ ..] = args.as_slice() else {
            return Err(invalid());
        };
        let acknowledgement = PathBuf::from(acknowledgement);
        if !acknowledgement.is_absolute()
            || !acknowledgement
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("ack"))
            || !matches!(consent.to_str(), Some("verified" | "sdk-confirmed"))
            || files.is_empty()
            || files.len() % 2 != 0
        {
            return Err(invalid());
        }
        let entries = files
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let target = PathBuf::from(&pair[0]);
                let payload = (!pair[1].is_empty()).then(|| PathBuf::from(&pair[1]));
                if !target.is_absolute()
                    || proxy::sdk_architecture(&target).is_none()
                    || payload.as_ref().is_some_and(|path| !path.is_absolute())
                {
                    return Err(invalid());
                }
                Ok((target, payload))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let hide = (!hidden_exe.is_empty()).then(|| PathBuf::from(hidden_exe));
        if let Some(exe) = &hide {
            if !exe.is_absolute() || !exe.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                || entries.iter().any(|(_, payload)| payload.is_some())
                || acknowledgement.parent() != Some(manager_data()?.join("handoff").as_path())
            {
                return Err(invalid());
            }
        }
        let kind = Operation::elevated(key.to_str().ok_or_else(invalid)?, hide.is_some(), &entries)
            .ok_or_else(invalid)?;
        let keep_settings = match settings.to_str() {
            Some("keep") => Some(true),
            Some("reset") if matches!(kind, Operation::Reinstall | Operation::Uninstall | Operation::Remove) => Some(false),
            _ => return Err(invalid()),
        };
        Some((
            acknowledgement,
            AdminOperation {
                keep_settings,
                kind,
                hide,
                confirmed: consent == "sdk-confirmed",
                entries,
            },
        ))
    } else {
        None
    };
    nwg::init().map_err(|error| io::Error::other(error.to_string()))?;
    let fonts = system_fonts()?;
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1120.0, INITIAL_WINDOW_HEIGHT])
        .with_min_inner_size([MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT])
        .with_clamp_size_to_monitor_size(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/manager.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        crate::PRODUCT_NAME,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_fonts(fonts);
            Ok(Box::new(Manager::new(&cc.egui_ctx, elevated)))
        }),
    )
    .map_err(|error| io::Error::other(error.to_string()))
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn system_face_covers_dialog_symbols_and_polish() {
        let ctx = egui::Context::default();
        ctx.set_fonts(system_fonts().unwrap());
        let _ = ctx.run_ui(Default::default(), |ui| {
            // egui 0.35 has_glyph compares faces, which cannot distinguish a single face from itself.
            ui.fonts_mut(|f| {
                let mut face = f.fonts.font(&egui::FontFamily::Proportional);
                let chars = face.characters();
                for ch in "×…→·—●○ĄĆĘŁŃÓŚŹŻąćęłńóśźż".chars() {
                    assert!(chars.contains_key(&ch), "Missing glyph: {ch}");
                }
            });
        });
    }

    #[test]
    fn paired_sdk_rows_fit_the_dialog_in_both_themes() {
        let ctx = egui::Context::default();
        ctx.set_fonts(system_fonts().unwrap());
        let plan = FolderPlan {
            directory: PathBuf::from(r"C:\Program Files\BabelColor\CT&A_V6"),
            libraries: vec![
                LibraryChange {
                    name: "EyeOne64.dll · Legacy".into(),
                    action: change_label(Some("0.7.0"), "0.7.0", None),
                    backup: Some(("Keep backup", "OpenUSBIO_legacy_original64.dll".into())),
                    replaced: false,
                },
                LibraryChange {
                    name: "i1Pro64.dll · XRGA".into(),
                    action: change_label(None, "0.7.0", None),
                    backup: Some(("Back up SDK as", "OpenUSBIO_original64.dll".into())),
                    replaced: true,
                },
            ],
            extra: vec![("Remove dependency", "libusbK-x64.dll".into())],
        };
        for dark in [true, false] {
            apply_theme(&ctx, dark);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1020.0, 690.0))),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                ui.scope(|ui| {
                    dialog_width(ui, 620.0);
                    show_folder(ui, &plan, &Palette::new(dark));
                    assert!(ui.min_rect().width() <= 621.0);
                    assert!(ui.min_rect().height() <= 350.0);
                });
            });
        }
    }

    #[test]
    fn version_changes_are_only_shown_for_distinct_versions() {
        assert!(!change_label(Some("0.7.0"), "0.7.0.0", None).contains('→'));
        assert!(change_label(Some("0.7.0"), "0.7.1", None).contains("0.7.0 → 0.7.1"));
    }

    #[test]
    fn manager_theme_controls_visuals_independently_of_windows_theme() {
        let ctx = egui::Context::default();
        ctx.set_fonts(system_fonts().unwrap());
        for dark in [true, false, true] {
            apply_theme(&ctx, dark);
            let palette = Palette::new(dark);
            for system_theme in [Some(egui::Theme::Light), Some(egui::Theme::Dark), None] {
                let input = egui::RawInput { system_theme, ..Default::default() };
                let _ = ctx.run_ui(input, |ui| {
                    let style = ui.style();
                    assert_eq!(style.visuals.dark_mode, dark);
                    assert_eq!(style.visuals.text_color(), palette.text);
                    assert_eq!(style.visuals.panel_fill, palette.panel);
                    assert_eq!(style.visuals.window_fill, palette.card);
                });
            }
        }
    }
}

#[cfg(test)]
mod proxy_recovery_tests {
    use super::*;
    use std::fs::{self, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn elevation_preserves_intent_and_rejects_mismatched_payloads() {
        use Operation::*;
        for op in [Install, Update, Reinstall, Uninstall, Remove] {
            let payload = matches!(op, Install | Update | Reinstall).then(|| PathBuf::from("proxy.dll"));
            let entries = [(PathBuf::from("i1Pro.dll"), payload)];
            assert_eq!(Operation::elevated(op.key(), op == Remove, &entries), Some(op));
            assert_eq!(Operation::elevated(op.key(), op != Remove, &entries), None);
        }
        let restore = [(PathBuf::from("EyeOne.dll"), None)];
        assert_eq!(Operation::elevated(Install.key(), false, &restore), None);
        assert_eq!(Operation::elevated(Hide.key(), true, &restore), None);
    }

    #[test]
    fn settings_choice_only_for_existing_ini_and_repair_or_removal() -> io::Result<()> {
        use Operation::*;
        let folder = std::env::temp_dir().join(format!("openusbio-choice-{}", std::process::id()));
        fs::create_dir(&folder)?;
        let targets = [folder.join("EyeOne.dll"), folder.join("i1Pro.dll")];
        assert_eq!(settings_choice(Reinstall, &targets), None);
        let ini = folder.join(proxy::SETTINGS_FILE);
        fs::write(&ini, b"; sample")?;
        for op in [Install, Update, Hide] {
            assert_eq!(settings_choice(op, &targets), None);
        }
        for op in [Reinstall, Uninstall, Remove] {
            assert_eq!(settings_choice(op, &targets), Some(false));
        }
        fs::remove_file(ini)?;
        fs::remove_dir(folder)
    }

    #[test]
    fn locked_library_still_returns_application_scan_after_elevated_failure() -> io::Result<()> {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?;
        let folder = std::env::temp_dir().join(format!(
            "openusbio-locked-library-{}-{}",
            std::process::id(),
            timestamp.as_nanos()
        ));
        fs::create_dir(&folder)?;
        let target = folder.join("i1Pro.dll");
        fs::write(&target, b"original file")?;
        let locked = OpenOptions::new().read(true).share_mode(0).open(&target)?;
        for payload in [Some(folder.join("proxy.dll")), None] {
            let operation = AdminOperation {
                keep_settings: None,
                kind: if payload.is_some() { Operation::Update } else { Operation::Uninstall },
                hide: None,
                confirmed: false,
                entries: vec![(target.clone(), payload)],
            };
            let scan_marker = folder.join("CT&A.exe");
            let completed = operation.run_with_scan(false, || {
                Ok(ScanResults {
                    invalid_hidden: false,
                    installations: Vec::new(),
                    missing: vec![scan_marker.clone()],
                    unavailable_manual_entries: Vec::new(),
                })
            })?;
            let Job::Scan {
                results,
                proxy_error: Some(error),
            } = completed
            else {
                panic!("Failed proxy operation did not return an application scan.");
            };
            assert_eq!(error.raw_os_error(), Some(32));
            assert_eq!(results.missing, [scan_marker]);
        }
        drop(locked);
        assert_eq!(fs::read(&target)?, b"original file");
        fs::remove_file(target)?;
        fs::remove_dir(folder)?;
        Ok(())
    }
}
