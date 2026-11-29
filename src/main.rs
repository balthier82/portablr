//! Portablr: a GNOME app to browse, download and manage AppImages from the
//! AppImageHub catalog.

mod config;
mod core;
mod ui;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::config::{APP_ID, APP_NAME, RESOURCE_PATH};
use crate::core::{i18n, settings::Settings};

fn main() -> glib::ExitCode {
    // Answered before touching the display: the AppImage launcher runs
    // `portablr --version` to check that the host libraries are usable.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("{APP_NAME} {}", config::VERSION);
        return glib::ExitCode::SUCCESS;
    }
    gio::resources_register_include!("portablr.gresource").expect("bundled resources must load");
    i18n::init(Settings::load().language.as_deref());
    glib::set_application_name(APP_NAME);
    glib::set_prgname(Some(APP_ID));

    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| {
        let display = gdk::Display::default().expect("a display is required");
        let provider = gtk::CssProvider::new();
        provider.load_from_resource(&format!("{RESOURCE_PATH}/style.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        gtk::IconTheme::for_display(&display).add_resource_path(&format!("{RESOURCE_PATH}/icons"));
        gtk::Window::set_default_icon_name(APP_ID);
        if i18n::is_rtl() {
            gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
        }
    });
    app.connect_activate(|app| match app.active_window() {
        Some(window) => window.present(),
        None => ui::window::build(app),
    });
    app.run()
}
