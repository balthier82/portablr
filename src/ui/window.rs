//! Builds the main window and wires the pages together.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::context::Context;
use super::downloads::{DownloadsPage, Event};
use super::explore::ExplorePage;
use super::library::LibraryPage;
use super::preferences;
use crate::config::{APP_ID, APP_NAME, REPOSITORY, VERSION};
use crate::core::download::DownloadState;
use crate::core::i18n::{tr, trf};
use crate::core::window_state::WindowState;

pub fn build(app: &adw::Application) {
    let geometry = WindowState::load();
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(APP_NAME)
        .icon_name(APP_ID)
        .default_width(geometry.width)
        .default_height(geometry.height)
        .maximized(geometry.maximized)
        .width_request(360)
        .height_request(420)
        .build();
    window.connect_close_request(|window| {
        // The default size tracks the last unmaximized size, so it is the
        // right value to restore even when the window is closed maximized.
        let (width, height) = window.default_size();
        let state = WindowState {
            width,
            height,
            maximized: window.is_maximized(),
        };
        if let Err(error) = state.save() {
            glib::g_warning!("portablr", "cannot save the window size: {error}");
        }
        glib::Propagation::Proceed
    });
    let context = Context::new(app, &window);

    let explore = ExplorePage::new(&context);
    let library = LibraryPage::new(&context);
    let downloads = DownloadsPage::new(&context);

    let stack = &context.stack;
    stack.add_titled_with_icon(
        &explore.root,
        Some("explore"),
        tr("Explore"),
        "system-search-symbolic",
    );
    stack.add_titled_with_icon(
        &library.root,
        Some("library"),
        tr("Library"),
        "view-app-grid-symbolic",
    );
    let downloads_page = stack.add_titled_with_icon(
        &downloads.root,
        Some("downloads"),
        tr("Downloads"),
        "folder-download-symbolic",
    );

    // --- header bar ---
    let sidebar_toggle = gtk::ToggleButton::new();
    sidebar_toggle.set_icon_name("sidebar-show-symbolic");
    sidebar_toggle.set_tooltip_text(Some(tr("Show Categories")));
    sidebar_toggle
        .bind_property("active", &explore.root, "show-sidebar")
        .bidirectional()
        .sync_create()
        .build();
    sidebar_toggle.set_active(true);

    let search_toggle = gtk::ToggleButton::new();
    search_toggle.set_icon_name("system-search-symbolic");
    search_toggle.set_tooltip_text(Some(tr("Search")));

    let menu = gio::Menu::new();
    let section = gio::Menu::new();
    section.append(Some(tr("Refresh Catalog")), Some("app.refresh"));
    menu.append_section(None, &section);
    let section = gio::Menu::new();
    section.append(Some(tr("Preferences")), Some("app.preferences"));
    section.append(
        Some(tr("Keyboard Shortcuts")),
        Some("win.show-help-overlay"),
    );
    section.append(
        Some(&trf("About {app}", &[("app", APP_NAME)])),
        Some("app.about"),
    );
    menu.append_section(None, &section);
    let menu_button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .primary(true)
        .tooltip_text(tr("Main Menu"))
        .build();

    let switcher = adw::ViewSwitcher::builder()
        .stack(stack)
        .policy(adw::ViewSwitcherPolicy::Wide)
        .build();
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&switcher));
    header.pack_start(&sidebar_toggle);
    header.pack_start(&search_toggle);
    header.pack_end(&menu_button);

    let search_entry = gtk::SearchEntry::new();
    search_entry.set_placeholder_text(Some(tr("Search apps")));
    search_entry.set_hexpand(true);
    let search_clamp = adw::Clamp::builder()
        .maximum_size(560)
        .child(&search_entry)
        .build();
    let search_bar = gtk::SearchBar::builder().child(&search_clamp).build();
    search_bar.connect_entry(&search_entry);
    search_bar.set_key_capture_widget(Some(&window));
    search_toggle
        .bind_property("active", &search_bar, "search-mode-enabled")
        .bidirectional()
        .sync_create()
        .build();

    let switcher_bar = adw::ViewSwitcherBar::builder().stack(stack).build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.add_top_bar(&search_bar);
    toolbar.set_content(Some(stack));
    toolbar.add_bottom_bar(&switcher_bar);

    let main_page = adw::NavigationPage::builder()
        .child(&toolbar)
        .title(APP_NAME)
        .tag("main")
        .build();
    context.navigation.add(&main_page);
    context.toasts.set_child(Some(&context.navigation));
    window.set_content(Some(&context.toasts));

    // --- adaptive layout ---
    let narrow = adw::Breakpoint::new(
        adw::BreakpointCondition::parse("max-width: 720sp").expect("valid condition"),
    );
    narrow.add_setter(&switcher_bar, "reveal", Some(&true.to_value()));
    narrow.add_setter(
        &header,
        "title-widget",
        Some(&None::<gtk::Widget>.to_value()),
    );
    narrow.add_setter(&explore.root, "collapsed", Some(&true.to_value()));
    window.add_breakpoint(narrow);

    // --- search ---
    {
        let explore = explore.clone();
        let library = library.clone();
        let context = context.clone();
        search_entry.connect_search_changed(move |entry| {
            let query = entry.text();
            explore.set_query(&query);
            library.set_query(&query);
            if !query.is_empty()
                && context.stack.visible_child_name().as_deref() == Some("downloads")
            {
                context.stack.set_visible_child_name("explore");
            }
        });
    }
    {
        let sidebar_toggle = sidebar_toggle.clone();
        stack.connect_visible_child_name_notify(move |stack| {
            sidebar_toggle.set_visible(stack.visible_child_name().as_deref() == Some("explore"));
        });
    }

    // --- downloads: badge, notifications, library refresh ---
    {
        let context_weak = Rc::downgrade(&context);
        context.downloads.subscribe(move |event| {
            let Some(context) = context_weak.upgrade() else {
                return;
            };
            let active = context.downloads.active_count() as u32;
            downloads_page.set_badge_number(active);
            downloads_page.set_needs_attention(active > 0);
            if let Event::Changed(item) = event {
                match &*item.state.borrow() {
                    DownloadState::Completed { .. } => {
                        notify(
                            &context,
                            item.id,
                            tr("Download Completed"),
                            &trf(
                                "{file} is ready in your library",
                                &[("file", &item.file_name)],
                            ),
                        );
                        context.library_changed();
                    }
                    DownloadState::Failed { reason } => {
                        notify(
                            &context,
                            item.id,
                            tr("Download Failed"),
                            &format!("{}: {reason}", item.file_name),
                        );
                    }
                    _ => {}
                }
            }
        });
    }

    install_actions(app, &window, &context, &explore, &search_toggle);
    window.set_help_overlay(Some(&shortcuts_window()));
    window.present();
}

