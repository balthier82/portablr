//! Download queue (Observer pattern) and the Downloads page.
//!
//! `DownloadManager` owns the downloads and tells its subscribers whenever
//! one is added, changes state or is removed. The Downloads page, the badge
//! on the view switcher, desktop notifications and the library all listen
//! independently.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use adw::prelude::*;
use gtk::glib;

use super::context::Context;
use crate::core::download::{self, DownloadState};
use crate::core::i18n::{tr, trf};
use crate::core::integration::Targets;
use crate::core::library::format_size;
use crate::core::origins::{Origin, Origins};
use crate::core::updates::{self, UpdatePlan};
use crate::core::{launcher, runtime};

/// What a queue entry does once it runs.
#[derive(Clone)]
pub enum Job {
    /// A plain download; `origin` remembers the release for later updates.
    Fetch {
        url: String,
        dir: PathBuf,
        origin: Option<Origin>,
    },
    /// Replaces `old` with the version described by `plan`.
    Update {
        plan: UpdatePlan,
        old: PathBuf,
        targets: Targets,
    },
}

pub struct DownloadItem {
    pub id: u64,
    pub file_name: String,
    pub app_name: String,
    job: Job,
    pub state: RefCell<DownloadState>,
    cancel: RefCell<Arc<AtomicBool>>,
}

pub enum Event {
    Added(Rc<DownloadItem>),
    Changed(Rc<DownloadItem>),
    Removed(u64),
}

type Observer = Rc<dyn Fn(&Event)>;

#[derive(Default)]
pub struct DownloadManager {
    items: RefCell<Vec<Rc<DownloadItem>>>,
    observers: RefCell<Vec<Observer>>,
    next_id: Cell<u64>,
}

impl DownloadManager {
    pub fn subscribe(&self, observer: impl Fn(&Event) + 'static) {
        self.observers.borrow_mut().push(Rc::new(observer));
    }

    fn notify(&self, event: Event) {
        // Clone first: an observer may call back into the manager.
        let observers = self.observers.borrow().clone();
        for observer in observers {
            observer(&event);
        }
    }

    pub fn active_count(&self) -> usize {
        self.items
            .borrow()
            .iter()
            .filter(|i| i.state.borrow().is_active())
            .count()
    }

    pub fn start(
        self: &Rc<Self>,
        url: &str,
        file_name: &str,
        app_name: &str,
        dir: PathBuf,
        origin: Option<Origin>,
    ) {
        let job = Job::Fetch {
            url: url.to_owned(),
            dir,
            origin,
        };
        self.enqueue(job, file_name, app_name);
    }

    pub fn start_update(
        self: &Rc<Self>,
        plan: UpdatePlan,
        old: PathBuf,
        app_name: &str,
        targets: Targets,
    ) {
        let file_name = plan.file_name.clone();
        let job = Job::Update { plan, old, targets };
        self.enqueue(job, &file_name, app_name);
    }

    /// Whether an update of `path` is queued or running.
    pub fn is_updating(&self, path: &std::path::Path) -> bool {
        self.items.borrow().iter().any(|i| {
            matches!(&i.job, Job::Update { old, .. } if old == path) && i.state.borrow().is_active()
        })
    }

    fn enqueue(self: &Rc<Self>, job: Job, file_name: &str, app_name: &str) {
        let id = self.next_id.get() + 1;
        self.next_id.set(id);
        let item = Rc::new(DownloadItem {
            id,
            file_name: download::safe_file_name(file_name),
            app_name: app_name.to_owned(),
            job,
            state: RefCell::new(DownloadState::Queued),
            cancel: RefCell::new(Arc::new(AtomicBool::new(false))),
        });
        self.items.borrow_mut().insert(0, item.clone());
        self.notify(Event::Added(item.clone()));
        self.run(item);
    }

