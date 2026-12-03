//! The preferences dialog.

use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::gio;

use super::context::Context;
use crate::core::cache;
use crate::core::i18n::{self, tr};
use crate::core::settings::{ColorScheme, Settings};

pub fn present(context: &Rc<Context>) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_search_enabled(false);
    let page = adw::PreferencesPage::builder()
        .title(tr("General"))
        .icon_name("preferences-system-symbolic")
        .build();
    dialog.add(&page);
    let settings = context.settings();

    // --- appearance ---
    let appearance = adw::PreferencesGroup::builder()
        .title(tr("Appearance"))
        .build();
    let style = adw::ComboRow::builder()
        .title(tr("Style"))
        .model(&gtk::StringList::new(&[
            tr("Follow System"),
            tr("Light"),
            tr("Dark"),
        ]))
        .build();
    style.set_selected(match settings.color_scheme {
        ColorScheme::System => 0,
        ColorScheme::Light => 1,
        ColorScheme::Dark => 2,
    });
    let target = context.clone();
    style.connect_selected_notify(move |row| {
        let scheme = match row.selected() {
            1 => ColorScheme::Light,
            2 => ColorScheme::Dark,
            _ => ColorScheme::System,
        };
        target.update_settings(|s| s.color_scheme = scheme);
    });
    appearance.add(&style);

    let mut names: Vec<&str> = vec![tr("System Language")];
    names.extend(i18n::LANGUAGES.iter().map(|(_, name)| *name));
    let language = adw::ComboRow::builder()
        .title(tr("Language"))
        .subtitle(tr("Takes effect after restarting Portablr"))
        .model(&gtk::StringList::new(&names))
        .enable_search(true)
        .build();
    let selected = settings
        .language
        .as_deref()
        .and_then(|code| i18n::LANGUAGES.iter().position(|(c, _)| *c == code))
        .map(|i| i as u32 + 1)
        .unwrap_or(0);
    language.set_selected(selected);
    let target = context.clone();
    language.connect_selected_notify(move |row| {
        let code = match row.selected() {
            0 => None,
            index => i18n::LANGUAGES
                .get(index as usize - 1)
                .map(|(c, _)| (*c).to_owned()),
        };
        target.update_settings(|s| s.language = code);
        target.toast(tr("Restart Portablr to use the new language"));
    });
    appearance.add(&language);
    page.add(&appearance);

    // --- folders ---
    let folders = adw::PreferencesGroup::builder()
        .title(tr("Folders"))
        .build();
    folders.add(&folder_row(
        context,
        tr("Downloads"),
        &settings.download_dir,
        |s, p| s.download_dir = p,
    ));
    folders.add(&folder_row(
        context,
        tr("App Menu Entries"),
        &settings.applications_dir,
        |s, p| s.applications_dir = p,
    ));
    folders.add(&folder_row(
        context,
        tr("Icons"),
        &settings.icons_dir,
        |s, p| s.icons_dir = p,
    ));
    page.add(&folders);

    // --- running ---
    let running = adw::PreferencesGroup::builder()
        .title(tr("Running AppImages"))
        .description(tr("Keep the files of each app in a folder next to its AppImage, for a truly portable setup."))
        .build();
    let home = adw::SwitchRow::builder()
        .title(tr("Portable Home Folder"))
        .subtitle(tr("Uses a “.home” folder next to the AppImage"))
        .active(settings.portable_home)
        .build();
    let target = context.clone();
    home.connect_active_notify(move |row| {
        let value = row.is_active();
        target.update_settings(|s| s.portable_home = value);
    });
    let config = adw::SwitchRow::builder()
        .title(tr("Portable Configuration Folder"))
        .subtitle(tr("Uses a “.config” folder next to the AppImage"))
        .active(settings.portable_config)
        .build();
    let target = context.clone();
    config.connect_active_notify(move |row| {
        let value = row.is_active();
        target.update_settings(|s| s.portable_config = value);
    });
    running.add(&home);
    running.add(&config);
    page.add(&running);

    // --- catalog ---
    let catalog = adw::PreferencesGroup::builder()
        .title(tr("Catalog"))
        .build();
    let prereleases = adw::SwitchRow::builder()
        .title(tr("Show Pre-releases"))
        .subtitle(tr("Offer beta and test versions when downloading"))
        .active(settings.show_prereleases)
        .build();
    let target = context.clone();
    prereleases.connect_active_notify(move |row| {
        let value = row.is_active();
        target.update_settings(|s| s.show_prereleases = value);
    });
    let updates = adw::SwitchRow::builder()
        .title(tr("Check for Updates Automatically"))
        .subtitle(tr(
            "Looks for new versions of your AppImages when Portablr starts",
        ))
        .active(settings.check_updates)
        .build();
    let target = context.clone();
    updates.connect_active_notify(move |row| {
        let value = row.is_active();
        target.update_settings(|s| s.check_updates = value);
    });
    let clear = gtk::Button::with_label(tr("Clear"));
    clear.set_valign(gtk::Align::Center);
    let cache_row = adw::ActionRow::builder()
        .title(tr("Cached Data"))
        .subtitle(tr("Saved catalog, icons and screenshots"))
        .build();
    cache_row.add_suffix(&clear);
    let target = context.clone();
    clear.connect_clicked(move |button| {
        match cache::clear() {
            Ok(()) => target.toast(tr("Cached data cleared")),
            Err(error) => target.toast(&format!("{error}")),
        }
        button.set_sensitive(false);
    });
    catalog.add(&prereleases);
    catalog.add(&updates);
    catalog.add(&cache_row);
    page.add(&catalog);

    // --- reset ---
    let reset_group = adw::PreferencesGroup::new();
    let reset = gtk::Button::with_label(tr("Restore Defaults"));
    reset.add_css_class("pill");
    reset.add_css_class("destructive-action");
    reset.set_halign(gtk::Align::Center);
    reset_group.add(&reset);
    page.add(&reset_group);
    let target = context.clone();
    let weak_dialog = dialog.downgrade();
    reset.connect_clicked(move |_| {
        target.update_settings(|s| *s = Settings::default());
        if let Some(dialog) = weak_dialog.upgrade() {
            dialog.close();
        }
        target.toast(tr("Preferences restored to their defaults"));
    });

    dialog.present(Some(&context.window));
}

fn folder_row(
    context: &Rc<Context>,
    title: &str,
    current: &std::path::Path,
    apply: fn(&mut Settings, PathBuf),
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(current.to_string_lossy())
        .use_markup(false)
        .activatable(true)
        .build();
    row.add_css_class("property");
    let button = gtk::Button::from_icon_name("folder-open-symbolic");
    button.set_valign(gtk::Align::Center);
    button.add_css_class("flat");
    button.set_tooltip_text(Some(tr("Choose Folder")));
    row.add_suffix(&button);
    row.set_activatable_widget(Some(&button));

    let context = context.clone();
    let weak_row = row.downgrade();
    let title = title.to_owned();
    button.connect_clicked(move |_| {
        let chooser = gtk::FileDialog::builder().title(&title).modal(true).build();
        let context = context.clone();
        let weak_row = weak_row.clone();
        chooser.select_folder(
            Some(&context.window.clone()),
            gio::Cancellable::NONE,
            move |result| {
                let Some(path) = result.ok().and_then(|f| f.path()) else {
                    return;
                };
                if let Some(row) = weak_row.upgrade() {
                    row.set_subtitle(&path.to_string_lossy());
                }
                context.update_settings(|s| apply(s, path));
            },
        );
    });
    row
}
