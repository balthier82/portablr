//! The Explore page: category sidebar, home page with featured apps and
//! per-category shelves, and a virtualised grid or list for browsing and
//! searching the whole catalog.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::context::{Context, spawn};
use super::details;
use super::tile::AppTile;
use crate::core::catalog::{AppEntry, CachedCatalog, Catalog, Origin, RemoteCatalog};
use crate::core::categories::Category;
use crate::core::i18n::{tr, trf};
use crate::core::settings::ViewMode;

#[derive(Default)]
struct Filter {
    section: Option<Category>,
    query: String,
}

pub struct ExplorePage {
    pub root: adw::OverlaySplitView,
    context: Rc<Context>,
    sidebar: gtk::ListBox,
    pages: gtk::Stack,
    error_page: adw::StatusPage,
    banner: adw::Banner,
    home: adw::Bin,
    results_title: gtk::Label,
    results_views: gtk::Stack,
    grid_toggle: gtk::ToggleButton,
    store: gio::ListStore,
    filter: gtk::CustomFilter,
    filtered: gtk::FilterListModel,
    state: Rc<RefCell<Filter>>,
    catalog: RefCell<Option<Arc<Catalog>>>,
}

fn app_of(object: &glib::Object) -> Arc<AppEntry> {
    object
        .downcast_ref::<glib::BoxedAnyObject>()
        .expect("catalog items are boxed apps")
        .borrow::<Arc<AppEntry>>()
        .clone()
}

impl ExplorePage {
    pub fn new(context: &Rc<Context>) -> Rc<Self> {
        let state = Rc::new(RefCell::new(Filter::default()));
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let filter = {
            let state = state.clone();
            gtk::CustomFilter::new(move |object| {
                let state = state.borrow();
                let app = app_of(object);
                state.section.is_none_or(|s| app.in_section(s)) && app.matches(&state.query)
            })
        };
        let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
        let selection = gtk::NoSelection::new(Some(filtered.clone()));

        // --- sidebar ---
        let sidebar = gtk::ListBox::new();
        sidebar.add_css_class("navigation-sidebar");
        let sidebar_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&sidebar)
            .build();

        // --- loading and error pages ---
        let spinner = gtk::Spinner::new();
        spinner.set_spinning(true);
        spinner.set_size_request(32, 32);
        let loading = adw::StatusPage::builder()
            .title(tr("Loading the Catalog…"))
            .description(tr("Fetching the list of apps from AppImageHub"))
            .child(&spinner)
            .build();
        let retry = gtk::Button::with_label(tr("Try Again"));
        retry.add_css_class("pill");
        retry.add_css_class("suggested-action");
        retry.set_halign(gtk::Align::Center);
        let error_page = adw::StatusPage::builder()
            .icon_name("network-offline-symbolic")
            .title(tr("Could Not Load the Catalog"))
            .child(&retry)
            .build();

        // --- results: grid and list share one model ---
        let grid = gtk::GridView::new(Some(selection.clone()), Some(Self::factory(context, false)));
        grid.set_single_click_activate(true);
        grid.set_min_columns(1);
        grid.set_max_columns(4);
        grid.add_css_class("app-grid");
        let list = gtk::ListView::new(Some(selection), Some(Self::factory(context, true)));
        list.set_single_click_activate(true);
        list.add_css_class("app-list");
        let scrolled = |child: &gtk::Widget| {
            gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vexpand(true)
                .child(child)
                .build()
        };
        let no_results = adw::StatusPage::builder()
            .icon_name("edit-find-symbolic")
            .title(tr("No Results Found"))
            .description(tr("Try a different search or another category."))
            .build();
        let results_views = gtk::Stack::new();
        results_views.add_named(&scrolled(grid.upcast_ref()), Some("grid"));
        results_views.add_named(&scrolled(list.upcast_ref()), Some("list"));
        results_views.add_named(&no_results, Some("empty"));