    fn run(self: &Rc<Self>, item: Rc<DownloadItem>) {
        let (sender, receiver) = async_channel::unbounded::<DownloadState>();
        let cancel = Arc::new(AtomicBool::new(false));
        item.cancel.replace(cancel.clone());
        let (job, name) = (item.job.clone(), item.file_name.clone());
        runtime::runtime().spawn(async move {
            let progress = sender.clone();
            let report = move |received, total| {
                let _ = progress.try_send(DownloadState::Running { received, total });
            };
            let result = match job {
                Job::Fetch { url, dir, origin } => {
                    let fetched = download::fetch_to_file(&url, &dir, &name, cancel, report).await;
                    if let (Ok(path), Some(mut origin)) = (&fetched, origin) {
                        origin.appimage = path.clone();
                        let _ = tokio::task::spawn_blocking(move || Origins::record(origin)).await;
                    }
                    fetched
                }
                Job::Update { plan, old, targets } => {
                    updates::install(plan, old, targets, cancel, report).await
                }
            };
            let last = match result {
                Ok(path) => DownloadState::Completed { path },
                Err(crate::core::error::Error::Cancelled) => DownloadState::Cancelled,
                Err(error) => DownloadState::Failed {
                    reason: error.to_string(),
                },
            };
            let _ = sender.send(last).await;
        });
        let manager = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(state) = receiver.recv().await {
                let Some(manager) = manager.upgrade() else {
                    break;
                };
                // A late progress report must not undo a cancellation.
                if matches!(*item.state.borrow(), DownloadState::Cancelled)
                    && matches!(state, DownloadState::Running { .. })
                {
                    continue;
                }
                item.state.replace(state);
                manager.notify(Event::Changed(item.clone()));
            }
        });
    }

    pub fn cancel(&self, id: u64) {
        if let Some(item) = self.find(id) {
            if item.state.borrow().is_active() {
                item.cancel.borrow().store(true, Ordering::Relaxed);
                item.state.replace(DownloadState::Cancelled);
                self.notify(Event::Changed(item));
            }
        }
    }

    pub fn retry(self: &Rc<Self>, id: u64) {
        if let Some(item) = self.find(id) {
            if !item.state.borrow().is_active() {
                item.state.replace(DownloadState::Queued);
                self.notify(Event::Changed(item.clone()));
                self.run(item);
            }
        }
    }

    pub fn remove(&self, id: u64) {
        self.cancel(id);
        self.items.borrow_mut().retain(|i| i.id != id);
        self.notify(Event::Removed(id));
    }

    pub fn clear_finished(&self) {
        let finished: Vec<u64> = self
            .items
            .borrow()
            .iter()
            .filter(|i| !i.state.borrow().is_active())
            .map(|i| i.id)
            .collect();
        for id in finished {
            self.remove(id);
        }
    }

    fn find(&self, id: u64) -> Option<Rc<DownloadItem>> {
        self.items.borrow().iter().find(|i| i.id == id).cloned()
    }

    pub fn is_empty(&self) -> bool {
        self.items.borrow().is_empty()
    }
}

// ---------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------

struct Row {
    row: adw::ActionRow,
    progress: gtk::ProgressBar,
    run: gtk::Button,
    cancel: gtk::Button,
    retry: gtk::Button,
    remove: gtk::Button,
}

pub struct DownloadsPage {
    pub root: gtk::Stack,
    list: gtk::ListBox,
    rows: RefCell<HashMap<u64, Row>>,
    context: Rc<Context>,
}

impl DownloadsPage {
    pub fn new(context: &Rc<Context>) -> Rc<Self> {
        let empty = adw::StatusPage::builder()
            .icon_name("folder-download-symbolic")
            .title(tr("No Downloads"))
            .description(tr("AppImages you download from Explore appear here."))
            .build();

        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);

