use eframe::egui::{self, Color32, RichText, TextureHandle};
use reqwest::Client;
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender};

use crate::auth::{
    poll_device_code_and_login, refresh_microsoft_account, start_device_code, DeviceCodeResponse,
    MicrosoftAccount,
};
use crate::engines::{detect as detect_engine, install_oneclient, launch as launch_engine, GameEngine};
use crate::config::{
    data_dir, instance_dir, list_installed_mods, load_config, remove_mod, save_config,
    theme_css_path, toggle_mod, unique_instance_id, Instance, LauncherConfig, ModLoader,
};
use crate::logo::logo_color_image;
use crate::minecraft::{
    fetch_version_manifest, find_java, prepare_and_launch, LaunchAuth, ManifestVersion,
};
use crate::modrinth::{
    build_client, install_mod, install_modpack, search_projects, FeedSort, ProjectKind, SearchHit,
};
use crate::themes::{load_css_file, ThemeKind, SAMPLE_THEME_CSS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Play,
    Modrinth,
    Clients,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewInstanceMode {
    Loader,
    Modpack,
}

enum WorkerEvent {
    VersionsLoaded(Vec<ManifestVersion>),
    FeedResults {
        for_new_instance: bool,
        hits: Vec<SearchHit>,
    },
    InstanceCreated(Instance),
    OneClientDownloaded { path: String, executable: bool },
    ModInstalled(Vec<String>),
    LaunchFinished(String),
    DeviceCodeReady(DeviceCodeResponse),
    MicrosoftSignedIn(MicrosoftAccount),
    Progress(f32, String),
    Log(String),
    Error(String),
    Idle,
}

enum WorkerCmd {
    LoadVersions,
    Search {
        query: String,
        kind: ProjectKind,
        sort: FeedSort,
        mc_version: Option<String>,
        loader: Option<ModLoader>,
        for_new_instance: bool,
    },
    Launch {
        instance: Instance,
        auth: LaunchAuth,
        ms_refresh: Option<(String, String)>,
        ram_mb: u32,
        jvm_args: String,
        java_path: String,
    },
    InstallMod {
        project_id: String,
        instance: Instance,
    },
    InstallModpack {
        project_id: String,
        custom_name: Option<String>,
        existing_instances: Vec<Instance>,
    },
    InstallOneClient,
    StartMicrosoftLogin {
        client_id: String,
    },
}

pub struct LauncherApp {
    config: LauncherConfig,
    tab: Tab,
    busy: bool,
    progress: f32,
    status_text: String,
    logs: Vec<String>,
    show_logs: bool,
    show_settings: bool,
    show_account_panel: bool,

    // Theme, CSS & Logo
    applied_theme: ThemeKind,
    active_accent: Color32,
    custom_css_buf: String,
    logo_tex: Option<TextureHandle>,

    // Version list & Unified New Instance
    versions: Vec<ManifestVersion>,
    show_new_instance: bool,
    new_inst_mode: NewInstanceMode,
    new_inst_name: String,
    new_inst_mc_version: String,
    new_inst_loader: ModLoader,
    show_snapshots: bool,
    new_pack_query: String,
    new_pack_results: Vec<SearchHit>,

    // Modrinth state
    modrinth_kind: ProjectKind,
    feed_sort: FeedSort,
    search_query: String,
    filter_for_instance: bool,
    search_results: Vec<SearchHit>,

    // Account / Device code state
    pending_device_code: Option<DeviceCodeResponse>,

    // Multi-instance running state & cached mods
    running_instances: HashSet<String>,
    installed_mods: Vec<String>,
    java_detected: Option<String>,

    // Async bridge
    cmd_tx: Sender<WorkerCmd>,
    evt_rx: Receiver<WorkerEvent>,
}

impl LauncherApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let config = load_config();
        let custom_css_buf =
            load_css_file(&theme_css_path()).unwrap_or_else(|| SAMPLE_THEME_CSS.to_string());
        let active_accent = config.theme.apply(&cc.egui_ctx, Some(&custom_css_buf));
        let logo_tex = Some(cc.egui_ctx.load_texture(
            "crafty_logo",
            logo_color_image(active_accent),
            egui::TextureOptions::LINEAR,
        ));

        let java_detected = find_java(&config.java_path).map(|p| p.to_string_lossy().to_string());
        let installed_mods = config
            .selected_instance_id
            .as_deref()
            .map(list_installed_mods)
            .unwrap_or_default();

        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();
        let ctx = cc.egui_ctx.clone();

        std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().expect("Failed to create tokio runtime");
            let handle = rt.handle().clone();
            let client = rt.block_on(async { build_client().unwrap_or_else(|_| Client::new()) });

            while let Ok(cmd) = cmd_rx.recv() {
                let evt_tx = evt_tx.clone();
                let ctx = ctx.clone();
                let client = client.clone();

                let send = move |ev: WorkerEvent| {
                    let _ = evt_tx.send(ev);
                    ctx.request_repaint();
                };

                match cmd {
                    WorkerCmd::LoadVersions => {
                        handle.spawn(async move {
                            match fetch_version_manifest(&client).await {
                                Ok(manifest) => send(WorkerEvent::VersionsLoaded(manifest.versions)),
                                Err(e) => {
                                    send(WorkerEvent::Log(format!("Failed to load versions: {e}")))
                                }
                            }
                        });
                    }
                    WorkerCmd::Search {
                        query,
                        kind,
                        sort,
                        mc_version,
                        loader,
                        for_new_instance,
                    } => {
                        handle.spawn(async move {
                            match search_projects(
                                &client,
                                &query,
                                kind,
                                sort,
                                mc_version.as_deref(),
                                loader,
                            )
                            .await
                            {
                                Ok(hits) => send(WorkerEvent::FeedResults {
                                    for_new_instance,
                                    hits,
                                }),
                                Err(e) => send(WorkerEvent::Error(format!("Modrinth error: {e}"))),
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::Launch {
                        instance,
                        mut auth,
                        ms_refresh,
                        ram_mb,
                        jvm_args,
                        java_path,
                    } => {
                        handle.spawn(async move {
                            if let Some((cid, rtok)) = ms_refresh {
                                if !rtok.is_empty() {
                                    send(WorkerEvent::Progress(
                                        0.02,
                                        "Refreshing Microsoft session...".to_string(),
                                    ));
                                    match refresh_microsoft_account(&client, &cid, &rtok).await {
                                        Ok(acc) => {
                                            auth = LaunchAuth {
                                                username: acc.username.clone(),
                                                uuid: acc.uuid.clone(),
                                                access_token: acc.mc_access_token.clone(),
                                                user_type: "msa".to_string(),
                                            };
                                            send(WorkerEvent::MicrosoftSignedIn(acc));
                                        }
                                        Err(e) => {
                                            send(WorkerEvent::Log(format!(
                                                "Token refresh warning (trying cached token): {e}"
                                            )));
                                        }
                                    }
                                }
                            }

                            let inst_id = instance.id.clone();
                            let send_log = send.clone();
                            let send_prog = send.clone();
                            let res = prepare_and_launch(
                                &client,
                                &instance,
                                &auth,
                                ram_mb,
                                &jvm_args,
                                &java_path,
                                move |msg| send_log(WorkerEvent::Log(msg)),
                                move |p, s| send_prog(WorkerEvent::Progress(p, s)),
                            )
                            .await;
                            if let Err(e) = res {
                                send(WorkerEvent::Error(format!("Launch error: {e}")));
                            }
                            send(WorkerEvent::LaunchFinished(inst_id));
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::InstallMod {
                        project_id,
                        instance,
                    } => {
                        handle.spawn(async move {
                            let send_log = send.clone();
                            match install_mod(&client, &project_id, &instance, move |msg| {
                                send_log(WorkerEvent::Log(msg))
                            })
                            .await
                            {
                                Ok(files) => send(WorkerEvent::ModInstalled(files)),
                                Err(e) => {
                                    send(WorkerEvent::Error(format!("Mod install error: {e}")))
                                }
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::InstallModpack {
                        project_id,
                        custom_name,
                        existing_instances,
                    } => {
                        handle.spawn(async move {
                            let send_log = send.clone();
                            let send_prog = send.clone();
                            match install_modpack(
                                &client,
                                &project_id,
                                custom_name.as_deref(),
                                &existing_instances,
                                move |msg| send_log(WorkerEvent::Log(msg)),
                                move |p, s| send_prog(WorkerEvent::Progress(p, s)),
                            )
                            .await
                            {
                                Ok(inst) => send(WorkerEvent::InstanceCreated(inst)),
                                Err(e) => send(WorkerEvent::Error(format!("Modpack error: {e}"))),
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::InstallOneClient => {
                        handle.spawn(async move {
                            send(WorkerEvent::Progress(0.05, "Downloading the official OneClient release...".to_string()));
                            match install_oneclient(&client).await {
                                Ok(path) => {
                                    #[cfg(windows)]
                                    {
                                        if let Err(err) = open::that(&path) {
                                            send(WorkerEvent::Error(format!("OneClient setup downloaded, but could not be opened: {err}")));
                                        }
                                    }
                                    #[cfg(target_os = "linux")]
                                    send(WorkerEvent::OneClientDownloaded { path: path.to_string_lossy().to_string(), executable: true });
                                    #[cfg(windows)]
                                    send(WorkerEvent::OneClientDownloaded { path: path.to_string_lossy().to_string(), executable: false });
                                }
                                Err(err) => send(WorkerEvent::Error(format!("OneClient installation failed: {err:#}"))),
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                    WorkerCmd::StartMicrosoftLogin { client_id } => {
                        handle.spawn(async move {
                            match start_device_code(&client, &client_id).await {
                                Ok(dc) => {
                                    let _ = open::that(&dc.verification_uri);
                                    send(WorkerEvent::DeviceCodeReady(dc.clone()));
                                    match poll_device_code_and_login(&client, &client_id, &dc).await
                                    {
                                        Ok(acc) => send(WorkerEvent::MicrosoftSignedIn(acc)),
                                        Err(e) => send(WorkerEvent::Error(format!(
                                            "Microsoft login failed: {e}"
                                        ))),
                                    }
                                }
                                Err(e) => send(WorkerEvent::Error(format!(
                                    "Failed to start Microsoft login: {e}"
                                ))),
                            }
                            send(WorkerEvent::Idle);
                        });
                    }
                }
            }
        });

        let _ = cmd_tx.send(WorkerCmd::LoadVersions);
        let _ = cmd_tx.send(WorkerCmd::Search {
            query: String::new(),
            kind: ProjectKind::Mod,
            sort: FeedSort::Popular,
            mc_version: None,
            loader: None,
            for_new_instance: false,
        });
        let _ = cmd_tx.send(WorkerCmd::Search {
            query: "oneclient".to_string(),
            kind: ProjectKind::Modpack,
            sort: FeedSort::Popular,
            mc_version: None,
            loader: None,
            for_new_instance: true,
        });

        let applied_theme = config.theme;

        Self {
            config,
            tab: Tab::Play,
            busy: false,
            progress: 0.0,
            status_text: "Ready".to_string(),
            logs: Vec::new(),
            show_logs: false,
            show_settings: false,
            show_account_panel: false,
            applied_theme,
            active_accent,
            custom_css_buf,
            logo_tex,
            versions: Vec::new(),
            show_new_instance: false,
            new_inst_mode: NewInstanceMode::Loader,
            new_inst_name: "My Instance".to_string(),
            new_inst_mc_version: "1.21.1".to_string(),
            new_inst_loader: ModLoader::Fabric,
            show_snapshots: false,
            new_pack_query: "oneclient".to_string(),
            new_pack_results: Vec::new(),
            modrinth_kind: ProjectKind::Mod,
            feed_sort: FeedSort::Popular,
            search_query: String::new(),
            filter_for_instance: false,
            search_results: Vec::new(),
            pending_device_code: None,
            running_instances: HashSet::new(),
            installed_mods,
            java_detected,
            cmd_tx,
            evt_rx,
        }
    }

    fn selected_instance(&self) -> Option<&Instance> {
        let id = self.config.selected_instance_id.as_deref()?;
        self.config.instances.iter().find(|i| i.id == id)
    }

    fn refresh_mods(&mut self) {
        self.installed_mods = self
            .config
            .selected_instance_id
            .as_deref()
            .map(list_installed_mods)
            .unwrap_or_default();
    }

    fn push_log(&mut self, msg: String) {
        self.logs.push(msg);
        if self.logs.len() > 500 {
            self.logs.remove(0);
        }
    }

    fn apply_theme_now(&mut self, ctx: &egui::Context) {
        self.applied_theme = self.config.theme;
        self.active_accent = self.config.theme.apply(ctx, Some(&self.custom_css_buf));
        self.logo_tex = Some(ctx.load_texture(
            "crafty_logo",
            logo_color_image(self.active_accent),
            egui::TextureOptions::LINEAR,
        ));
    }

    fn apply_theme_if_needed(&mut self, ctx: &egui::Context) {
        if self.applied_theme != self.config.theme {
            self.apply_theme_now(ctx);
        }
    }

    fn poll_events(&mut self) {
        while let Ok(ev) = self.evt_rx.try_recv() {
            match ev {
                WorkerEvent::VersionsLoaded(vers) => {
                    if let Some(latest) = vers.iter().find(|v| v.version_type == "release") {
                        self.new_inst_mc_version = latest.id.clone();
                    }
                    self.versions = vers;
                }
                WorkerEvent::FeedResults {
                    for_new_instance,
                    hits,
                } => {
                    if for_new_instance {
                        self.new_pack_results = hits;
                    } else {
                        self.search_results = hits;
                        self.status_text =
                            format!("Showing {} Modrinth results", self.search_results.len());
                    }
                }
                WorkerEvent::OneClientDownloaded { path, executable } => {
                    if executable {
                        self.config.engines.set_path(GameEngine::OneClient, path.clone());
                        let _ = save_config(&self.config);
                        self.status_text = "OneClient AppImage installed.".to_string();
                        self.push_log(format!("OneClient installed at {path}"));
                    } else {
                        self.status_text = "OneClient setup downloaded and opened. Finish its installer, then use Detect.".to_string();
                        self.push_log(format!("OneClient setup saved to {path}"));
                    }
                }
                WorkerEvent::InstanceCreated(inst) => {
                    self.status_text = format!("Created instance '{}'", inst.name);
                    self.config.selected_instance_id = Some(inst.id.clone());
                    self.config.instances.push(inst);
                    let _ = save_config(&self.config);
                    self.refresh_mods();
                    self.show_new_instance = false;
                    self.tab = Tab::Play;
                }
                WorkerEvent::ModInstalled(files) => {
                    self.status_text = format!("Installed: {}", files.join(", "));
                    self.push_log(self.status_text.clone());
                    self.refresh_mods();
                }
                WorkerEvent::LaunchFinished(inst_id) => {
                    self.running_instances.remove(&inst_id);
                    self.status_text = "Ready".to_string();
                }
                WorkerEvent::DeviceCodeReady(dc) => {
                    self.status_text =
                        format!("Enter code {} at {}", dc.user_code, dc.verification_uri);
                    self.pending_device_code = Some(dc);
                }
                WorkerEvent::MicrosoftSignedIn(acc) => {
                    self.pending_device_code = None;
                    self.status_text = format!("Signed in as {}", acc.username);
                    self.config.ms_account = Some(acc);
                    self.config.use_microsoft = true;
                    let _ = save_config(&self.config);
                }
                WorkerEvent::Progress(p, text) => {
                    self.progress = p;
                    self.status_text = text;
                }
                WorkerEvent::Log(msg) => self.push_log(msg),
                WorkerEvent::Error(err) => {
                    self.pending_device_code = None;
                    self.status_text = err.clone();
                    self.push_log(format!("ERROR: {err}"));
                    self.show_logs = true;
                }
                WorkerEvent::Idle => {
                    self.busy = false;
                }
            }
        }
    }

    fn trigger_search(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_text = "Loading Modrinth...".to_string();
        let (mc_ver, loader) = if self.modrinth_kind == ProjectKind::Mod && self.filter_for_instance
        {
            if let Some(inst) = self.selected_instance() {
                (Some(inst.mc_version.clone()), Some(inst.loader))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        let _ = self.cmd_tx.send(WorkerCmd::Search {
            query: self.search_query.clone(),
            kind: self.modrinth_kind,
            sort: self.feed_sort,
            mc_version: mc_ver,
            loader,
            for_new_instance: false,
        });
    }

    fn trigger_new_pack_search(&mut self) {
        let _ = self.cmd_tx.send(WorkerCmd::Search {
            query: self.new_pack_query.clone(),
            kind: ProjectKind::Modpack,
            sort: FeedSort::Popular,
            mc_version: None,
            loader: None,
            for_new_instance: true,
        });
    }

    fn launch_instance(&mut self, inst: Instance) {
        if self.running_instances.contains(&inst.id) {
            return;
        }
        let (auth, ms_refresh) = if self.config.use_microsoft {
            if let Some(acc) = &self.config.ms_account {
                (
                    LaunchAuth {
                        username: acc.username.clone(),
                        uuid: acc.uuid.clone(),
                        access_token: acc.mc_access_token.clone(),
                        user_type: "msa".to_string(),
                    },
                    Some((
                        self.config.ms_client_id.clone(),
                        acc.ms_refresh_token.clone(),
                    )),
                )
            } else {
                self.status_text = "Sign in with Microsoft or switch to Offline mode!".to_string();
                self.show_account_panel = true;
                return;
            }
        } else {
            let username = if self.config.username.trim().is_empty() {
                "Player"
            } else {
                self.config.username.trim()
            };
            (LaunchAuth::offline(username), None)
        };

        self.running_instances.insert(inst.id.clone());
        self.progress = 0.05;
        self.status_text = format!("Launching {}...", inst.name);
        let _ = self.cmd_tx.send(WorkerCmd::Launch {
            instance: inst,
            auth,
            ms_refresh,
            ram_mb: self.config.ram_mb,
            jvm_args: self.config.jvm_args.clone(),
            java_path: self.config.java_path.clone(),
        });
    }
}

impl eframe::App for LauncherApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.apply_theme_if_needed(ctx);
        self.poll_events();

        let accent = self.active_accent;

        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if let Some(tex) = &self.logo_tex {
                    ui.image((tex.id(), egui::vec2(28.0, 28.0)));
                }
                ui.label(RichText::new("Crafty").size(20.0).strong().color(accent));
                ui.separator();
                ui.selectable_value(&mut self.tab, Tab::Play, "Play");
                ui.selectable_value(&mut self.tab, Tab::Modrinth, "Modrinth");
                ui.selectable_value(&mut self.tab, Tab::Clients, "Clients");

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Settings").clicked() {
                        self.show_settings = !self.show_settings;
                    }

                    let acct_label = if self.config.use_microsoft {
                        match &self.config.ms_account {
                            Some(acc) => format!("MS: {}", acc.username),
                            None => "MS: Sign In".to_string(),
                        }
                    } else {
                        format!("Offline: {}", self.config.username)
                    };
                    if ui.button(acct_label).clicked() {
                        self.show_account_panel = !self.show_account_panel;
                    }
                });
            });
            ui.add_space(6.0);
        });

        egui::TopBottomPanel::bottom("bottom_bar").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if self.busy || !self.running_instances.is_empty() {
                    ui.add(
                        egui::ProgressBar::new(self.progress)
                            .desired_width(160.0)
                            .show_percentage(),
                    );
                }
                ui.label(&self.status_text);
                if !self.running_instances.is_empty() {
                    ui.colored_label(
                        accent,
                        format!("• {} running", self.running_instances.len()),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.show_logs { "Hide Logs" } else { "Show Logs" };
                    if ui.button(label).clicked() {
                        self.show_logs = !self.show_logs;
                    }
                    if self.show_logs {
                        if ui.button("Copy").clicked() {
                            ctx.copy_text(self.logs.join("\n"));
                        }
                        if ui.button("Clear").clicked() {
                            self.logs.clear();
                        }
                    }
                });
            });

            if self.show_logs {
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(150.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &self.logs {
                            ui.monospace(line);
                        }
                    });
            }
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            Tab::Play => self.render_play_tab(ui, accent),
            Tab::Modrinth => self.render_modrinth_tab(ui, accent),
            Tab::Clients => self.render_clients_tab(ui, accent),
        });

        // Floating Settings Window
        if self.show_settings {
            self.render_settings_window(ctx, accent);
        }

        // Floating Account Window
        if self.show_account_panel {
            self.render_account_window(ctx, accent);
        }
    }
}

impl LauncherApp {
    fn render_account_window(&mut self, ctx: &egui::Context, accent: Color32) {
        let mut open = self.show_account_panel;
        let viewport_id = egui::ViewportId::from_hash_of("crafty_account_window");
        let builder = egui::ViewportBuilder::default()
            .with_title("Crafty — Account")
            .with_inner_size([400.0, 210.0])
            .with_resizable(false);

        ctx.show_viewport_immediate(viewport_id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested()) {
                open = false;
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let mut changed = false;
                    if ui
                        .radio_value(&mut self.config.use_microsoft, false, "Offline Mode")
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .radio_value(&mut self.config.use_microsoft, true, "Microsoft Account")
                        .changed()
                    {
                        changed = true;
                    }
                    if changed {
                        let _ = save_config(&self.config);
                    }
                });

                ui.separator();
                if !self.config.use_microsoft {
                    ui.horizontal(|ui| {
                        ui.label("Offline Username:");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.config.username)
                                    .desired_width(210.0),
                            )
                            .changed()
                        {
                            let _ = save_config(&self.config);
                        }
                    });
                } else if let Some(acc) = self.config.ms_account.clone() {
                    ui.colored_label(accent, format!("Signed in as {}", acc.username));
                    ui.small(format!("UUID: {}", acc.uuid));
                    ui.add_space(6.0);
                    if ui.button("Sign Out").clicked() {
                        self.config.ms_account = None;
                        let _ = save_config(&self.config);
                    }
                } else if let Some(dc) = &self.pending_device_code {
                    ui.label("Open this link in your browser:");
                    if ui.link(&dc.verification_uri).clicked() {
                        let _ = open::that(&dc.verification_uri);
                    }
                    ui.horizontal(|ui| {
                        ui.label("Code:");
                        ui.label(RichText::new(&dc.user_code).strong().size(18.0).color(accent));
                        if ui.button("Copy Code").clicked() {
                            ui.ctx().copy_text(dc.user_code.clone());
                        }
                    });
                } else {
                    if ui
                        .add_enabled(!self.busy, egui::Button::new("Sign in with Microsoft"))
                        .clicked()
                    {
                        self.busy = true;
                        self.status_text = "Starting Microsoft login...".to_string();
                        let _ = self.cmd_tx.send(WorkerCmd::StartMicrosoftLogin {
                            client_id: self.config.ms_client_id.clone(),
                        });
                    }
                    ui.small("Opens your browser for Microsoft / Xbox Live sign-in.");
                }
            });
        });
        self.show_account_panel = open;
    }

    fn render_settings_window(&mut self, ctx: &egui::Context, accent: Color32) {
        let mut open = self.show_settings;
        let mut reapply_css = false;
        let viewport_id = egui::ViewportId::from_hash_of("crafty_settings_window");
        let builder = egui::ViewportBuilder::default()
            .with_title("Crafty — Settings")
            .with_inner_size([520.0, 490.0])
            .with_min_inner_size([420.0, 360.0]);

        ctx.show_viewport_immediate(viewport_id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested()) {
                open = false;
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Memory & Java");
                    ui.horizontal(|ui| {
                        ui.label("RAM Allocation:");
                        if ui
                            .add(
                                egui::Slider::new(&mut self.config.ram_mb, 512..=16384)
                                    .suffix(" MB"),
                            )
                            .changed()
                        {
                            let _ = save_config(&self.config);
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Extra JVM Args:");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.config.jvm_args)
                                    .desired_width(300.0)
                                    .hint_text("e.g. -XX:+UseG1GC"),
                            )
                            .changed()
                        {
                            let _ = save_config(&self.config);
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Java Path (optional):");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.config.java_path)
                                    .desired_width(280.0)
                                    .hint_text("Auto-detect / Portable"),
                            )
                            .changed()
                        {
                            self.java_detected = find_java(&self.config.java_path)
                                .map(|p| p.to_string_lossy().to_string());
                            let _ = save_config(&self.config);
                        }
                    });

                    match &self.java_detected {
                        Some(p) => {
                            ui.colored_label(accent, format!("Java: {p}"));
                        }
                        None => {
                            ui.colored_label(
                                accent,
                                "Portable Java (Eclipse Temurin JRE) will auto-install on first launch.",
                            );
                        }
                    }

                    ui.separator();
                    ui.heading("Theme & CSS");
                    ui.horizontal_wrapped(|ui| {
                        for theme in ThemeKind::all() {
                            if ui
                                .selectable_value(&mut self.config.theme, *theme, theme.name())
                                .changed()
                            {
                                let _ = save_config(&self.config);
                            }
                        }
                    });

                    if self.config.theme == ThemeKind::CustomCss {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.button("Apply CSS").clicked() {
                                let path = theme_css_path();
                                if let Some(p) = path.parent() {
                                    let _ = std::fs::create_dir_all(p);
                                }
                                let _ = std::fs::write(&path, &self.custom_css_buf);
                                reapply_css = true;
                            }
                            if ui.button("Reload theme.css").clicked() {
                                if let Some(css) = load_css_file(&theme_css_path()) {
                                    self.custom_css_buf = css;
                                }
                                reapply_css = true;
                            }
                            if ui.button("Reset Sample").clicked() {
                                self.custom_css_buf = SAMPLE_THEME_CSS.to_string();
                                let path = theme_css_path();
                                if let Some(p) = path.parent() {
                                    let _ = std::fs::create_dir_all(p);
                                }
                                let _ = std::fs::write(&path, &self.custom_css_buf);
                                reapply_css = true;
                            }
                        });
                        ui.add(
                            egui::TextEdit::multiline(&mut self.custom_css_buf)
                                .code_editor()
                                .desired_rows(8)
                                .desired_width(f32::INFINITY),
                        );
                    }

                    ui.separator();
                    ui.heading("Storage & Account");
                    ui.horizontal(|ui| {
                        ui.label(format!("Data: {}", data_dir().display()));
                        if ui.button("Open Data Folder").clicked() {
                            let d = data_dir();
                            let _ = std::fs::create_dir_all(&d);
                            let _ = open::that(d);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Microsoft Client ID:");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.config.ms_client_id)
                                    .desired_width(260.0)
                                    .hint_text("Default Crafty Azure Client ID"),
                            )
                            .changed()
                        {
                            let _ = save_config(&self.config);
                        }
                    });
                });
            });
        });

        self.show_settings = open;
        if reapply_css {
            self.apply_theme_now(ctx);
        }
    }

    fn render_play_tab(&mut self, ui: &mut egui::Ui, accent: Color32) {
        ui.horizontal(|ui| {
            ui.heading("Instances");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let btn_label = if self.show_new_instance {
                    "Close Creator"
                } else {
                    "+ New Instance"
                };
                if ui.button(btn_label).clicked() {
                    self.show_new_instance = !self.show_new_instance;
                }
            });
        });

        if self.show_new_instance {
            ui.add_space(6.0);
            self.render_unified_new_instance(ui, accent);
        }

        ui.add_space(8.0);

        if self.config.instances.is_empty() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.label("No instances yet. Click '+ New Instance' above to create a Vanilla, Fabric, Quilt, Forge, NeoForge, Evil Forge, or Modrinth Modpack instance!");
            });
            return;
        }

        let mut to_launch: Option<Instance> = None;
        let mut to_delete: Option<String> = None;
        let mut selection_changed = false;

        egui::ScrollArea::horizontal().id_salt("inst_cards").show(ui, |ui| {
            ui.horizontal(|ui| {
                for inst in &self.config.instances {
                    let is_selected =
                        self.config.selected_instance_id.as_deref() == Some(&inst.id);
                    let is_running = self.running_instances.contains(&inst.id);

                    let mut frame = egui::Frame::group(ui.style());
                    if is_selected {
                        frame = frame.stroke(egui::Stroke::new(1.5_f32, accent));
                    }

                    frame.show(ui, |ui| {
                        ui.set_min_width(195.0);
                        ui.vertical(|ui| {
                            if ui
                                .selectable_label(
                                    is_selected,
                                    RichText::new(&inst.name).strong().size(14.0),
                                )
                                .clicked()
                            {
                                self.config.selected_instance_id = Some(inst.id.clone());
                                selection_changed = true;
                            }
                            ui.label(format!(
                                "{} • {}",
                                inst.mc_version,
                                inst.loader.display_name()
                            ));
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let play_text = if is_running { "Running" } else { "Play" };
                                let play_btn = egui::Button::new(
                                    RichText::new(play_text).color(Color32::WHITE).strong(),
                                )
                                .fill(if is_running { Color32::GRAY } else { accent });
                                if ui.add_enabled(!is_running, play_btn).clicked() {
                                    to_launch = Some(inst.clone());
                                }
                                if ui.button("Folder").clicked() {
                                    let dir = instance_dir(&inst.id);
                                    let _ = std::fs::create_dir_all(&dir);
                                    let _ = open::that(dir);
                                }
                                if ui.button("×").on_hover_text("Delete instance").clicked()
                                    && !is_running
                                {
                                    to_delete = Some(inst.id.clone());
                                }
                            });
                        });
                    });
                }
            });
        });

        if selection_changed {
            let _ = save_config(&self.config);
            self.refresh_mods();
        }
        if let Some(inst) = to_launch {
            self.config.selected_instance_id = Some(inst.id.clone());
            let _ = save_config(&self.config);
            self.refresh_mods();
            self.launch_instance(inst);
        }
        if let Some(del_id) = to_delete {
            self.config.instances.retain(|i| i.id != del_id);
            if self.config.selected_instance_id.as_deref() == Some(&del_id) {
                self.config.selected_instance_id =
                    self.config.instances.first().map(|i| i.id.clone());
            }
            let _ = save_config(&self.config);
            self.refresh_mods();
        }

        ui.add_space(10.0);

        if let Some(inst) = self.selected_instance().cloned() {
            ui.separator();
            ui.horizontal(|ui| {
                ui.heading(format!(
                    "{} — Installed Mods ({})",
                    inst.name,
                    self.installed_mods.len()
                ));
                if inst.loader.supports_mods() {
                    if ui.button("+ Browse Modrinth").clicked() {
                        self.modrinth_kind = ProjectKind::Mod;
                        self.tab = Tab::Modrinth;
                    }
                } else {
                    ui.label("(Vanilla instance — switch to a modded loader for mods)");
                }
            });

            let mut to_remove: Option<String> = None;
            let mut to_toggle: Option<String> = None;

            egui::ScrollArea::vertical().show(ui, |ui| {
                if self.installed_mods.is_empty() {
                    ui.label("No mods installed in this instance yet.");
                } else {
                    for mod_file in &self.installed_mods {
                        let is_disabled = mod_file.ends_with(".disabled");
                        ui.horizontal(|ui| {
                            if is_disabled {
                                ui.colored_label(Color32::GRAY, mod_file);
                            } else {
                                ui.label(mod_file);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("Remove").clicked() {
                                        to_remove = Some(mod_file.clone());
                                    }
                                    let toggle_lbl = if is_disabled { "Enable" } else { "Disable" };
                                    if ui.button(toggle_lbl).clicked() {
                                        to_toggle = Some(mod_file.clone());
                                    }
                                },
                            );
                        });
                    }
                }
            });

            if let Some(file) = to_toggle {
                let _ = toggle_mod(&inst.id, &file);
                self.refresh_mods();
            }
            if let Some(file) = to_remove {
                let _ = remove_mod(&inst.id, &file);
                self.refresh_mods();
            }
        }
    }

    fn render_unified_new_instance(&mut self, ui: &mut egui::Ui, accent: Color32) {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("New Instance").strong().size(15.0));
                ui.separator();
                ui.selectable_value(
                    &mut self.new_inst_mode,
                    NewInstanceMode::Loader,
                    "Custom / Loader",
                );
                ui.selectable_value(
                    &mut self.new_inst_mode,
                    NewInstanceMode::Modpack,
                    "Modrinth Modpack",
                );
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Name:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_inst_name)
                        .desired_width(240.0)
                        .hint_text("Instance name (optional for modpacks)"),
                );
            });

            match self.new_inst_mode {
                NewInstanceMode::Loader => {
                    ui.horizontal(|ui| {
                        ui.label("Minecraft:");
                        egui::ComboBox::from_id_salt("new_mc_ver")
                            .selected_text(&self.new_inst_mc_version)
                            .show_ui(ui, |ui| {
                                for v in &self.versions {
                                    if !self.show_snapshots && v.version_type != "release" {
                                        continue;
                                    }
                                    ui.selectable_value(
                                        &mut self.new_inst_mc_version,
                                        v.id.clone(),
                                        &v.id,
                                    );
                                }
                            });
                        ui.checkbox(&mut self.show_snapshots, "Snapshots");
                    });

                    ui.horizontal_wrapped(|ui| {
                        ui.label("Loader:");
                        for loader in ModLoader::all() {
                            ui.radio_value(
                                &mut self.new_inst_loader,
                                *loader,
                                loader.display_name(),
                            );
                        }
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .button(RichText::new("Create Instance").color(accent).strong())
                            .clicked()
                        {
                            let name = if self.new_inst_name.trim().is_empty() {
                                format!(
                                    "{} {}",
                                    self.new_inst_loader.display_name(),
                                    self.new_inst_mc_version
                                )
                            } else {
                                self.new_inst_name.trim().to_string()
                            };
                            let id = unique_instance_id(&name, &self.config.instances);
                            let inst = Instance {
                                id: id.clone(),
                                name,
                                mc_version: self.new_inst_mc_version.clone(),
                                loader: self.new_inst_loader,
                                loader_version: None,
                            };
                            self.config.instances.push(inst);
                            self.config.selected_instance_id = Some(id);
                            let _ = save_config(&self.config);
                            self.show_new_instance = false;
                            self.refresh_mods();
                        }
                        if ui.button("Cancel").clicked() {
                            self.show_new_instance = false;
                        }
                    });
                }
                NewInstanceMode::Modpack => {
                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.new_pack_query)
                                .desired_width(260.0)
                                .hint_text("Search modpacks (e.g. OneClient, Fabulously Optimized)..."),
                        );
                        let enter =
                            resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui.button("Search Modpacks").clicked() || enter {
                            self.trigger_new_pack_search();
                        }
                    });

                    let mut install_pack_id: Option<String> = None;
                    egui::ScrollArea::vertical()
                        .id_salt("new_pack_list")
                        .max_height(190.0)
                        .show(ui, |ui| {
                            for hit in &self.new_pack_results {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.set_max_width(ui.available_width() - 120.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "{} ({})",
                                                hit.title,
                                                format_downloads(hit.downloads)
                                            ))
                                            .strong(),
                                        );
                                        ui.label(&hit.description);
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add_enabled(
                                                    !self.busy,
                                                    egui::Button::new("Install & Create"),
                                                )
                                                .clicked()
                                            {
                                                install_pack_id = Some(hit.project_id.clone());
                                            }
                                        },
                                    );
                                });
                                ui.separator();
                            }
                        });

                    if let Some(pid) = install_pack_id {
                        self.busy = true;
                        self.progress = 0.05;
                        self.status_text = "Installing Modrinth modpack...".to_string();
                        let custom = if self.new_inst_name == "My Instance"
                            || self.new_inst_name.trim().is_empty()
                        {
                            None
                        } else {
                            Some(self.new_inst_name.clone())
                        };
                        let _ = self.cmd_tx.send(WorkerCmd::InstallModpack {
                            project_id: pid,
                            custom_name: custom,
                            existing_instances: self.config.instances.clone(),
                        });
                    }
                }
            }
        });
    }

    fn render_clients_tab(&mut self, ui: &mut egui::Ui, accent: Color32) {
        ui.heading("Clients");
        ui.label("Install and launch standalone Minecraft clients, or add client modpacks as separate Crafty instances.");
        ui.add_space(8.0);

        let engines = [
            (GameEngine::ClassiCube, "Classic Minecraft", "Classic-compatible client with its own worlds and account handling."),
            (GameEngine::Horizon, "Java Edition — Rust", "Horizon runs from your own Java Edition game files and uses its official launcher for setup and updates."),
            (GameEngine::Cinnabar, "Bedrock Edition — Rust", "Cinnabar is an independent Bedrock-compatible client. It keeps its own Microsoft sign-in and data."),
            (GameEngine::OneClient, "Optimized Java Edition client", "OneClient is Polyfrost’s native launcher with bundled performance and quality-of-life mods. Crafty downloads the official release for your platform."),
        ];

        for (engine, subtitle, description) in engines {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let current = self.config.engines.path(engine).to_string();
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(engine.label()).strong().size(16.0).color(accent));
                        ui.label(RichText::new(subtitle).weak());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if engine == GameEngine::OneClient {
                            if ui.add_enabled(!self.busy, egui::Button::new("Install OneClient")).clicked() {
                                self.busy = true;
                                self.progress = 0.05;
                                self.status_text = "Downloading OneClient...".to_string();
                                let _ = self.cmd_tx.send(WorkerCmd::InstallOneClient);
                            }
                            if ui.add_enabled(!self.busy, egui::Button::new("Install modpack")).clicked() {
                                self.busy = true;
                                self.progress = 0.05;
                                self.status_text = "Installing OneClient modpack...".to_string();
                                let _ = self.cmd_tx.send(WorkerCmd::InstallModpack {
                                    project_id: "oneclient-modpack".to_string(),
                                    custom_name: Some("OneClient Modpack".to_string()),
                                    existing_instances: self.config.instances.clone(),
                                });
                            }
                        }
                        if ui.button("Launch").clicked() {
                            match launch_engine(engine, &current) {
                                Ok(_) => self.push_log(format!("Started {}.", engine.label())),
                                Err(err) => self.push_log(format!("{} launch failed: {err:#}", engine.label())),
                            }
                        }
                        if ui.button("Detect").clicked() {
                            if let Some(found) = detect_engine(engine) {
                                self.config.engines.set_path(engine, found.to_string_lossy().to_string());
                                let _ = save_config(&self.config);
                                self.push_log(format!("Found {} at {}", engine.label(), found.display()));
                            } else {
                                self.push_log(format!("{} was not found in common install locations.", engine.label()));
                            }
                        }
                        if ui.button("Get client").clicked() {
                            let url = match engine {
                                GameEngine::ClassiCube => "https://www.classicube.net/download/",
                                GameEngine::Horizon => "https://playhorizon.dev/",
                                GameEngine::Cinnabar => "https://github.com/cinnabar-mc/cinnabar/releases",
                                GameEngine::OneClient => "https://polyfrost.org/projects/oneclient",
                            };
                            if let Err(err) = open::that(url) {
                                self.push_log(format!("Could not open {} download page: {err}", engine.label()));
                            }
                        }
                    });
                });
                ui.label(description);
                if !current.trim().is_empty() && std::path::Path::new(current.trim()).is_file() {
                    ui.colored_label(Color32::from_rgb(90, 190, 120), "Installed — executable found");
                } else {
                    ui.colored_label(Color32::from_rgb(210, 170, 80), "Not installed or executable path not set");
                }
                let mut path = current;
                ui.horizontal(|ui| {
                    ui.label("Executable");
                    let response = ui.add(egui::TextEdit::singleline(&mut path).desired_width(f32::INFINITY).hint_text("Path to the installed client executable"));
                    if response.changed() {
                        self.config.engines.set_path(engine, path.clone());
                        let _ = save_config(&self.config);
                    }
                });
            });
            ui.add_space(6.0);
        }

        ui.separator();
        ui.label(RichText::new("Client modpacks").strong());
        ui.label("OneClient is also available as a Modrinth modpack for other launchers. Install modpack creates a normal Crafty instance and downloads the latest compatible OneClient pack. The native OneClient app and the modpack are separate options.");
        ui.hyperlink_to("ClassiCube official downloads", "https://www.classicube.net/download/");
        ui.hyperlink_to("Horizon official downloads", "https://playhorizon.dev/");
        ui.hyperlink_to("Cinnabar official releases", "https://github.com/cinnabar-mc/cinnabar/releases");
        ui.hyperlink_to("OneClient official downloads", "https://polyfrost.org/projects/oneclient");
        ui.hyperlink_to("OneClient Modrinth modpack", "https://modrinth.com/modpack/oneclient-modpack");
        ui.small("Crafty’s automatic updater only updates Crafty Launcher. Other clients and modpacks follow their own update processes.");
    }

    fn render_modrinth_tab(&mut self, ui: &mut egui::Ui, accent: Color32) {
        ui.horizontal(|ui| {
            ui.heading("Modrinth");
            ui.separator();
            if ui
                .selectable_value(&mut self.modrinth_kind, ProjectKind::Mod, "Mods")
                .changed()
            {
                self.trigger_search();
            }
            if ui
                .selectable_value(&mut self.modrinth_kind, ProjectKind::Modpack, "Modpacks")
                .changed()
            {
                self.trigger_search();
            }
            ui.separator();
            for sort in [FeedSort::Popular, FeedSort::Updated, FeedSort::Newest] {
                if ui
                    .selectable_value(&mut self.feed_sort, sort, sort.label())
                    .changed()
                {
                    self.trigger_search();
                }
            }
        });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.search_query)
                    .desired_width(300.0)
                    .hint_text("Search Modrinth (leave empty for feed)..."),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui
                .add_enabled(!self.busy, egui::Button::new("Search / Refresh"))
                .clicked()
                || enter
            {
                self.trigger_search();
            }

            if self.modrinth_kind == ProjectKind::Mod {
                if ui
                    .checkbox(&mut self.filter_for_instance, "Match selected instance")
                    .changed()
                {
                    self.trigger_search();
                }
            }
        });

        if self.modrinth_kind == ProjectKind::Mod {
            if let Some(inst) = self.selected_instance() {
                ui.label(format!(
                    "Target instance: {} ({} - {})",
                    inst.name,
                    inst.mc_version,
                    inst.loader.display_name()
                ));
            } else {
                ui.colored_label(
                    Color32::from_rgb(235, 180, 70),
                    "Create or select an instance in the Play tab first to install mods.",
                );
            }
        } else {
            ui.label("Installing a modpack will automatically create a new instance.");
        }

        ui.separator();

        let selected_inst = self.selected_instance().cloned();
        let mut install_mod_id: Option<String> = None;
        let mut install_pack_id: Option<String> = None;

        egui::ScrollArea::vertical().show(ui, |ui| {
            for hit in &self.search_results {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_max_width(ui.available_width() - 95.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&hit.title).strong().size(15.0).color(accent),
                                );
                                ui.label(format!("by {}", hit.author));
                                ui.label(format!(
                                    "• {} downloads",
                                    format_downloads(hit.downloads)
                                ));
                            });
                            if !hit.categories.is_empty() {
                                ui.horizontal_wrapped(|ui| {
                                    for cat in hit.categories.iter().take(4) {
                                        ui.small(format!("[{cat}]"));
                                    }
                                });
                            }
                            ui.label(&hit.description);
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let can_install = !self.busy
                                && (self.modrinth_kind == ProjectKind::Modpack
                                    || selected_inst.is_some());
                            if ui
                                .add_enabled(can_install, egui::Button::new("Install"))
                                .clicked()
                            {
                                match self.modrinth_kind {
                                    ProjectKind::Mod => {
                                        install_mod_id = Some(hit.project_id.clone())
                                    }
                                    ProjectKind::Modpack => {
                                        install_pack_id = Some(hit.project_id.clone())
                                    }
                                }
                            }
                        });
                    });
                });
                ui.add_space(4.0);
            }
        });

        if let Some(pid) = install_mod_id {
            if let Some(inst) = selected_inst {
                self.busy = true;
                self.progress = 0.3;
                self.status_text = "Installing mod from Modrinth...".to_string();
                let _ = self.cmd_tx.send(WorkerCmd::InstallMod {
                    project_id: pid,
                    instance: inst,
                });
            }
        } else if let Some(pid) = install_pack_id {
            self.busy = true;
            self.progress = 0.05;
            self.status_text = "Installing modpack from Modrinth...".to_string();
            let _ = self.cmd_tx.send(WorkerCmd::InstallModpack {
                project_id: pid,
                custom_name: None,
                existing_instances: self.config.instances.clone(),
            });
        }
    }
}

fn format_downloads(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}
