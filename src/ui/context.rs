//! State shared by every part of the interface.
//!
//! `Context` acts as a mediator: pages never talk to each other directly, they
//! publish changes here (settings, library contents) and subscribe to the
//! changes they care about.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::{gio, glib};

use super::downloads::DownloadManager;
use super::textures::TextureCache;
use crate::core::i18n::tr;
use crate::core::settings::{ColorScheme, Settings};

type Listener = Rc<dyn Fn()>;

pub struct Context {
    pub app: adw::Application,
    pub window: adw::ApplicationWindow,
    pub toasts: adw::ToastOverlay,
    pub navigation: adw::NavigationView,
    pub stack: adw::ViewStack,
    pub textures: Rc<TextureCache>,
    pub downloads: Rc<DownloadManager>,
    settings: RefCell<Settings>,
    settings_listeners: RefCell<Vec<Listener>>,
    library_listeners: RefCell<Vec<Listener>>,
}

impl Context {
    pub fn new(app: &adw::Application, window: &adw::ApplicationWindow) -> Rc<Self> {
        let context = Rc::new(Self {
            app: app.clone(),
            window: window.clone(),
            toasts: adw::ToastOverlay::new(),
            navigation: adw::NavigationView::new(),
            stack: adw::ViewStack::new(),
            textures: Rc::new(TextureCache::default()),
            downloads: Rc::new(DownloadManager::default()),
            settings: RefCell::new(Settings::load()),
            settings_listeners: RefCell::default(),
            library_listeners: RefCell::default(),
        });
        context.apply_color_scheme();
        context
    }

    pub fn settings(&self) -> Settings {
        self.settings.borrow().clone()
    }

    /// Changes, saves and broadcasts the settings.
    pub fn update_settings(&self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings.borrow_mut());
        if let Err(error) = self.settings.borrow().save() {
            self.toast(&format!(
                "{}: {error}",
                tr("Could not save the preferences")
            ));
        }
        self.apply_color_scheme();
        let listeners = self.settings_listeners.borrow().clone();
        for listener in listeners {
            listener();
        }
    }

    pub fn on_settings_changed(&self, listener: impl Fn() + 'static) {
        self.settings_listeners.borrow_mut().push(Rc::new(listener));
    }

    /// Something added, removed or changed AppImages in the library folder.
    pub fn library_changed(&self) {
        let listeners = self.library_listeners.borrow().clone();
        for listener in listeners {
            listener();
        }
    }

    pub fn on_library_changed(&self, listener: impl Fn() + 'static) {
        self.library_listeners.borrow_mut().push(Rc::new(listener));
    }

    fn apply_color_scheme(&self) {
        let scheme = match self.settings.borrow().color_scheme {
            ColorScheme::System => adw::ColorScheme::Default,
            ColorScheme::Light => adw::ColorScheme::ForceLight,
            ColorScheme::Dark => adw::ColorScheme::ForceDark,
        };
        adw::StyleManager::default().set_color_scheme(scheme);
    }

    pub fn toast(&self, text: &str) {
        let toast = adw::Toast::new(text);
        toast.set_use_markup(false);
        self.toasts.add_toast(toast);
    }

    pub fn open_uri(&self, uri: &str) {
        gtk::UriLauncher::new(uri).launch(Some(&self.window), gio::Cancellable::NONE, |_| {});
    }

    pub fn open_folder(&self, path: &std::path::Path) {
        let _ = std::fs::create_dir_all(path);
        let file = gio::File::for_path(path);
        gtk::FileLauncher::new(Some(&file)).launch(
            Some(&self.window),
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    pub fn show_page(&self, name: &str) {
        self.navigation.pop_to_tag("main");
        self.stack.set_visible_child_name(name);
    }
}

/// Runs blocking or async work on the worker runtime and hands the result
/// back to the GTK main loop.
pub fn spawn<T, F>(future: F, done: impl FnOnce(T) + 'static)
where
    T: Send + 'static,
    F: std::future::Future<Output = T> + Send + 'static,
{
    let handle = crate::core::runtime::runtime().spawn(future);
    glib::spawn_future_local(async move {
        match handle.await {
            Ok(value) => done(value),
            Err(error) => glib::g_critical!("portablr", "background task failed: {error}"),
        }
    });
}

pub fn spawn_blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    let handle = crate::core::runtime::runtime().spawn_blocking(work);
    glib::spawn_future_local(async move {
        match handle.await {
            Ok(value) => done(value),
            Err(error) => glib::g_critical!("portablr", "background task failed: {error}"),
        }
    });
}