        let title = gtk::Label::new(Some(tr("Downloads")));
        title.add_css_class("title-4");
        title.set_xalign(0.0);
        title.set_hexpand(true);
        let clear = gtk::Button::with_label(tr("Clear Finished"));
        clear.add_css_class("flat");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        header.append(&title);
        header.append(&clear);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        content.set_margin_top(24);
        content.set_margin_bottom(24);
        content.set_margin_start(12);
        content.set_margin_end(12);
        content.append(&header);
        content.append(&list);
        let clamp = adw::Clamp::builder()
            .maximum_size(800)
            .child(&content)
            .build();
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&clamp)
            .build();

        let root = gtk::Stack::new();
        root.add_named(&empty, Some("empty"));
        root.add_named(&scrolled, Some("list"));

        let page = Rc::new(Self {
            root,
            list,
            rows: RefCell::default(),
            context: context.clone(),
        });
        let downloads = context.downloads.clone();
        clear.connect_clicked(move |_| downloads.clear_finished());

        // The manager keeps the page alive: nothing else holds on to it once
        // the window is built, and both live as long as the window.
        let observer = page.clone();
        context
            .downloads
            .subscribe(move |event| observer.handle(event));
        page
    }

    fn handle(&self, event: &Event) {
        match event {
            Event::Added(item) => {
                let row = self.create_row(item);
                self.list.prepend(&row.row);
                self.rows.borrow_mut().insert(item.id, row);
                self.update(item);
            }
            Event::Changed(item) => self.update(item),
            Event::Removed(id) => {
                if let Some(row) = self.rows.borrow_mut().remove(id) {
                    self.list.remove(&row.row);
                }
            }
        }
        self.root
            .set_visible_child_name(if self.context.downloads.is_empty() {
                "empty"
            } else {
                "list"
            });
    }

    fn create_row(&self, item: &Rc<DownloadItem>) -> Row {
        let row = adw::ActionRow::builder()
            .title(&item.app_name)
            .use_markup(false)
            .build();
        row.set_tooltip_text(Some(&item.file_name));
        row.set_title_lines(1);
        let icon = gtk::Image::from_icon_name("application-x-executable");
        icon.set_pixel_size(32);
        row.add_prefix(&icon);

        let progress = gtk::ProgressBar::new();
        progress.set_valign(gtk::Align::Center);
        progress.set_width_request(120);

        let button = |icon: &str, tooltip: &str| {
            let b = gtk::Button::from_icon_name(icon);
            b.set_tooltip_text(Some(tooltip));
            b.set_valign(gtk::Align::Center);
            b.add_css_class("flat");
            b.add_css_class("circular");
            b
        };
        let run = button("media-playback-start-symbolic", tr("Run"));
        let cancel = button("process-stop-symbolic", tr("Cancel"));
        let retry = button("view-refresh-symbolic", tr("Try Again"));
        let remove = button("window-close-symbolic", tr("Remove from List"));
        for widget in [
            progress.upcast_ref::<gtk::Widget>(),
            run.upcast_ref(),
            retry.upcast_ref(),
            cancel.upcast_ref(),
            remove.upcast_ref(),
        ] {
            row.add_suffix(widget);
        }

        let id = item.id;
        let manager = self.context.downloads.clone();
        cancel.connect_clicked(move |_| manager.cancel(id));
        let manager = self.context.downloads.clone();
        retry.connect_clicked(move |_| manager.retry(id));
        let manager = self.context.downloads.clone();
        remove.connect_clicked(move |_| manager.remove(id));
        let context = self.context.clone();
        let weak_item = Rc::downgrade(item);
        run.connect_clicked(move |_| {
            let Some(item) = weak_item.upgrade() else {
                return;
            };
            if let DownloadState::Completed { path } = &*item.state.borrow() {
                launch(&context, path);
            }
        });
        Row {
            row,
            progress,
            run,
            cancel,
            retry,
            remove,
        }
    }

    fn update(&self, item: &DownloadItem) {
        let rows = self.rows.borrow();
        let Some(row) = rows.get(&item.id) else {
            return;
        };
        let state = item.state.borrow();
        let subtitle = match &*state {
            DownloadState::Queued => tr("Waiting…").to_owned(),
            DownloadState::Running {
                received,
                total: Some(total),
            } => trf(
                "{done} of {total}",
                &[
                    ("done", &format_size(*received)),
                    ("total", &format_size(*total)),
                ],
            ),
            DownloadState::Running {
                received,
                total: None,
            } => format_size(*received),
            DownloadState::Completed { path } => {
                let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or_default();
                format!("{} · {}", tr("Completed"), format_size(size))
            }
            DownloadState::Failed { reason } => format!("{}: {reason}", tr("Failed")),
            DownloadState::Cancelled => tr("Cancelled").to_owned(),
        };
        row.row.set_subtitle(&subtitle);
        let active = state.is_active();
        row.progress.set_visible(active);
        match state.fraction() {
            Some(fraction) => row.progress.set_fraction(fraction),
            None if active => row.progress.pulse(),
            None => {}
        }
        row.cancel.set_visible(active);
        row.run
            .set_visible(matches!(*state, DownloadState::Completed { .. }));
        row.retry.set_visible(matches!(
            *state,
            DownloadState::Failed { .. } | DownloadState::Cancelled
        ));
        row.remove.set_visible(!active);
    }
}

/// Starts an AppImage with the user's portable-mode preferences.
pub fn launch(context: &Context, path: &std::path::Path) {
    let settings = context.settings();
    let options = launcher::LaunchOptions {
        portable_home: settings.portable_home,
        portable_config: settings.portable_config,
    };
    match launcher::launch(path, options) {
        Ok(()) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            context.toast(&trf("Starting “{name}”…", &[("name", &name)]));
        }
        Err(error) => context.toast(&format!("{}: {error}", tr("Could not start the AppImage"))),
    }
}