        let results_title = gtk::Label::new(None);
        results_title.add_css_class("title-3");
        results_title.set_xalign(0.0);
        results_title.set_hexpand(true);
        results_title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let grid_toggle = gtk::ToggleButton::new();
        grid_toggle.set_icon_name("view-grid-symbolic");
        grid_toggle.set_tooltip_text(Some(tr("Grid")));
        let list_toggle = gtk::ToggleButton::new();
        list_toggle.set_icon_name("view-list-symbolic");
        list_toggle.set_tooltip_text(Some(tr("List")));
        list_toggle.set_group(Some(&grid_toggle));
        let toggles = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        toggles.add_css_class("linked");
        toggles.append(&grid_toggle);
        toggles.append(&list_toggle);
        let results_header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        results_header.add_css_class("results-header");
        results_header.append(&results_title);
        results_header.append(&toggles);
        let results = gtk::Box::new(gtk::Orientation::Vertical, 0);
        results.append(&results_header);
        results.append(&results_views);

        let home = adw::Bin::new();
        let pages = gtk::Stack::new();
        pages.set_transition_type(gtk::StackTransitionType::Crossfade);
        pages.set_vexpand(true);
        pages.add_named(&loading, Some("loading"));
        pages.add_named(&error_page, Some("error"));
        pages.add_named(&home, Some("home"));
        pages.add_named(&results, Some("results"));

