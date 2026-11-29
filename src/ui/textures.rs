//! Remote images as GDK textures.
//!
//! Icons are shared by many widgets (grid tiles, home shelves, the details
//! page), so each one is decoded once and kept in memory (Flyweight pattern).
//! Large screenshots are decoded on demand and not kept.

use std::cell::RefCell;
use std::collections::HashMap;

use gtk::{gdk, glib};

use super::context::spawn;
use crate::core::cache;

type Callback = Box<dyn FnOnce(Option<gdk::Texture>)>;

#[derive(Default)]
pub struct TextureCache {
    memory: RefCell<HashMap<String, gdk::Texture>>,
    pending: RefCell<HashMap<String, Vec<Callback>>>,
}

enum Decoded {
    /// PNG, JPEG, … decoded by GDK.
    Encoded(Vec<u8>),
    /// SVG rasterised on the worker thread.
    Rgba {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
}

impl TextureCache {
    /// Loads the texture for `url`. `keep` stores it for reuse.
    pub fn load(
        self: &std::rc::Rc<Self>,
        url: &str,
        keep: bool,
        done: impl FnOnce(Option<gdk::Texture>) + 'static,
    ) {
        if let Some(texture) = self.memory.borrow().get(url) {
            done(Some(texture.clone()));
            return;
        }
        if let Some(waiting) = self.pending.borrow_mut().get_mut(url) {
            waiting.push(Box::new(done));
            return;
        }
        self.pending
            .borrow_mut()
            .insert(url.to_owned(), vec![Box::new(done)]);
        let this = self.clone();
        let key = url.to_owned();
        let target = if keep { 256 } else { 1600 };
        spawn(
            {
                let url = url.to_owned();
                async move {
                    let bytes = cache::image_bytes(&url).await.ok()?;
                    decode(bytes, target)
                }
            },
            move |decoded| {
                let texture = decoded.and_then(to_texture);
                if keep {
                    if let Some(texture) = &texture {
                        this.memory
                            .borrow_mut()
                            .insert(key.clone(), texture.clone());
                    }
                }
                let callbacks = this.pending.borrow_mut().remove(&key).unwrap_or_default();
                for callback in callbacks {
                    callback(texture.clone());
                }
            },
        );
    }
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(512)];
    head.windows(4).any(|w| w == b"<svg")
}

fn decode(bytes: Vec<u8>, target: u32) -> Option<Decoded> {
    if !looks_like_svg(&bytes) {
        return Some(Decoded::Encoded(bytes));
    }
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(&bytes, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let scale = (target as f32 / size.width().max(size.height())).min(8.0);
    let width = (size.width() * scale).ceil().max(1.0) as u32;
    let height = (size.height() * scale).ceil().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some(Decoded::Rgba {
        width,
        height,
        pixels: pixmap.take(),
    })
}

fn to_texture(decoded: Decoded) -> Option<gdk::Texture> {
    match decoded {
        Decoded::Encoded(bytes) => gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok(),
        Decoded::Rgba {
            width,
            height,
            pixels,
        } => Some(
            gdk::MemoryTexture::new(
                width as i32,
                height as i32,
                gdk::MemoryFormat::R8g8b8a8Premultiplied,
                &glib::Bytes::from_owned(pixels),
                width as usize * 4,
            )
            .into(),
        ),
    }
}