fn notify(context: &Context, id: u64, title: &str, body: &str) {
    if context.window.is_active() {
        context.toast(body);
        return;
    }
    let notification = gio::Notification::new(title);
    notification.set_body(Some(body));
    context
        .app
        .send_notification(Some(&format!("download-{id}")), &notification);
}

fn install_actions(
    app: &adw::Application,
    window: &adw::ApplicationWindow,
    context: &Rc<Context>,
    explore: &Rc<ExplorePage>,
    search_toggle: &gtk::ToggleButton,
) {
    let action = |name: &str, accels: &[&str], callback: Box<dyn Fn()>| {
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(move |_, _| callback());
        app.add_action(&action);
        if !accels.is_empty() {
            app.set_accels_for_action(&format!("app.{name}"), accels);
        }
    };

    let target = context.clone();
    action(
        "preferences",
        &["<Control>comma"],
        Box::new(move || preferences::present(&target)),
    );
    let target = context.clone();
    action("about", &[], Box::new(move || about(&target)));
    let explore = explore.clone();
    action(
        "refresh",
        &["<Control>r", "F5"],
        Box::new(move || explore.load(true)),
    );
    let toggle = search_toggle.clone();
    action(
        "search",
        &["<Control>f"],
        Box::new(move || toggle.set_active(!toggle.is_active())),
    );
    let target = window.clone();
    action("quit", &["<Control>q"], Box::new(move || target.close()));
    let target = context.clone();
    action(
        "explore",
        &["<Alt>1"],
        Box::new(move || target.show_page("explore")),
    );
    let target = context.clone();
    action(
        "library",
        &["<Alt>2"],
        Box::new(move || target.show_page("library")),
    );
    let target = context.clone();
    action(
        "downloads",
        &["<Alt>3"],
        Box::new(move || target.show_page("downloads")),
    );
    app.set_accels_for_action("win.show-help-overlay", &["<Control>question"]);
}

fn shortcuts_window() -> gtk::ShortcutsWindow {
    let group = gtk::ShortcutsGroup::builder().title(tr("General")).build();
    for (accel, title) in [
        ("<Control>f", tr("Search")),
        ("<Control>r", tr("Refresh Catalog")),
        ("<Alt>1", tr("Explore")),
        ("<Alt>2", tr("Library")),
        ("<Alt>3", tr("Downloads")),
        ("<Control>comma", tr("Preferences")),
        ("<Control>question", tr("Keyboard Shortcuts")),
        ("<Control>q", tr("Quit")),
    ] {
        group.add_shortcut(
            &gtk::ShortcutsShortcut::builder()
                .accelerator(accel)
                .title(title)
                .build(),
        );
    }
    let section = gtk::ShortcutsSection::builder()
        .section_name("main")
        .build();
    section.add_group(&group);
    let window = gtk::ShortcutsWindow::builder().modal(true).build();
    window.add_section(&section);
    window
}

fn about(context: &Context) {
    let dialog = adw::AboutDialog::builder()
        .application_name(APP_NAME)
        .application_icon(APP_ID)
        .version(VERSION)
        .developer_name("balthier82")
        .developers(["balthier82"])
        .comments(tr(
            "Browse, download and manage AppImages from the AppImageHub catalog.",
        ))
        .website(REPOSITORY)
        .issue_url(format!("{REPOSITORY}/issues"))
        .license_type(gtk::License::Gpl30)
        .copyright("© 2026 balthier82")
        .build();
    dialog.add_credit_section(
        Some(tr("Developed with")),
        &["Claude by Anthropic https://www.anthropic.com"],
    );
    dialog.add_link(tr("AppImageHub"), "https://www.appimagehub.com");
    dialog.present(Some(&context.window));
}
