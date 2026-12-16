//! Persist drawing properties and objects. No graphics backend is involved.
use super::*;

model!(TExec, 1, { named: Name });
impl TExec {
    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
    /// Inert text. froot never runs stored commands.
    pub fn command(&self) -> &[u8] {
        self.named.title.as_slice()
    }
}

model!(TColor, 2, {
    named: Name, pub number: i32, pub red: f32, pub green: f32, pub blue: f32,
    pub hue: f32, pub lightness: f32, pub saturation: f32, pub alpha: f32,
});
impl TColor {
    pub fn name(&self) -> &[u8] {
        self.named.name.as_slice()
    }
}

model!(TPave, 3, {
    pub bounds: TBox,
    pub x1_ndc: f64, pub y1_ndc: f64, pub x2_ndc: f64, pub y2_ndc: f64,
    pub border_size: i32, pub initialized: i32, pub shadow_color: i32,
    pub corner_radius: f64, pub option: TString, pub name: TString,
});
model!(TPaveText, 2, {
    pub pave: TPave, pub style: TAttText, pub label: TString, pub longest: i32,
    pub margin: f32, lines: Object<TList>,
});
impl TPaveText {
    pub fn lines(&self) -> Option<&TList> {
        self.lines.0.as_ref()
    }
}

empty_class!(TVirtualPaveStats, 0);
model!(TPaveStats, 5, {
    pub text: TPaveText, base: TVirtualPaveStats, pub fit_option: i32,
    pub stat_option: i32, pub fit_format: TString, pub stat_format: TString,
    parent: Part,
});
impl TPaveStats {
    pub fn parent(&self) -> Option<&CollectionValue> {
        self.parent.0.as_ref()
    }
}

// The TQObject base has a custom streamer that consumes no bytes.
model!(TVirtualPad, 3, {
    pub object: TObject, pub line: TAttLine, pub fill: TAttFill, pub style: TAttPad,
});
model!(TPad, 13, {
    pub base: TVirtualPad, bounds: TAttBBox2D,
    pub x1: f64, pub y1: f64, pub x2: f64, pub y2: f64,
    pub x_to_abs_pixel_k: f64, pub x_to_pixel_k: f64, pub x_to_pixel: f64,
    pub y_to_abs_pixel_k: f64, pub y_to_pixel_k: f64, pub y_to_pixel: f64,
    pub u_to_abs_pixel_k: f64, pub u_to_pixel_k: f64, pub u_to_pixel: f64,
    pub v_to_abs_pixel_k: f64, pub v_to_pixel_k: f64, pub v_to_pixel: f64,
    pub abs_pixel_to_x_k: f64, pub pixel_to_x_k: f64, pub pixel_to_x: f64,
    pub abs_pixel_to_y_k: f64, pub pixel_to_y_k: f64, pub pixel_to_y: f64,
    pub x_low_ndc: f64, pub y_low_ndc: f64, pub x_up_ndc: f64, pub y_up_ndc: f64,
    pub width_ndc: f64, pub height_ndc: f64,
    pub abs_x_low_ndc: f64, pub abs_y_low_ndc: f64,
    pub abs_width_ndc: f64, pub abs_height_ndc: f64,
    pub user_x_min: f64, pub user_y_min: f64, pub user_x_max: f64, pub user_y_max: f64,
    pub theta: f64, pub phi: f64, pub aspect_ratio: f64,
    pub number: i32, pub tick_x: i32, pub tick_y: i32, pub log_x: i32,
    pub log_y: i32, pub log_z: i32, pub paint: i32, pub crosshair: i32,
    pub crosshair_position: i32, pub border_size: i16, pub border_mode: i16,
    pub modified: bool, pub grid_x: bool, pub grid_y: bool, pub abs_coordinates: bool,
    pub editable: bool, pub fixed_aspect_ratio: bool,
    pub primitives: TList, execs: Object<TList>, pub name: TString, pub title: TString,
    pub palette_colors: i32, pub next_palette_color: i32,
});
impl TPad {
    pub fn execs(&self) -> Option<&TList> {
        self.execs.0.as_ref()
    }
}

model!(TCanvas, 8 [custom], {
    pub pad: TPad, pub display: TString, pub double_buffer: i32, pub retained: bool,
    pub user_width: f32, pub user_height: f32, pub real_width: f32, pub real_height: f32,
    pub window_top_x: i32, pub window_top_y: i32, pub window_width: u32, pub window_height: u32,
    pub width: u32, pub height: u32, pub style: TAttCanvas,
    pub move_opaque: bool, pub resize_opaque: bool, pub highlight_color: i16, pub batch: bool,
    pub show_event_status: bool, pub auto_exec: bool, pub menu_bar: bool,
});
