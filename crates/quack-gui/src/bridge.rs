//! Async bridge between [`Registry`] and `iced::Subscription`.
//!
//! Uses `iced::stream::channel` with a bidirectional command channel so every
//! workspace engine runs on tokio while UI updates arrive as typed `BridgeEvent`s.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::Stream;
use futures::sink::SinkExt;
use iced::Subscription;
use iced::stream;
use quack_core::Resume;
use quack_protocol::Op;
use tokio::sync::{mpsc, oneshot};

use crate::{
    LaunchTarget, OpenError, RecentFolder, Registry, SavedTab, Sink, StartupPayload, TabId,
    TabMessage, WorkspaceSymbol,
};

/// Cloneable sender given to the `iced` app when the bridge worker starts.
#[derive(Debug, Clone)]
pub struct BridgeHandle {
    tx: mpsc::UnboundedSender<BridgeCommand>,
}

impl BridgeHandle {
    pub fn send(&self, cmd: BridgeCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn open_folder(&self, cwd: PathBuf, resume: Resume, focus: bool) {
        let reuse_project = resume == Resume::Latest;
        self.send(BridgeCommand::OpenFolder {
            cwd,
            resume,
            focus,
            reuse_project,
        });
    }

    pub(crate) fn open_launch_target(&self, target: LaunchTarget) {
        let resume = match target.resume {
            Some(id) => Resume::Id(id),
            None if target.continue_latest => Resume::Latest,
            None => Resume::New,
        };
        self.send(BridgeCommand::OpenFolder {
            cwd: PathBuf::from(target.path),
            reuse_project: resume == Resume::New,
            resume,
            focus: target.focus,
        });
    }

    pub fn send_op(&self, tab: TabId, op: Op) {
        self.send(BridgeCommand::SendOp { tab, op });
    }

    pub fn close_tab(&self, tab: TabId) {
        self.send(BridgeCommand::CloseTab { tab });
    }

    pub fn list_files(&self, tab: TabId, limit: usize) {
        self.send(BridgeCommand::ListFiles { tab, limit });
    }

    pub fn list_symbols(&self, tab: TabId, path: String, query: Option<String>) {
        self.send(BridgeCommand::ListSymbols { tab, path, query });
    }

    pub fn save_open_tabs(&self, tabs: Vec<SavedTab>) {
        self.send(BridgeCommand::SaveOpenTabs { tabs });
    }

    pub fn refresh_recent(&self) {
        self.send(BridgeCommand::RefreshRecent);
    }

    pub fn reveal_path(&self, tab: TabId, path: String, open_file: bool) {
        self.send(BridgeCommand::RevealPath {
            tab,
            path,
            open_file,
        });
    }

    pub fn shutdown_all(&self) {
        self.send(BridgeCommand::ShutdownAll);
    }
}

#[derive(Debug)]
pub enum BridgeCommand {
    OpenFolder {
        cwd: PathBuf,
        resume: Resume,
        focus: bool,
        reuse_project: bool,
    },
    SendOp {
        tab: TabId,
        op: Op,
    },
    CloseTab {
        tab: TabId,
    },
    PasteImage {
        tab: TabId,
    },
    EditMcp {
        tab: TabId,
        id: String,
    },
    ListFiles {
        tab: TabId,
        limit: usize,
    },
    ListSymbols {
        tab: TabId,
        path: String,
        query: Option<String>,
    },
    SaveOpenTabs {
        tabs: Vec<SavedTab>,
    },
    RefreshRecent,
    RevealPath {
        tab: TabId,
        path: String,
        open_file: bool,
    },
    ShutdownAll,
}

#[derive(Debug, Clone)]
pub enum BridgeEvent {
    Ready {
        handle: BridgeHandle,
        recent: Vec<RecentFolder>,
        startup: StartupPayload,
    },
    RecentFolders(Vec<RecentFolder>),
    TabOpened {
        tab: TabId,
        cwd: String,
        focus: bool,
    },
    TabOpenFailed {
        cwd: String,
        error: OpenError,
        focus: bool,
    },
    TabMessage(TabMessage),
    OpError {
        tab: TabId,
        message: String,
    },
    FilesListed {
        tab: TabId,
        files: Vec<String>,
    },
    SymbolsListed {
        tab: TabId,
        path: String,
        symbols: Vec<WorkspaceSymbol>,
    },
    LaunchForwarded(Vec<LaunchTarget>),
    ImagePasted {
        tab: TabId,
        result: Result<Option<String>, String>,
    },
    McpEditorLoaded {
        tab: TabId,
        id: String,
        result: Result<Box<crate::hooks_ui::McpEditor>, String>,
    },
    ShutdownFinished,
}

/// Subscription running the long-lived `Registry` worker.
pub fn subscription() -> Subscription<BridgeEvent> {
    Subscription::run(worker)
}

struct ChannelSink(mpsc::UnboundedSender<TabMessage>);

impl Sink for ChannelSink {
    fn send(&self, message: TabMessage) {
        let _ = self.0.send(message);
    }
}

fn worker() -> impl Stream<Item = BridgeEvent> {
    stream::channel(256, async |mut output| {
        let registry = Arc::new(Registry::new());
        let argv: Vec<String> = std::env::args().collect();
        let cwd = std::env::current_dir().ok();
        registry.set_initial_argv(&argv, cwd.as_deref());

        let client = registry.connect().await.unwrap_or(0);
        let recent = registry.recent_folders(16);
        let startup = registry.startup_targets_for(client).unwrap_or_default();

        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<BridgeCommand>();
        let (tab_tx, mut tab_rx) = mpsc::unbounded_channel::<TabMessage>();
        let (internal_tx, mut internal_rx) = mpsc::unbounded_channel::<BridgeEvent>();
        let mut tab_ops = HashMap::<TabId, mpsc::UnboundedSender<Op>>::new();
        let mut launch_poll = tokio::time::interval(Duration::from_millis(250));
        launch_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let _ = output
            .send(BridgeEvent::Ready {
                handle: BridgeHandle { tx: cmd_tx },
                recent,
                startup,
            })
            .await;

        loop {
            tokio::select! {
                _ = launch_poll.tick() => {
                    for targets in crate::desktop::receive_launches() {
                        if output.send(BridgeEvent::LaunchForwarded(targets)).await.is_err() {
                            return;
                        }
                    }
                }
                Some(msg) = tab_rx.recv() => {
                    if matches!(&msg.payload, crate::Payload::Closed { .. }) {
                        tab_ops.remove(&msg.tab);
                    }
                    if output.send(BridgeEvent::TabMessage(msg)).await.is_err() {
                        break;
                    }
                }
                Some(ev) = internal_rx.recv() => {
                    if output.send(ev).await.is_err() {
                        break;
                    }
                }
                Some(cmd) = cmd_rx.recv() => {
                    match cmd {
                        BridgeCommand::OpenFolder { cwd, resume, focus, reuse_project } => {
                            let reg = Arc::clone(&registry);
                            let tab_tx = tab_tx.clone();
                            let out_tx = internal_tx.clone();
                            tokio::spawn(async move {
                                let cwd_str = cwd.display().to_string();
                                let sink: Arc<dyn Sink> = Arc::new(ChannelSink(tab_tx));
                                match reg.open_with_policy(client, cwd, resume, reuse_project, sink).await {
                                    Ok(tab) => {
                                        let real_cwd = reg
                                            .cwd(tab)
                                            .map(|p| p.display().to_string())
                                            .unwrap_or(cwd_str);
                                        let _ = out_tx.send(BridgeEvent::TabOpened {
                                            tab,
                                            cwd: real_cwd,
                                            focus,
                                        });
                                        let _ = out_tx.send(BridgeEvent::RecentFolders(
                                            reg.recent_folders(16),
                                        ));
                                    }
                                    Err(error) => {
                                        let _ = out_tx.send(BridgeEvent::TabOpenFailed {
                                            cwd: cwd_str,
                                            error,
                                            focus,
                                        });
                                    }
                                }
                            });
                        }
                        BridgeCommand::SendOp { tab, op } => {
                            // Keep UI operations ordered within a job without
                            // letting its backpressure hold up other tabs or events.
                            let tx = tab_ops.entry(tab).or_insert_with(|| {
                                let (tx, mut rx) = mpsc::unbounded_channel();
                                let reg = Arc::clone(&registry);
                                let out_tx = internal_tx.clone();
                                tokio::spawn(async move {
                                    while let Some(op) = rx.recv().await {
                                        if let Err(message) = reg.send_typed_op_for(client, tab, op).await {
                                            let _ = out_tx.send(BridgeEvent::OpError { tab, message });
                                        }
                                    }
                                });
                                tx
                            });
                            let _ = tx.send(op);
                        }
                        BridgeCommand::PasteImage { tab } => {
                            let reg = Arc::clone(&registry);
                            let out_tx = internal_tx.clone();
                            tokio::task::spawn_blocking(move || {
                                let result = crate::desktop::clipboard_image().and_then(|image| {
                                    image.map(|png| reg.save_pasted_image_for(client, tab, &png)).transpose()
                                });
                                let _ = out_tx.send(BridgeEvent::ImagePasted { tab, result });
                            });
                        }
                        BridgeCommand::EditMcp { tab, id } => {
                            let reg = Arc::clone(&registry);
                            let out_tx = internal_tx.clone();
                            tokio::task::spawn_blocking(move || {
                                let result = reg.load_mcp_editor_for(client, tab, &id).map(Box::new);
                                let _ = out_tx.send(BridgeEvent::McpEditorLoaded { tab, id, result });
                            });
                        }
                        BridgeCommand::CloseTab { tab } => {
                            tab_ops.remove(&tab);
                            let reg = Arc::clone(&registry);
                            tokio::spawn(async move {
                                let _ = reg.close_for(client, tab).await;
                            });
                        }
                        BridgeCommand::ListFiles { tab, limit } => {
                            let reg = Arc::clone(&registry);
                            let out_tx = internal_tx.clone();
                            tokio::spawn(async move {
                                if let Ok(files) = reg.list_files_for(client, tab, limit).await {
                                    let _ = out_tx.send(BridgeEvent::FilesListed { tab, files });
                                }
                            });
                        }
                        BridgeCommand::ListSymbols { tab, path, query } => {
                            let reg = Arc::clone(&registry);
                            let out_tx = internal_tx.clone();
                            tokio::spawn(async move {
                                if let Ok(symbols) =
                                    reg.list_symbols_for(client, tab, path.clone(), query, 50).await
                                {
                                    let _ = out_tx.send(BridgeEvent::SymbolsListed {
                                        tab,
                                        path,
                                        symbols,
                                    });
                                }
                            });
                        }
                        BridgeCommand::SaveOpenTabs { tabs } => {
                            let _ = registry.save_open_tabs_for(client, &tabs);
                        }
                        BridgeCommand::RefreshRecent => {
                            let _ = internal_tx.send(BridgeEvent::RecentFolders(
                                registry.recent_folders(16),
                            ));
                        }
                        BridgeCommand::RevealPath {
                            tab,
                            path,
                            open_file,
                        } => {
                            let reg = Arc::clone(&registry);
                            let out_tx = internal_tx.clone();
                            tokio::task::spawn_blocking(move || {
                                let path = Path::new(&path);
                                let target = if open_file {
                                    path
                                } else {
                                    path.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."))
                                };
                                match reg.resolve_workspace_path_for(client, tab, target) {
                                    Ok(target) => {
                                        if let Err(e) = open::that_detached(&target) {
                                            let _ = out_tx.send(BridgeEvent::OpError {
                                                tab,
                                                message: format!("Could not open path: {e}"),
                                            });
                                        }
                                    }
                                    Err(message) => {
                                        let _ = out_tx.send(BridgeEvent::OpError { tab, message });
                                    }
                                }
                            });
                        }
                        BridgeCommand::ShutdownAll => {
                            let (done_tx, done_rx) = oneshot::channel();
                            let reg = Arc::clone(&registry);
                            tokio::spawn(async move {
                                reg.close_all().await;
                                let _ = done_tx.send(());
                            });
                            let _ = done_rx.await;
                            let _ = output.send(BridgeEvent::ShutdownFinished).await;
                            break;
                        }
                    }
                }
                else => break,
            }
        }

        registry.close_all().await;
    })
}

/// Safely open an `http://` or `https://` URL in the user's default browser.
pub fn open_external_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("refusing to open a non-http(s) URL".to_owned());
    }
    open::that_detached(url).map_err(|e| format!("could not open browser: {e}"))
}
