//! The tile that shows one app in grids, lists and home page shelves.

use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::glib;

use super::textures::TextureCache;
use crate::core::catalog::AppEntry;

mod imp {
    use std::cell::RefCell;

    use super::*;

    #[derive(Default)]
    pub struct AppTile {
        pub icon: gtk::Image,
        pub name: gtk::Label,
        pub summary: gtk::Label,
        /// The icon URL this tile currently waits for; recycled tiles must
        /// ignore textures that arrive for their previous app.
        pub icon_url: RefCell<Option<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AppTile {
        const NAME: &'static str = "PortablrAppTile";
        type Type = super::AppTile;
        type ParentType = gtk::Box;
    }

    impl ObjectImpl for AppTile {
        fn constructed(&self) {
            self.parent_constructed();
            let tile = self.obj();
            tile.set_orientation(gtk::Orientation::Horizontal);
            tile.set_spacing(14);
            tile.add_css_class("app-tile");

            self.icon.set_pixel_size(64);
            self.icon.add_css_class("icon-dropshadow");
            self.icon.set_valign(gtk::Align::Center);

            self.name.set_xalign(0.0);
            self.name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            self.name.add_css_class("heading");

            self.summary.set_xalign(0.0);
            self.summary.set_wrap(true);
            self.summary.set_lines(2);
            self.summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
            self.summary.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            self.summary.set_max_width_chars(36);
            self.summary.add_css_class("dim-label");
            self.summary.add_css_class("caption");

            let text = gtk::Box::new(gtk::Orientation::Vertical, 4);
            text.set_valign(gtk::Align::Center);
            text.set_hexpand(true);
            text.append(&self.name);
            text.append(&self.summary);

            tile.append(&self.icon);
            tile.append(&text);
        }
    }

    impl WidgetImpl for AppTile {}
    impl BoxImpl for AppTile {}
}

glib::wrapper! {
    pub struct AppTile(ObjectSubclass<imp::AppTile>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl Default for AppTile {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl AppTile {
    pub fn new() -> Self {
        Self::default()
    }

    /// Smaller icon for list rows.
    pub fn set_compact(&self, compact: bool) {
        self.imp()
            .icon
            .set_pixel_size(if compact { 48 } else { 64 });
        self.imp().summary.set_lines(if compact { 1 } else { 2 });
    }

    pub fn bind(&self, app: &Arc<AppEntry>, textures: &Rc<TextureCache>) {
        let imp = self.imp();
        imp.name.set_text(&app.name);
        imp.summary.set_text(&app.summary);
        imp.summary.set_visible(!app.summary.is_empty());
        self.set_tooltip_text(Some(&app.name));
        set_icon(
            &imp.icon,
            &imp.icon_url,
            app.icon_url.as_deref(),
            textures,
            self.downgrade(),
        );
    }
}

/// Shows the app icon at `url` in `image`, with a generic fallback.
pub fn set_icon(
    image: &gtk::Image,
    current: &std::cell::RefCell<Option<String>>,
    url: Option<&str>,
    textures: &Rc<TextureCache>,
    owner: glib::WeakRef<impl IsA<gtk::Widget>>,
) {
    image.set_icon_name(Some("application-x-executable"));
    current.replace(url.map(str::to_owned));
    let Some(url) = url else {
        return;
    };
    let image = image.downgrade();
    let wanted = url.to_owned();
    textures.load(url, true, move |texture| {
        let (Some(image), Some(owner)) = (image.upgrade(), owner.upgrade()) else {
            return;
        };
        let still_wanted = owner
            .upcast_ref::<gtk::Widget>()
            .downcast_ref::<AppTile>()
            .is_none_or(|tile| tile.imp().icon_url.borrow().as_deref() == Some(wanted.as_str()));
        if let (true, Some(texture)) = (still_wanted, texture) {
            image.set_paintable(Some(&texture));
        }
    });
}
