//! Draw only the page the host requests. Create and use a book on its worker thread.
pub use hayro::RenderCache;
use hayro::{
    PixmapSettings, RenderSettings, hayro_interpret::InterpreterSettings, hayro_syntax::Pdf,
    render, vello_cpu::color::palette::css::WHITE,
};
use std::sync::Arc;

pub struct Book {
    pdf: Pdf,
    settings: InterpreterSettings,
    pub sizes: Vec<(f32, f32)>,
}

pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Book {
    pub fn open(bytes: Vec<u8>) -> Result<Self, String> {
        let pdf = Pdf::new(Arc::new(bytes)).map_err(|e| format!("Could not open PDF ({e:?})"))?;
        let sizes: Vec<_> = pdf
            .pages()
            .iter()
            .map(|page| page.render_dimensions())
            .collect();
        if sizes.is_empty() {
            return Err("This PDF has no pages".into());
        }
        Ok(Self {
            pdf,
            settings: InterpreterSettings::default(),
            sizes,
        })
    }

    pub fn page<'a>(&'a self, cache: &RenderCache<'a>, index: usize, width: u32) -> Option<Raster> {
        let &(w, h) = self.sizes.get(index)?;
        if !(w > 0. && h > 0. && w.is_finite() && h.is_finite()) {
            return None;
        }
        let zoom = (width.min(4096) as f32 / w).min(8192. / h);
        let pixmap = render(
            self.pdf.pages().get(index)?,
            cache,
            &self.settings,
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: zoom,
                y_scale: zoom,
                bg_color: WHITE,
            },
        );
        let mut bgra = pixmap.data_as_u8_slice().to_vec();
        for p in bgra.chunks_exact_mut(4) {
            p.swap(0, 2)
        }
        Some(Raster {
            width: pixmap.width() as u32,
            height: pixmap.height() as u32,
            bgra,
        })
    }
}