        let banner = adw::Banner::new(tr("You are offline. Showing a saved copy of the catalog."));
        banner.set_button_label(Some(tr("Try Again")));
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&banner);
        content.append(&pages);

        let root = adw::OverlaySplitView::builder()
            .sidebar(&sidebar_scroll)
            .content(&content)
            .min_sidebar_width(220.0)
            .max_sidebar_width(280.0)
            .build();

        let page = Rc::new(Self {
            root,
            context: context.clone(),
            sidebar,
            pages,
            error_page,
            banner,
            home,
            results_title,
            results_views,
            grid_toggle: grid_toggle.clone(),
            store,
            filter,
            filtered,
            state,
            catalog: RefCell::default(),
        });

        // --- behaviour ---
        let open = |page: &Rc<Self>| {
            let weak = Rc::downgrade(page);
            move |position: u32| {
                if let Some(page) = weak.upgrade() {
                    if let Some(object) = page.filtered.item(position) {
                        details::open(&page.context, app_of(&object));
                    }
                }
            }
        };
        let open_grid = open(&page);
        grid.connect_activate(move |_, position| open_grid(position));
        let open_list = open(&page);
        list.connect_activate(move |_, position| open_list(position));

        let weak = Rc::downgrade(&page);
        retry.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.load(true);
            }
        });
        let weak = Rc::downgrade(&page);
        page.banner.connect_button_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.load(true);
            }
        });
        let weak = Rc::downgrade(&page);
        page.sidebar.connect_row_activated(move |_, row| {
            if let Some(page) = weak.upgrade() {
                page.state.borrow_mut().section = Category::from_id(&row.widget_name());
                page.update_view();
                if page.root.is_collapsed() {
                    page.root.set_show_sidebar(false);
                }
            }
        });

        let view_mode = context.settings().view_mode;
        list_toggle.set_active(view_mode == ViewMode::List);
        grid_toggle.set_active(view_mode == ViewMode::Grid);
        let weak = Rc::downgrade(&page);
        grid_toggle.connect_toggled(move |toggle| {
            if let Some(page) = weak.upgrade() {
                let mode = if toggle.is_active() {
                    ViewMode::Grid
                } else {
                    ViewMode::List
                };
                page.context.update_settings(|s| s.view_mode = mode);
                page.update_view();
            }
        });

        page.load(false);
        page
    }

    fn factory(context: &Rc<Context>, compact: bool) -> gtk::SignalListItemFactory {
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
            let tile = AppTile::new();
            tile.set_compact(compact);
            if !compact {
                tile.add_css_class("card");
            }
            item.set_child(Some(&tile));
        });
        let textures = context.textures.clone();
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("list item");
            if let (Some(tile), Some(object)) =
                (item.child().and_downcast::<AppTile>(), item.item())
            {
                tile.bind(&app_of(&object), &textures);
            }
        });
        factory
    }

    /// Loads the catalog; `force` bypasses the local copy.
    pub fn load(self: &Rc<Self>, force: bool) {
        if self.catalog.borrow().is_none() {
            self.pages.set_visible_child_name("loading");
        }
        let weak = Rc::downgrade(self);
        spawn(
            async move { CachedCatalog::new(RemoteCatalog).load(force).await },
            move |result| {
                let Some(page) = weak.upgrade() else { return };
                match result {
                    Ok(catalog) => page.show_catalog(Arc::new(catalog)),
                    Err(error) if page.catalog.borrow().is_some() => {
                        page.context
                            .toast(&format!("{}: {error}", tr("Could not refresh the catalog")));
                    }
                    Err(error) => {
                        page.error_page
                            .set_description(Some(&glib::markup_escape_text(&error.to_string())));
                        page.pages.set_visible_child_name("error");
                    }
                }
            },
        );
    }

    fn show_catalog(self: &Rc<Self>, catalog: Arc<Catalog>) {
        self.banner
            .set_revealed(catalog.origin == Origin::StaleCache);
        let objects: Vec<glib::BoxedAnyObject> = catalog
            .apps
            .iter()
            .map(|a| glib::BoxedAnyObject::new(a.clone()))
            .collect();
        self.store.remove_all();
        self.store.extend_from_slice(&objects);
        self.build_sidebar(&catalog);
        self.home.set_child(Some(&self.build_home(&catalog)));
        self.catalog.replace(Some(catalog));
        self.update_view();
    }

    fn build_sidebar(&self, catalog: &Catalog) {
        let selected = self.state.borrow().section;
        self.sidebar.remove_all();
        let add = |id: &str, icon: &str, title: &str, count: Option<usize>| {
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            content.append(&gtk::Image::from_icon_name(icon));
            let label = gtk::Label::new(Some(title));
            label.set_xalign(0.0);
            label.set_hexpand(true);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            content.append(&label);
            if let Some(count) = count {
                let badge = gtk::Label::new(Some(&count.to_string()));
                badge.add_css_class("dim-label");
                badge.add_css_class("numeric");
                content.append(&badge);
            }
            let row = gtk::ListBoxRow::builder().child(&content).build();
            row.set_widget_name(id);
            self.sidebar.append(&row);
            row
        };
        let home = add(
            "home",
            "starred-symbolic",
            tr("Home"),
            Some(catalog.apps.len()),
        );
        let mut selected_row = home;
        for section in Category::ALL {
            let count = catalog.count_in(section);
            if count > 0 {
                let row = add(
                    section.id(),
                    section.icon_name(),
                    section.title(),
                    Some(count),
                );
                if selected == Some(section) {
                    selected_row = row;
                }
            }
        }
        self.sidebar.select_row(Some(&selected_row));
    }

    fn build_home(self: &Rc<Self>, catalog: &Catalog) -> gtk::Widget {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 30);
        column.add_css_class("home");

        let featured = catalog.featured(6);
        if !featured.is_empty() {
            let carousel = adw::Carousel::new();
            carousel.set_spacing(12);
            carousel.set_allow_scroll_wheel(false);
            for app in &featured {
                carousel.append(&self.banner_for(app));
            }
            let dots = adw::CarouselIndicatorDots::new();
            dots.set_carousel(Some(&carousel));
            let featured_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
            featured_box.append(&carousel);
            featured_box.append(&dots);
            column.append(&featured_box);
            autoplay(&carousel);
        }

        for section in Category::ALL {
            let picks = catalog.picks(section, 6);
            if picks.len() < 3 {
                continue;
            }
            let title = gtk::Label::new(Some(section.title()));
            title.add_css_class("title-3");
            title.set_xalign(0.0);
            title.set_hexpand(true);
            let see_all = gtk::Button::with_label(tr("See All"));
            see_all.add_css_class("flat");
            let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            header.append(&title);
            header.append(&see_all);

            let flow = gtk::FlowBox::builder()
                .homogeneous(true)
                .selection_mode(gtk::SelectionMode::None)
                .activate_on_single_click(true)
                .min_children_per_line(1)
                .max_children_per_line(3)
                .row_spacing(12)
                .column_spacing(12)
                .build();
            for app in &picks {
                let tile = AppTile::new();
                tile.add_css_class("card");
                tile.bind(app, &self.context.textures);
                flow.append(&tile);
            }
            let context = self.context.clone();
            flow.connect_child_activated(move |_, child| {
                if let Some(app) = picks.get(child.index() as usize) {
                    details::open(&context, app.clone());
                }
            });
            let weak = Rc::downgrade(self);
            see_all.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.select_section(Some(section));
                }
            });

            let shelf = gtk::Box::new(gtk::Orientation::Vertical, 12);
            shelf.append(&header);
            shelf.append(&flow);
            column.append(&shelf);
        }

        let clamp = adw::Clamp::builder()
            .maximum_size(1100)
            .child(&column)
            .build();
        gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&clamp)
            .build()
            .upcast()
    }

    fn banner_for(&self, app: &Arc<AppEntry>) -> gtk::Widget {
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.set_can_shrink(true);
        picture.set_hexpand(true);
        let overlay = gtk::Overlay::new();
        match app.screenshots.first() {
            Some(url) => {
                let weak = picture.downgrade();
                let weak_overlay = overlay.downgrade();
                self.context.textures.load(url, false, move |texture| {
                    match (weak.upgrade(), texture) {
                        (Some(picture), Some(texture)) => picture.set_paintable(Some(&texture)),
                        _ => {
                            if let Some(overlay) = weak_overlay.upgrade() {
                                overlay.add_css_class("no-screenshot");
                            }
                        }
                    }
                });
            }
            None => overlay.add_css_class("no-screenshot"),
        }

        let icon = gtk::Image::from_icon_name("application-x-executable");
        icon.set_pixel_size(72);
        icon.add_css_class("icon-dropshadow");
        if let Some(url) = &app.icon_url {
            let weak = icon.downgrade();
            self.context.textures.load(url, true, move |texture| {
                if let (Some(icon), Some(texture)) = (weak.upgrade(), texture) {
                    icon.set_paintable(Some(&texture));
                }
            });
        }
        let name = gtk::Label::new(Some(&app.name));
        name.add_css_class("title-1");
        name.set_xalign(0.0);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let summary = gtk::Label::new(Some(&app.summary));
        summary.set_xalign(0.0);
        summary.set_wrap(true);
        summary.set_lines(2);
        summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 4);
        text.set_valign(gtk::Align::Center);
        text.append(&name);
        text.append(&summary);
        let caption = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        caption.add_css_class("featured-caption");
        caption.set_valign(gtk::Align::End);
        caption.append(&icon);
        caption.append(&text);

        overlay.set_child(Some(&picture));
        overlay.add_overlay(&caption);

        let button = gtk::Button::builder().child(&overlay).hexpand(true).build();
        button.add_css_class("featured-banner");
        button.set_tooltip_text(Some(&app.name));
        let context = self.context.clone();
        let app = app.clone();
        button.connect_clicked(move |_| details::open(&context, app.clone()));
        button.upcast()
    }

    pub fn select_section(&self, section: Option<Category>) {
        let id = section.map(Category::id).unwrap_or("home");
        let mut index = 0;
        while let Some(row) = self.sidebar.row_at_index(index) {
            if row.widget_name() == id {
                self.sidebar.select_row(Some(&row));
                break;
            }
            index += 1;
        }
        self.state.borrow_mut().section = section;
        self.update_view();
    }

    pub fn set_query(&self, query: &str) {
        self.state.borrow_mut().query = query.trim().to_owned();
        self.update_view();
    }

    fn update_view(&self) {
        if self.catalog.borrow().is_none() {
            return;
        }
        let (section, query) = {
            let state = self.state.borrow();
            (state.section, state.query.clone())
        };
        if section.is_none() && query.is_empty() {
            self.pages.set_visible_child_name("home");
            return;
        }
        self.filter.changed(gtk::FilterChange::Different);
        let title = match (section, query.is_empty()) {
            (Some(section), true) => section.title().to_owned(),
            (_, false) => trf("Results for “{query}”", &[("query", &query)]),
            (None, true) => tr("All Apps").to_owned(),
        };
        self.results_title.set_text(&title);
        let view = if self.filtered.n_items() == 0 {
            "empty"
        } else if self.grid_toggle.is_active() {
            "grid"
        } else {
            "list"
        };
        self.results_views.set_visible_child_name(view);
        self.pages.set_visible_child_name("results");
    }
}

/// Moves the featured carousel forward every few seconds while it is shown.
fn autoplay(carousel: &adw::Carousel) {
    let weak = carousel.downgrade();
    glib::timeout_add_seconds_local(7, move || {
        let Some(carousel) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let pages = carousel.n_pages();
        if carousel.is_mapped() && pages > 1 {
            let next = (carousel.position().round() as u32 + 1) % pages;
            carousel.scroll_to(&carousel.nth_page(next), true);
        }
        glib::ControlFlow::Continue
    });
}
