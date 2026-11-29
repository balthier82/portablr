//! The page that presents one app: header, screenshots, description and
//! catalog information.

use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;

use super::context::Context;
use super::release_dialog;
use crate::core::catalog::{AppEntry, LinkKind};
use crate::core::html;
use crate::core::i18n::tr;
use crate::core::releases;

pub fn open(context: &Rc<Context>, app: Arc<AppEntry>) {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 30);
    column.add_css_class("details");
    column.append(&header(context, &app));
    if !app.screenshots.is_empty() {
        column.append(&screenshots(context, &app));
    }
    column.append(&description(&app));
    column.append(&information(context, &app));

    let clamp = adw::Clamp::builder()
        .maximum_size(960)
        .child(&column)
        .build();
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .build();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&scrolled));
    let page = adw::NavigationPage::new(&toolbar, &app.name);
    context.navigation.push(&page);
}

fn header(context: &Rc<Context>, app: &Arc<AppEntry>) -> gtk::Widget {
    let icon = gtk::Image::from_icon_name("application-x-executable");
    icon.set_pixel_size(128);
    icon.add_css_class("icon-dropshadow");
    if let Some(url) = &app.icon_url {
        let weak = icon.downgrade();
        context.textures.load(url, true, move |texture| {
            if let (Some(icon), Some(texture)) = (weak.upgrade(), texture) {
                icon.set_paintable(Some(&texture));
            }
        });
    }

    let name = gtk::Label::new(Some(&app.name));
    name.add_css_class("title-1");
    name.set_xalign(0.0);
    name.set_wrap(true);

    let developer = gtk::Label::new(Some(&app.developer_names()));
    developer.add_css_class("dim-label");
    developer.set_xalign(0.0);
    developer.set_wrap(true);
    developer.set_visible(!app.authors.is_empty());

    let chips = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    for section in &app.sections {
        let chip = gtk::Label::new(Some(section.title()));
        chip.add_css_class("chip");
        chips.append(&chip);
    }

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    buttons.set_margin_top(6);
    if releases::source_for(app).is_some() {
        let download = gtk::Button::with_label(tr("Download"));
        download.add_css_class("pill");
        download.add_css_class("suggested-action");
        let context = context.clone();
        let app = app.clone();
        download.connect_clicked(move |_| release_dialog::present(&context, app.clone()));
        buttons.append(&download);
    } else if let Some(page) = app.download_page() {
        let download = gtk::Button::with_label(tr("Open Download Page"));
        download.add_css_class("pill");
        download.add_css_class("suggested-action");
        let context = context.clone();
        let page = page.to_owned();
        download.connect_clicked(move |_| context.open_uri(&page));
        buttons.append(&download);
    }
    if let Some(homepage) = app.homepage() {
        let website = gtk::Button::with_label(tr("Project Website"));
        website.add_css_class("pill");
        website.set_tooltip_text(Some(homepage));
        let context = context.clone();
        let homepage = homepage.to_owned();
        website.connect_clicked(move |_| context.open_uri(&homepage));
        buttons.append(&website);
    }

    let text = gtk::Box::new(gtk::Orientation::Vertical, 6);
    text.set_valign(gtk::Align::Center);
    text.set_hexpand(true);
    text.append(&name);
    text.append(&developer);
    text.append(&chips);
    text.append(&buttons);

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    row.append(&icon);
    row.append(&text);
    row.upcast()
}

fn screenshots(context: &Rc<Context>, app: &AppEntry) -> gtk::Widget {
    let carousel = adw::Carousel::new();
    carousel.set_spacing(12);
    carousel.set_height_request(380);
    carousel.set_allow_scroll_wheel(false);
    for url in &app.screenshots {
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_can_shrink(true);
        picture.set_hexpand(true);
        picture.add_css_class("screenshot");
        let weak = picture.downgrade();
        context.textures.load(url, false, move |texture| {
            if let (Some(picture), Some(texture)) = (weak.upgrade(), texture) {
                picture.set_paintable(Some(&texture));
            }
        });
        carousel.append(&picture);
    }

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&carousel));
    if app.screenshots.len() > 1 {
        for (icon, align, step) in [
            ("go-previous-symbolic", gtk::Align::Start, -1i32),
            ("go-next-symbolic", gtk::Align::End, 1),
        ] {
            let button = gtk::Button::from_icon_name(icon);
            button.add_css_class("circular");
            button.add_css_class("osd");
            button.set_halign(align);
            button.set_valign(gtk::Align::Center);
            button.set_margin_start(12);
            button.set_margin_end(12);
            button.set_tooltip_text(Some(if step < 0 { tr("Previous") } else { tr("Next") }));
            let weak = carousel.downgrade();
            button.connect_clicked(move |_| {
                let Some(carousel) = weak.upgrade() else {
                    return;
                };
                let pages = carousel.n_pages() as i32;
                let next = (carousel.position().round() as i32 + step).rem_euclid(pages);
                carousel.scroll_to(&carousel.nth_page(next as u32), true);
            });
            overlay.add_overlay(&button);
        }
    }

    let dots = adw::CarouselIndicatorDots::new();
    dots.set_carousel(Some(&carousel));
    let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
    column.append(&overlay);
    column.append(&dots);
    column.upcast()
}

fn description(app: &AppEntry) -> gtk::Widget {
    let label = gtk::Label::new(None);
    label.set_wrap(true);
    label.set_xalign(0.0);
    label.set_selectable(true);
    label.add_css_class("body");
    match &app.description_html {
        Some(source) => {
            let markup = html::to_pango(source);
            if gtk::pango::parse_markup(&markup, '\0').is_ok() {
                label.set_markup(&markup);
            } else {
                label.set_text(&html::summary(source, usize::MAX));
            }
        }
        None => {
            label.set_text(tr("No description available."));
            label.add_css_class("dim-label");
        }
    }
    label.upcast()
}

fn information(context: &Rc<Context>, app: &AppEntry) -> gtk::Widget {
    let group = adw::PreferencesGroup::new();
    group.set_title(tr("Information"));

    let plain_row = |title: &str, value: &str| {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(value)
            .use_markup(false)
            .build();
        row.add_css_class("property");
        row.set_subtitle_selectable(true);
        row
    };
    let link_row = |title: &str, subtitle: &str, url: &str| {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(subtitle)
            .use_markup(false)
            .activatable(true)
            .build();
        row.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
        row.set_tooltip_text(Some(url));
        let context = context.clone();
        let url = url.to_owned();
        row.connect_activated(move |_| context.open_uri(&url));
        row
    };

    group.add(&plain_row(
        tr("License"),
        app.license.as_deref().unwrap_or(tr("Unknown")),
    ));
    if !app.raw_categories.is_empty() {
        group.add(&plain_row(tr("Categories"), &app.raw_categories.join(", ")));
    }
    for author in &app.authors {
        match &author.url {
            Some(url) if url.starts_with("http") => {
                group.add(&link_row(tr("Developer"), &author.name, url))
            }
            _ => group.add(&plain_row(tr("Developer"), &author.name)),
        }
    }
    for link in &app.links {
        let title = match &link.kind {
            LinkKind::GitHub => "GitHub".to_owned(),
            LinkKind::GitLab => "GitLab".to_owned(),
            LinkKind::Codeberg => "Codeberg".to_owned(),
            LinkKind::Download | LinkKind::Install => tr("Download Page").to_owned(),
            LinkKind::Other(name) => name.clone(),
        };
        group.add(&link_row(&title, &link.url, &link.url));
    }
    group.upcast()
}
