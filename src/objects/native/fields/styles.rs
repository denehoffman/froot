//! Drawing attributes and simple counted objects.
use super::*;

model!(#[derive(Clone, Copy, Debug, Default, PartialEq)] TAttLine, 2|1, {
    pub color: i16, pub style: i16, pub width: i16
});
model!(#[derive(Clone, Copy, Debug, Default, PartialEq)] TAttFill, 2|1, {
    pub color: i16, pub style: i16
});
model!(#[derive(Clone, Copy, Debug, Default, PartialEq)] TAttMarker, 3|2|1, {
    pub color: i16, pub style: i16, pub size: f32
});
model!(#[derive(Clone, Copy, Debug, Default, PartialEq)] TAttText, 2, {
    pub angle: f32, pub size: f32, pub align: i16, pub color: i16, pub font: i16
});
model!(#[derive(Clone, Copy, Debug, Default, PartialEq)] TAttAxis, 4, {
    pub divisions: i32, pub axis_color: i16, pub label_color: i16, pub label_font: i16,
    pub label_offset: f32, pub label_size: f32, pub tick_length: f32, pub title_offset: f32,
    pub title_size: f32, pub title_color: i16, pub title_font: i16
});
model!(#[derive(Clone, Copy, Debug, Default, PartialEq)] TAttCanvas, 1, {
    pub x_between: f32, pub y_between: f32, pub title_from_top: f32, pub x_date: f32,
    pub y_date: f32, pub date_alignment: f32
});
model!(#[derive(Clone, Copy, Debug, Default, PartialEq)] TAttPad, 4, {
    pub left_margin: f32, pub right_margin: f32, pub bottom_margin: f32, pub top_margin: f32,
    pub x_file: f32, pub y_file: f32, pub file_alignment: f32, pub x_stat: f32, pub y_stat: f32,
    pub stat_alignment: f32, pub frame_fill_color: i16, pub frame_line_color: i16,
    pub frame_fill_style: i16, pub frame_line_style: i16, pub frame_line_width: i16,
    pub frame_border_size: i16, pub frame_border_mode: i32
});

empty_class!(TAtt3D, 1);
empty_class!(TAttBBox2D, 0);

model!(#[derive(Clone, Copy, Debug, Default, PartialEq)] TBox, 3, {
    pub object: TObject, pub line: TAttLine, pub fill: TAttFill, bounds: TAttBBox2D,
    pub x1: f64, pub y1: f64, pub x2: f64, pub y2: f64
});
impl TBox {
    pub fn new(x1: f64, y1: f64, x2: f64, y2: f64) -> Self {
        Self {
            x1,
            y1,
            x2,
            y2,
            ..Self::default()
        }
    }
}
model!(#[derive(Clone, Copy, Debug, Default, PartialEq)] TFeldmanCousins, 1, {
    pub object: TObject, pub confidence_level: f64, pub upper_limit: f64, pub lower_limit: f64,
    pub observed: f64, pub background: f64, pub mu_min: f64, pub mu_max: f64, pub mu_step: f64,
    pub steps: i32, pub max_count: i32, pub quick: i32
});

model!(TFriendElement, 2, {
    named: Name, pub tree_name: TString, pub own_file: bool
});
impl TFriendElement {
    pub fn new(alias: impl AsRef<[u8]>, file: impl AsRef<[u8]>, tree: impl AsRef<[u8]>) -> Self {
        let mut named = Name::new(alias.as_ref());
        named.title = Values::Owned(file.as_ref().to_vec());
        Self {
            named,
            tree_name: TString::new(tree),
            own_file: false,
        }
    }
    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
    pub fn title(&self) -> &[u8] {
        self.named.title.as_slice()
    }
}
model!(TText, 3, {
    named: Name, pub style: TAttText, bounds: TAttBBox2D, pub x: f64, pub y: f64
});
impl TText {
    pub fn new(x: f64, y: f64, text: impl AsRef<[u8]>) -> Self {
        let mut named = Name::new(b"");
        named.title = Values::Owned(text.as_ref().to_vec());
        Self {
            named,
            style: TAttText {
                size: 0.05,
                align: 11,
                color: 1,
                font: 62,
                angle: 0.,
            },
            bounds: TAttBBox2D,
            x,
            y,
        }
    }
    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
    pub fn text(&self) -> &[u8] {
        self.named.title.as_slice()
    }
}
model!(TLatex, 2, {
    pub text: TText, pub line: TAttLine, pub limit_factor_size: i32, pub origin_size: f64
});
impl TLatex {
    pub fn new(x: f64, y: f64, text: impl AsRef<[u8]>) -> Self {
        Self {
            text: TText::new(x, y, text),
            line: TAttLine {
                color: 1,
                style: 1,
                width: 2,
            },
            limit_factor_size: 3,
            origin_size: 0.04,
        }
    }
}

empty_class!(TLimit, 2);

model!(TLimitDataSource, 2, {
    pub object: TObject,
    pub signal: TObjArray,
    pub background: TObjArray,
    pub candidates: TObjArray,
    pub signal_errors: TObjArray,
    pub background_errors: TObjArray,
    pub ids: TObjArray,
    pub dummy_arrays: TObjArray,
    pub dummy_ids: TObjArray,
});
