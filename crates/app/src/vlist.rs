//! Virtualised list: a scrollable that builds only the rows in view.
//!
//! Rows have a fixed height (`row_h`), so the visible range follows directly
//! from the scroll offset: rows above and below are replaced by two spacers
//! of the right height. A 5 000-row list costs the same per frame as a
//! 30-row one: `view` builds ~`viewport / row_h + 2 * OVERSCAN` rows.
//!
//! Usage: keep a [`Scroll`] in the app state, update it from the
//! `on_scroll` message, and call [`view`] with the items.

use iced::widget::scrollable::Viewport;
use iced::widget::{Column, Id, Space, container, scrollable};
use iced::{Element, Length};

/// Extra rows built above and below the viewport (smooth fast scrolling).
pub const OVERSCAN: usize = 6;

/// Scroll position of one list (what `view` needs to pick the visible rows).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Scroll {
    pub offset_y: f32,
    pub viewport_h: f32,
}

impl Scroll {
    pub fn from_viewport(v: &Viewport) -> Self {
        Self {
            offset_y: v.absolute_offset().y,
            viewport_h: v.bounds().height,
        }
    }
}

/// Half-open range of row indices to build.
pub fn visible_range(total: usize, row_h: f32, s: Scroll) -> std::ops::Range<usize> {
    if total == 0 || row_h <= 0.0 {
        return 0..0;
    }
    // Before the first on_scroll we do not know the viewport: assume a tall one.
    let vh = if s.viewport_h > 0.0 {
        s.viewport_h
    } else {
        1600.0
    };
    let first = ((s.offset_y.max(0.0) / row_h) as usize).saturating_sub(OVERSCAN);
    let last = (((s.offset_y.max(0.0) + vh) / row_h).ceil() as usize + OVERSCAN).min(total);
    first.min(last)..last
}

/// Build the list. `row` renders one item; it is called only for visible rows.
pub fn view<'a, T, M: 'a>(
    id: Id,
    items: &'a [T],
    row_h: f32,
    scroll: Scroll,
    row: impl Fn(&'a T) -> Element<'a, M>,
    on_scroll: impl Fn(Viewport) -> M + 'a,
) -> Element<'a, M> {
    let r = visible_range(items.len(), row_h, scroll);
    let above = r.start as f32 * row_h;
    let below = (items.len() - r.end) as f32 * row_h;
    let mut col = Column::with_capacity(r.len() + 2).push(Space::new().height(above));
    for it in &items[r] {
        col = col.push(container(row(it)).height(row_h).width(Length::Fill));
    }
    col = col.push(Space::new().height(below));
    scrollable(col)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(3.0)
                .scroller_width(3.0)
                .spacing(2.0),
        ))
        .id(id)
        .on_scroll(on_scroll)
        .height(Length::Fill)
        .width(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_covers_viewport_plus_overscan() {
        let s = Scroll {
            offset_y: 0.0,
            viewport_h: 600.0,
        };
        assert_eq!(visible_range(5000, 60.0, s), 0..(10 + OVERSCAN));
        let s = Scroll {
            offset_y: 6000.0,
            viewport_h: 600.0,
        };
        assert_eq!(
            visible_range(5000, 60.0, s),
            (100 - OVERSCAN)..(110 + OVERSCAN)
        );
    }

    #[test]
    fn range_is_clamped() {
        let s = Scroll {
            offset_y: 1e9,
            viewport_h: 600.0,
        };
        let r = visible_range(50, 60.0, s);
        assert!(r.start <= r.end && r.end == 50);
        assert_eq!(visible_range(0, 60.0, s), 0..0);
        // Overscrolled past the end: empty but valid.
        assert!(
            visible_range(
                10,
                60.0,
                Scroll {
                    offset_y: 1e6,
                    viewport_h: 10.0
                }
            )
            .is_empty()
        );
    }

    #[test]
    fn rows_built_is_independent_of_total() {
        let s = Scroll {
            offset_y: 120_000.0,
            viewport_h: 800.0,
        };
        let bound = (800.0_f32 / 56.0).ceil() as usize + 1 + 2 * OVERSCAN;
        for total in [3_000, 5_000, 50_000] {
            let n = visible_range(total, 56.0, s).len();
            assert!(
                n > 0 && n <= bound,
                "total {total}: built {n} rows, bound {bound}"
            );
        }
    }
}
