//! Deterministic browser chrome/content layout calculations.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutOptions {
    pub window_width: f32,
    pub window_height: f32,
    pub chrome_height: f32,
    pub tab_strip_height: f32,
    pub toolbar_height: f32,
    pub bookmarks_height: f32,
    pub sidebar_width: f32,
    pub sidebar_enabled: bool,
    pub split_ratio: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrowserLayout {
    pub tab_strip: Rect,
    pub toolbar: Rect,
    pub bookmarks: Rect,
    pub content: Rect,
    pub sidebar: Option<Rect>,
    pub main_view: Rect,
}

impl LayoutOptions {
    pub fn calculate(self) -> BrowserLayout {
        let width = finite_nonnegative(self.window_width);
        let height = finite_nonnegative(self.window_height);
        let chrome = finite_nonnegative(self.chrome_height).min(height);
        let tabs = finite_nonnegative(self.tab_strip_height).min(chrome);
        let toolbar = finite_nonnegative(self.toolbar_height).min(chrome - tabs);
        let bookmarks =
            finite_nonnegative(self.bookmarks_height).min((chrome - tabs - toolbar).max(0.0));
        let content_y = tabs + toolbar + bookmarks;
        let content_height = (height - content_y).max(0.0);
        let split = if self.split_ratio.is_finite() {
            self.split_ratio.clamp(0.2, 0.8)
        } else {
            0.5
        };
        let sidebar_width = if self.sidebar_enabled {
            finite_nonnegative(self.sidebar_width).min((width - 240.0).max(0.0))
        } else {
            0.0
        };
        let content_width = (width - sidebar_width).max(0.0);
        let left_width = (content_width * split).clamp(0.0, content_width);
        let main_view = Rect {
            x: 0.0,
            y: content_y,
            width: content_width,
            height: content_height,
        };
        let sidebar = self.sidebar_enabled.then_some(Rect {
            x: content_width,
            y: content_y,
            width: sidebar_width,
            height: content_height,
        });

        BrowserLayout {
            tab_strip: Rect {
                x: 0.0,
                y: 0.0,
                width,
                height: tabs,
            },
            toolbar: Rect {
                x: 0.0,
                y: tabs,
                width,
                height: toolbar,
            },
            bookmarks: Rect {
                x: 0.0,
                y: tabs + toolbar,
                width,
                height: bookmarks,
            },
            content: Rect {
                x: 0.0,
                y: content_y,
                width: content_width,
                height: content_height,
            },
            sidebar,
            main_view: Rect {
                x: 0.0,
                y: content_y,
                width: left_width,
                height: content_height,
            },
        }
    }
}

fn finite_nonnegative(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_reserves_chrome_and_side_panel_without_overflow() {
        let layout = LayoutOptions {
            window_width: 1200.0,
            window_height: 800.0,
            chrome_height: 160.0,
            tab_strip_height: 42.0,
            toolbar_height: 48.0,
            bookmarks_height: 30.0,
            sidebar_width: 320.0,
            sidebar_enabled: true,
            split_ratio: 0.6,
        }
        .calculate();
        assert_eq!(layout.content.y, 120.0);
        assert_eq!(layout.content.width, 880.0);
        assert_eq!(layout.main_view.width, 528.0);
        assert_eq!(layout.sidebar.unwrap().x, 880.0);
    }

    #[test]
    fn invalid_and_extreme_dimensions_cannot_create_negative_rectangles() {
        let layout = LayoutOptions {
            window_width: f32::NAN,
            window_height: -50.0,
            chrome_height: 900.0,
            tab_strip_height: 80.0,
            toolbar_height: 80.0,
            bookmarks_height: 80.0,
            sidebar_width: 600.0,
            sidebar_enabled: true,
            split_ratio: f32::NAN,
        }
        .calculate();
        assert_eq!(layout.content.width, 0.0);
        assert_eq!(layout.content.height, 0.0);
        assert!(layout.content.width >= 0.0 && layout.content.height >= 0.0);
    }

    #[test]
    fn disabled_sidebar_uses_full_content_width() {
        let layout = LayoutOptions {
            window_width: 1000.0,
            window_height: 700.0,
            chrome_height: 120.0,
            tab_strip_height: 40.0,
            toolbar_height: 50.0,
            bookmarks_height: 0.0,
            sidebar_width: 300.0,
            sidebar_enabled: false,
            split_ratio: 0.5,
        }
        .calculate();
        assert!(layout.sidebar.is_none());
        assert_eq!(layout.content.width, 1000.0);
    }
}
