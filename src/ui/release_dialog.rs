//! Dialog to choose which release and which AppImage files to download.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use gtk::glib;

use super::context::{Context, spawn};
use crate::core::arch::Arch;
use crate::core::catalog::AppEntry;
use crate::core::i18n::{tr, trf};
use crate::core::library::format_size;
use crate::core::origins::Origin;
use crate::core::releases::{self, Asset, Release};

struct State {
    releases: Vec<Release>,
    /// Asset check buttons of the visible release.
    checks: Vec<(gtk::CheckButton, Asset)>,
    /// Index of the visible release.
    shown: usize,
}

pub fn present(context: &Rc<Context>, app: Arc<AppEntry>) {
    let Some(source) = releases::source_for(&app) else {
        return;
    };
    let dialog = adw::Dialog::builder()
        .title(trf("Download {app}", &[("app", &app.name)]))
        .content_width(560)
        .content_height(600)
        .build();

    let spinner = gtk::Spinner::new();
    spinner.set_spinning(true);
    spinner.set_size_request(32, 32);
    spinner.set_halign(gtk::Align::Center);
    spinner.set_valign(gtk::Align::Center);

    let open_page = gtk::Button::with_label(tr("Open Download Page"));
    open_page.add_css_class("pill");
    open_page.set_halign(gtk::Align::Center);
    let error = adw::StatusPage::builder()
        .icon_name("dialog-warning-symbolic")
        .title(tr("No AppImages Found"))
        .child(&open_page)
        .build();
    error.add_css_class("compact");

    let version_row = adw::ComboRow::builder().title(tr("Version")).build();
    let version_group = adw::PreferencesGroup::new();
    version_group.set_description(Some(&trf(
        "Published on {forge}",
        &[("forge", source.forge())],
    )));
    version_group.add(&version_row);
    let files_group = adw::PreferencesGroup::new();
    files_group.set_title(tr("Files"));
    files_group.set_description(Some(&trf(
        "This device uses the {arch} architecture.",
        &[("arch", &Arch::host().to_string())],
    )));
    let page = adw::PreferencesPage::new();
    page.add(&version_group);
    page.add(&files_group);

    let stack = gtk::Stack::new();
    stack.add_named(&spinner, Some("loading"));
    stack.add_named(&error, Some("error"));
    stack.add_named(&page, Some("releases"));

    let download = gtk::Button::with_label(tr("Download"));
    download.add_css_class("pill");
    download.add_css_class("suggested-action");
    download.set_halign(gtk::Align::Center);
    download.set_margin_top(12);
    download.set_margin_bottom(12);
    download.set_sensitive(false);
    let bottom = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bottom.append(&download);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&stack));
    toolbar.add_bottom_bar(&bottom);
    toolbar.set_reveal_bottom_bars(false);
    dialog.set_child(Some(&toolbar));

    let state = Rc::new(RefCell::new(State {
        releases: Vec::new(),
        checks: Vec::new(),
        shown: 0,
    }));
    let source_link = source.link().to_owned();
    let download_page = app.download_page().or(app.homepage()).map(str::to_owned);
    {
        let context = context.clone();
        open_page.set_visible(download_page.is_some());
        open_page.connect_clicked(move |_| {
            if let Some(url) = &download_page {
                context.open_uri(url);
            }
        });
    }

    let refresh_download = {
        let state = state.clone();
        let download = download.clone();
        move || {
            let count = state
                .borrow()
                .checks
                .iter()
                .filter(|(c, _)| c.is_active())
                .count();
            download.set_sensitive(count > 0);
            download.set_label(&if count > 1 {
                trf("Download {count} Files", &[("count", &count.to_string())])
            } else {
                tr("Download").to_owned()
            });
        }
    };
    let refresh_download = Rc::new(refresh_download);

    let show_release = {
        let state = state.clone();
        let files_group = files_group.clone();
        let refresh_download = refresh_download.clone();
        Rc::new(move |index: usize| {
            for (check, _) in state.borrow_mut().checks.drain(..) {
                if let Some(row) = check.ancestor(adw::ActionRow::static_type()) {
                    files_group.remove(&row);
                }
            }
            let Some(release) = state.borrow().releases.get(index).cloned() else {
                return;
            };
            state.borrow_mut().shown = index;
            let recommended = release.recommended();
            let mut checks = Vec::new();
            for (position, asset) in release.assets.iter().enumerate() {
                let check = gtk::CheckButton::new();
                check.set_valign(gtk::Align::Center);
                check.set_active(Some(position) == recommended);
                let details = match asset.size {
                    Some(size) => format!("{} · {}", format_size(size), arch_label(asset.arch)),
                    None => arch_label(asset.arch),
                };
                let row = adw::ActionRow::builder()
                    .title(&asset.name)
                    .subtitle(details)
                    .use_markup(false)
                    .activatable_widget(&check)
                    .build();
                row.set_title_lines(2);
                row.add_prefix(&check);
                if Some(position) == recommended {
                    let badge = gtk::Label::new(Some(tr("Recommended")));
                    badge.add_css_class("badge-accent");
                    badge.set_valign(gtk::Align::Center);
                    row.add_suffix(&badge);
                }
                let refresh = refresh_download.clone();
                check.connect_toggled(move |_| refresh());
                files_group.add(&row);
                checks.push((check, asset.clone()));
            }
            state.borrow_mut().checks = checks;
            refresh_download();
        })
    };
    {
        let show_release = show_release.clone();
        version_row.connect_selected_notify(move |row| show_release(row.selected() as usize));
    }

    {
        let state = state.clone();
        let context = context.clone();
        let dialog = dialog.clone();
        let app = app.clone();
        download.connect_clicked(move |_| {
            let dir = context.settings().download_dir;
            let release = {
                let state = state.borrow();
                state.releases.get(state.shown).cloned()
            };
            let chosen: Vec<Asset> = state
                .borrow()
                .checks
                .iter()
                .filter(|(c, _)| c.is_active())
                .map(|(_, a)| a.clone())
                .collect();
            for asset in &chosen {
                let origin = release.as_ref().map(|release| Origin {
                    appimage: Default::default(),
                    source_url: source_link.clone(),
                    tag: release.tag.clone(),
                    asset_name: asset.name.clone(),
                    prerelease: release.prerelease,
                });
                context
                    .downloads
                    .start(&asset.url, &asset.name, &app.name, dir.clone(), origin);
            }
            dialog.close();
            let toast = adw::Toast::new(&trf("Downloading {app}…", &[("app", &app.name)]));
            toast.set_use_markup(false);
            toast.set_button_label(Some(tr("Show")));
            let target = context.clone();
            toast.connect_button_clicked(move |_| target.show_page("downloads"));
            context.toasts.add_toast(toast);
        });
    }

    let show_prereleases = context.settings().show_prereleases;
    let weak_dialog = dialog.downgrade();
    spawn(async move { source.releases().await }, move |result| {
        let Some(_dialog) = weak_dialog.upgrade() else {
            return;
        };
        match result {
            Ok(mut list) => {
                if !show_prereleases && list.iter().any(|r| !r.prerelease) {
                    list.retain(|r| !r.prerelease);
                }
                if list.is_empty() {
                    error.set_description(Some(tr(
                        "The project has not published any AppImage yet.",
                    )));
                    stack.set_visible_child_name("error");
                    return;
                }
                let labels: Vec<String> = list
                    .iter()
                    .map(|r| {
                        let mut label = r.title.clone();
                        if !r.tag.is_empty() && !r.title.contains(&r.tag) {
                            label.push_str(&format!(" ({})", r.tag));
                        }
                        if let Some(date) = &r.date {
                            label.push_str(&format!(" · {date}"));
                        }
                        if r.prerelease {
                            label.push_str(&format!(" · {}", tr("Pre-release")));
                        }
                        label
                    })
                    .collect();
                let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                state.borrow_mut().releases = list;
                version_row.set_model(Some(&gtk::StringList::new(&labels)));
                version_row.set_selected(0);
                show_release(0);
                stack.set_visible_child_name("releases");
                toolbar.set_reveal_bottom_bars(true);
            }
            Err(failure) => {
                error.set_title(tr("Could Not Load the Releases"));
                error.set_description(Some(&glib::markup_escape_text(&failure.to_string())));
                stack.set_visible_child_name("error");
            }
        }
    });

    dialog.present(Some(&context.window));
}

fn arch_label(arch: Arch) -> String {
    match arch {
        Arch::Unknown => tr("Unknown architecture").to_owned(),
        known => known.to_string(),
    }
}
