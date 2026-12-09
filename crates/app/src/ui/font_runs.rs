//! Body text keeps one face and weight across a line (v0.9.1 bug: in Quest,
//! parts of a line rendered bolder). Shapes lines with the app's own font
//! files only, the way the renderer does, and records the face of every
//! glyph.

#[cfg(test)]
mod tests {
    use crate::theme::{self, FONT_FILES, Kind};
    use cosmic_text::{
        Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Stretch, Style, Weight, fontdb,
    };
    use std::collections::BTreeSet;
    use std::sync::Arc;

    fn weight(f: iced::Font) -> u16 {
        use iced::font::Weight as W;
        match f.weight {
            W::Thin => 100,
            W::ExtraLight => 200,
            W::Light => 300,
            W::Normal => 400,
            W::Medium => 500,
            W::Semibold => 600,
            W::Bold => 700,
            W::ExtraBold => 800,
            W::Black => 900,
        }
    }

    fn system() -> FontSystem {
        let mut db = fontdb::Database::new();
        for f in FONT_FILES {
            db.load_font_source(fontdb::Source::Binary(Arc::new(f.to_vec())));
        }
        FontSystem::new_with_locale_and_db("en-US".into(), db)
    }

    /// (face family, face weight) of every glyph of `s` set in `font`.
    pub(super) fn faces(
        fs: &mut FontSystem,
        s: &str,
        font: iced::Font,
        shaping: Shaping,
    ) -> BTreeSet<(String, u16)> {
        let iced::font::Family::Name(name) = font.family else {
            panic!("named family expected")
        };
        let attrs = Attrs::new()
            .family(Family::Name(name))
            .weight(Weight(weight(font)))
            .stretch(Stretch::Normal)
            .style(Style::Normal);
        let mut b = Buffer::new(fs, Metrics::new(16.0, 22.0));
        b.set_size(fs, Some(4000.0), None);
        b.set_text(fs, s, &attrs, shaping, None);
        b.shape_until_scroll(fs, false);
        let mut out = BTreeSet::new();
        for run in b.layout_runs() {
            for g in run.glyphs {
                let face = fs.db().face(g.font_id).expect("face");
                out.insert((face.families[0].0.clone(), face.weight.0));
            }
        }
        out
    }

    const LINES: [&str; 4] = [
        "Decide on 90-day retention for raw telemetry",
        "Reply to Maya with the decision and the annex B sign-off",
        "Store review rejected the build: the account deletion link is missing from settings.",
        "App Store review: missing in-app account deletion…",
    ];

    #[test]
    fn a_body_line_is_one_face_and_weight() {
        let mut fs = system();
        theme::set_kind(Kind::Quest);
        for font in [
            theme::SANS.get(),
            theme::SANS_SEMIBOLD.get(),
            theme::SANS_BOLD.get(),
        ] {
            for shaping in [Shaping::Basic, Shaping::Advanced] {
                for l in LINES {
                    let f = faces(&mut fs, l, font, shaping);
                    assert_eq!(f.len(), 1, "{l:?} in {font:?} ({shaping:?}) uses {f:?}");
                    let (family, w) = f.into_iter().next().unwrap();
                    assert_eq!(family, "Alegreya");
                    assert_eq!(w, weight(font), "{l:?}");
                }
            }
        }
        theme::set_kind(Kind::Classic);
    }
}
