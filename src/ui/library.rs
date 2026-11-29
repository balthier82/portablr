//! The Library page: AppImages in the download folder, with run, app menu
//! integration and delete actions.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};

use super::context::{Context, spawn_blocking};
use super::downloads::launch;
use crate::core::i18n::{tr, trf};
use crate::core::integration::{self, Registry, Targets};
use crate::core::library::{self, InstalledApp, format_size};

pub struct LibraryPage {
    pub root: gtk::Stack,
    context: Rc<Context>,
    list: gtk::ListBox,
    folder_label: gtk::Label,
    empty: adw::StatusPage,
    apps: RefCell<Vec<InstalledApp>>,
    query: RefCell<String>,
    monitor: RefCell<Option<(PathBuf, gio::FileMonitor)>>,
    refresh_pending: RefCell<Option<glib::SourceId>>,
}

impl LibraryPage {
    pub fn new(context: &Rc<Context>) -> Rc<Self> {
        let explore = gtk::Button::with_label(tr("Explore Apps"));
        explore.add_css_class("pill");
        explore.add_css_class("suggested-action");
        explore.set_halign(gtk::Align::Center);
        let empty = adw::StatusPage::builder()
            .icon_name("view-app-grid-symbolic")
            .title(tr("No AppImages Yet"))
            .child(&explore)
            .build();

        let title = gtk::Label::new(Some(tr("Installed AppImages")));
        title.add_css_class("title-4");
        title.set_xalign(0.0);
        let folder_label = gtk::Label::new(None);
        folder_label.add_css_class("dim-label");
        folder_label.add_css_class("caption");
        folder_label.set_xalign(0.0);
        folder_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let titles = gtk::Box::new(gtk::Orientation::Vertical, 2);
        titles.set_hexpand(true);
        titles.append(&title);
        titles.append(&folder_label);
        let open_folder = gtk::Button::from_icon_name("folder-open-symbolic");
        open_folder.set_tooltip_text(Some(tr("Open Folder")));
        open_folder.add_css_class("flat");
        open_folder.set_valign(gtk::Align::Center);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        header.append(&titles);
        header.append(&open_folder);

        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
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
            context: context.clone(),
            list,
            folder_label,
            empty,
            apps: RefCell::default(),
            query: RefCell::default(),
            monitor: RefCell::default(),
            refresh_pending: RefCell::default(),
        });

        let target = context.clone();
        explore.connect_clicked(move |_| target.show_page("explore"));
        let target = context.clone();
        open_folder.connect_clicked(move |_| target.open_folder(&target.settings().download_dir));

        let weak = Rc::downgrade(&page);
        context.on_library_changed(move || {
            if let Some(page) = weak.upgrade() {
                page.schedule_refresh();
            }
        });
        let weak = Rc::downgrade(&page);
        context.on_settings_changed(move || {
            if let Some(page) = weak.upgrade() {
                page.watch_folder();
                page.schedule_refresh();
            }
        });
        page.watch_folder();
        page.refresh();
        page
    }

    pub fn set_query(self: &Rc<Self>, query: &str) {
        self.query.replace(query.trim().to_owned());
        self.rebuild();
    }

    /// Follows changes made to the folder by other programs.
    fn watch_folder(self: &Rc<Self>) {
        let dir = self.context.settings().download_dir;
        if self
            .monitor
            .borrow()
            .as_ref()
            .is_some_and(|(watched, _)| *watched == dir)
        {
            return;
        }
        let _ = std::fs::create_dir_all(&dir);
        let monitor = gio::File::for_path(&dir)
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
            .ok();
        if let Some(monitor) = &monitor {
            let weak = Rc::downgrade(self);
            monitor.connect_changed(move |_, _, _, _| {
                if let Some(page) = weak.upgrade() {
                    page.schedule_refresh();
                }
            });
        }
        self.monitor.replace(monitor.map(|m| (dir, m)));
    }

    /// Coalesces bursts of file events into one refresh.
    fn schedule_refresh(self: &Rc<Self>) {
        if let Some(source) = self.refresh_pending.take() {
            source.remove();
        }
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(Duration::from_millis(400), move || {
            if let Some(page) = weak.upgrade() {
                page.refresh_pending.replace(None);
                page.refresh();
            }
        });
        self.refresh_pending.replace(Some(source));
    }

    pub fn refresh(self: &Rc<Self>) {
        let dir = self.context.settings().download_dir;
        self.folder_label.set_text(&dir.to_string_lossy());
        self.empty
            .set_description(Some(&glib::markup_escape_text(&trf(
                "Downloaded apps appear here. Portablr looks for AppImages in {folder}.",
                &[("folder", &dir.to_string_lossy())],
            ))));
        let weak = Rc::downgrade(self);
        spawn_blocking(
            move || {
                let mut registry = Registry::load();
                let _ = registry.prune();
                library::scan(&dir, &registry)
            },
            move |apps| {
                if let Some(page) = weak.upgrade() {
                    page.apps.replace(apps);
                    page.rebuild();
                }
            },
        );
    }

    fn rebuild(self: &Rc<Self>) {
        self.list.remove_all();
        let query = self.query.borrow().clone();
        let apps = self.apps.borrow();
        let mut shown = 0;
        for app in apps.iter().filter(|a| a.matches(&query)) {
            self.list.append(&self.row_for(app));
            shown += 1;
        }
        self.root
            .set_visible_child_name(if apps.is_empty() { "empty" } else { "list" });
        if shown == 0 && !apps.is_empty() {
            let row = adw::ActionRow::builder()
                .title(tr("No Results Found"))
                .build();
            row.add_css_class("dim-label");
            self.list.append(&row);
        }
    }

    fn row_for(self: &Rc<Self>, app: &InstalledApp) -> adw::ActionRow {
        let mut subtitle = format_size(app.size);
        if app.integrated {
            subtitle.push_str(&format!(" · {}", tr("In the app menu")));
        }
        let row = adw::ActionRow::builder()
            .title(&app.display_name)
            .subtitle(subtitle)
            .use_markup(false)
            .activatable(true)
            .build();
        row.set_tooltip_text(Some(&app.path.to_string_lossy()));

        let icon = match &app.icon {
            Some(path) if path.extension().is_some_and(|e| e == "png" || e == "svg") => {
                gtk::Image::from_file(path)
            }
            _ => gtk::Image::from_icon_name("application-x-executable"),
        };
        icon.set_pixel_size(40);
        row.add_prefix(&icon);

        let button = |icon: &str, tooltip: &str| {
            let b = gtk::Button::from_icon_name(icon);
            b.set_tooltip_text(Some(tooltip));
            b.set_valign(gtk::Align::Center);
            b.add_css_class("flat");
            b.add_css_class("circular");
            b
        };
        let run = button("media-playback-start-symbolic", tr("Run"));
        let menu = if app.integrated {
            button("list-remove-symbolic", tr("Remove from App Menu"))
        } else {
            button("list-add-symbolic", tr("Add to App Menu"))
        };
        let delete = button("user-trash-symbolic", tr("Delete"));
        delete.add_css_class("error");
        row.add_suffix(&run);
        row.add_suffix(&menu);
        row.add_suffix(&delete);

        let context = self.context.clone();
        let path = app.path.clone();
        run.connect_clicked(move |_| launch(&context, &path));
        let context = self.context.clone();
        let path = app.path.clone();
        row.connect_activated(move |_| launch(&context, &path));

        let weak = Rc::downgrade(self);
        let path = app.path.clone();
        let name = app.display_name.clone();
        let integrated = app.integrated;
        let row_ref = row.downgrade();
        menu.connect_clicked(move |_| {
            if let (Some(page), Some(row)) = (weak.upgrade(), row_ref.upgrade()) {
                page.toggle_integration(&row, path.clone(), name.clone(), integrated);
            }
        });

        let weak = Rc::downgrade(self);
        let path = app.path.clone();
        let name = app.display_name.clone();
        delete.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.confirm_delete(path.clone(), name.clone());
            }
        });
        row
    }

    fn toggle_integration(
        self: &Rc<Self>,
        row: &adw::ActionRow,
        path: PathBuf,
        name: String,
        integrated: bool,
    ) {
        row.set_sensitive(false);
        let spinner = gtk::Spinner::new();
        spinner.set_spinning(true);
        row.add_suffix(&spinner);
        let settings = self.context.settings();
        let targets = Targets {
            applications_dir: settings.applications_dir,
            icons_dir: settings.icons_dir,
        };
        let weak = Rc::downgrade(self);
        spawn_blocking(
            move || {
                if integrated {
                    integration::disintegrate(&path)
                } else {
                    integration::integrate(&path, &targets).map(|_| ())
                }
            },
            move |result| {
                let Some(page) = weak.upgrade() else { return };
                match result {
                    Ok(()) if integrated => page.context.toast(&trf(
                        "“{name}” was removed from the app menu",
                        &[("name", &name)],
                    )),
                    Ok(()) => page.context.toast(&trf(
                        "“{name}” was added to the app menu",
                        &[("name", &name)],
                    )),
                    Err(error) => page
                        .context
                        .toast(&format!("{}: {error}", tr("Could not change the app menu"))),
                }
                page.refresh();
            },
        );
    }

    fn confirm_delete(self: &Rc<Self>, path: PathBuf, name: String) {
        let dialog = adw::AlertDialog::new(
            Some(&trf("Delete “{name}”?", &[("name", &name)])),
            Some(tr(
                "The AppImage will be permanently deleted and removed from the app menu.",
            )),
        );
        dialog.add_response("cancel", tr("Cancel"));
        dialog.add_response("delete", tr("Delete"));
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            if response != "delete" {
                return;
            }
            let Some(page) = weak.upgrade() else { return };
            let path = path.clone();
            let name = name.clone();
            let weak = Rc::downgrade(&page);
            spawn_blocking(
                move || integration::delete(&path),
                move |result| {
                    let Some(page) = weak.upgrade() else { return };
                    match result {
                        Ok(()) => page
                            .context
                            .toast(&trf("“{name}” was deleted", &[("name", &name)])),
                        Err(error) => page
                            .context
                            .toast(&format!("{}: {error}", tr("Could not delete the AppImage"))),
                    }
                    page.refresh();
                },
            );
        });
        dialog.present(Some(&self.context.window));
    }
}
