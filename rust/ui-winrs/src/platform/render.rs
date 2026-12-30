//! Direct2D / DirectWrite paint layer.
//!
//! Fluent 2 visual language on a custom renderer: solid #202020 base, cards with
//! an 8 px radius and 1 px stroke, Segoe UI Variable, a compact NavigationView
//! rail, accent buttons, flyout menus and an InfoBar. Layout is in DIPs; the
//! render target follows the monitor DPI, so D2D maps to pixels once.

use windows::core::{HSTRING, Interface, Result};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_UNKNOWN, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_SIZE_U, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, ID2D1Bitmap,
    ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IStream};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_METRICS, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;
use windows::UI::ViewManagement::{UIColorType, UISettings};

use crate::ui::about;
use crate::ui::icons;
use crate::ui::layout::{self, Rect, Shell};
use crate::ui::state::{
    ActivityKind, Connection, DRIVE_MENU_VISIBLE_ROWS, UiState, View, WidgetId,
};
use crate::ui::theme::{self, Color};
use crate::ui::widgets::{self, HitArea};

pub struct Renderer {
    factory: ID2D1Factory,
    dwrite: IDWriteFactory,
    target: Option<ID2D1HwndRenderTarget>,
    about_bitmap: Option<ID2D1Bitmap>,
    size: (u32, u32),
    dpi: f32,
    accent: Color,
    accent_text: Color,
}

const ABOUT_ICON_PNG: &[u8] = include_bytes!("../../assets/nearmount-128.png");

impl Renderer {
    pub fn new() -> Result<Self> {
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let accent = system_accent().unwrap_or(theme::ACCENT);
        Ok(Self {
            factory,
            dwrite,
            target: None,
            about_bitmap: None,
            size: (0, 0),
            dpi: 96.0,
            accent,
            accent_text: on_accent(accent),
        })
    }

    pub fn invalidate(&mut self) {
        self.target = None;
        self.about_bitmap = None;
    }

    /// Decodes the embedded brand PNG through WIC and caches a D2D bitmap.
    fn ensure_about_bitmap(&mut self) {
        if self.about_bitmap.is_some() {
            return;
        }
        let Some(target) = self.target.as_ref() else {
            return;
        };
        match load_about_bitmap(target) {
            Ok(bitmap) => self.about_bitmap = Some(bitmap),
            Err(error) => eprintln!("NearMount about icon could not be decoded: {error}"),
        }
    }

    fn ensure_target(&mut self, hwnd: HWND, width: u32, height: u32, dpi: f32) -> Result<()> {
        if let Some(target) = self.target.as_ref()
            && self.size == (width, height)
        {
            if self.dpi != dpi {
                unsafe { target.SetDpi(dpi, dpi) };
                self.dpi = dpi;
            }
            return Ok(());
        }
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_UNKNOWN,
                alphaMode: D2D1_ALPHA_MODE_UNKNOWN,
            },
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U { width, height },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        let target = unsafe { self.factory.CreateHwndRenderTarget(&props, &hwnd_props)? };
        // DIP -> pixel mapping happens here, once.
        unsafe { target.SetDpi(dpi, dpi) };
        self.target = Some(target);
        self.size = (width, height);
        self.dpi = dpi;
        Ok(())
    }

    pub fn paint(&mut self, hwnd: HWND, state: &UiState) -> Result<()> {
        let mut rect = RECT::default();
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rect)? };
        let width = (rect.right - rect.left).max(1) as u32;
        let height = (rect.bottom - rect.top).max(1) as u32;
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) } as f32;
        let scale = dpi / 96.0;
        self.ensure_target(hwnd, width, height, dpi)?;
        self.ensure_about_bitmap();

        let Some(target) = self.target.as_ref() else {
            return Ok(());
        };
        let about_bitmap = self.about_bitmap.as_ref();

        let shell = layout::compute(
            width as f32 / scale,
            height as f32 / scale,
            state.hint.is_some(),
        );
        let hits = widgets::layout(&shell, state);

        unsafe {
            target.BeginDraw();
            target.Clear(Some(&d2d(theme::BG)));
            draw_shell(
                &self.dwrite,
                target,
                &shell,
                state,
                &hits,
                self.accent,
                self.accent_text,
                about_bitmap,
            );
            if target.EndDraw(None, None).is_err() {
                self.target = None;
            }
        }
        Ok(())
    }
}

/// Reads the Windows accent for dark surfaces; falls back to the Fluent default.
fn system_accent() -> Option<Color> {
    let settings = UISettings::new().ok()?;
    let color = settings.GetColorValue(UIColorType::AccentLight2).ok()?;
    if color.A == 0 {
        return None;
    }
    Some(Color {
        r: color.R as f32 / 255.0,
        g: color.G as f32 / 255.0,
        b: color.B as f32 / 255.0,
        a: color.A as f32 / 255.0,
    })
}

fn on_accent(accent: Color) -> Color {
    let luminance = 0.2126 * accent.r + 0.7152 * accent.g + 0.0722 * accent.b;
    if luminance > 0.55 {
        theme::ON_ACCENT
    } else {
        Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        }
    }
}

/// Decodes the embedded brand PNG through WIC into a Direct2D bitmap.
fn load_about_bitmap(target: &ID2D1HwndRenderTarget) -> Result<ID2D1Bitmap> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(ABOUT_ICON_PNG)?;
        let com_stream: IStream = stream.cast()?;
        let decoder = factory.CreateDecoderFromStream(
            &com_stream,
            std::ptr::null(),
            WICDecodeMetadataCacheOnLoad,
        )?;
        let frame = decoder.GetFrame(0)?;
        let frame_source: IWICBitmapSource = frame.cast()?;
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame_source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let source: IWICBitmapSource = converter.cast()?;
        target.CreateBitmapFromWicBitmap(&source, None)
    }
}

fn with_alpha(color: Color, a: f32) -> Color {
    Color { a, ..color }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a,
    }
}

fn d2d(color: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

fn rect(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.x,
        top: rect.y,
        right: rect.x + rect.w,
        bottom: rect.y + rect.h,
    }
}

fn rounded(rect: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: self::rect(rect),
        radiusX: radius,
        radiusY: radius,
    }
}

fn brush(target: &ID2D1RenderTarget, color: Color) -> Result<ID2D1SolidColorBrush> {
    unsafe { target.CreateSolidColorBrush(&d2d(color), None) }
}

fn fill_rect(target: &ID2D1RenderTarget, rect: Rect, color: Color) {
    if let Ok(brush) = brush(target, color) {
        let shape = self::rect(rect);
        unsafe {
            target.FillRectangle(&shape, &brush);
        }
    }
}

fn fill_round(target: &ID2D1RenderTarget, rect: Rect, radius: f32, color: Color) {
    if let Ok(brush) = brush(target, color) {
        let shape = rounded(rect, radius);
        unsafe {
            target.FillRoundedRectangle(&shape, &brush);
        }
    }
}

fn stroke_round_w(
    target: &ID2D1RenderTarget,
    rect: Rect,
    radius: f32,
    color: Color,
    width: f32,
) {
    if let Ok(brush) = brush(target, color) {
        let shape = rounded(rect, radius);
        unsafe {
            target.DrawRoundedRectangle(&shape, &brush, width, None);
        }
    }
}

fn stroke_round(target: &ID2D1RenderTarget, rect: Rect, radius: f32, color: Color) {
    stroke_round_w(target, rect, radius, color, 1.0);
}

fn card(target: &ID2D1RenderTarget, rect: Rect) {
    fill_round(target, rect, theme::RADIUS_CARD, theme::CARD);
    stroke_round(target, rect, theme::RADIUS_CARD, theme::STROKE);
}

#[derive(Clone, Copy, PartialEq)]
enum Face {
    Text,
    Display,
    Icon,
}

#[derive(Clone, Copy, PartialEq)]
enum HAlign {
    Start,
    Center,
}

fn make_format(
    dwrite: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> Result<IDWriteTextFormat> {
    let locale = HSTRING::from("tr-tr");
    unsafe {
        dwrite.CreateTextFormat(
            &HSTRING::from(family),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            &locale,
        )
    }
}

fn text_format(
    dwrite: &IDWriteFactory,
    face: Face,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> Option<IDWriteTextFormat> {
    let families: &[&str] = match face {
        Face::Text => &[theme::FONT_TEXT, theme::FONT_FALLBACK],
        Face::Display => &[theme::FONT_DISPLAY, theme::FONT_FALLBACK],
        Face::Icon => &[theme::FONT_ICON, theme::FONT_ICON_FALLBACK],
    };
    families
        .iter()
        .find_map(|family| make_format(dwrite, family, size, weight).ok())
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    value: &str,
    face: Face,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    color: Color,
    rect: Rect,
    h_align: HAlign,
    v_center: bool,
) {
    let value = crate::ui::language::translate(value);
    let Some(format) = text_format(dwrite, face, size, weight) else {
        return;
    };
    if h_align == HAlign::Center {
        unsafe {
            let _ = format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        }
    }
    if v_center {
        unsafe {
            let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
    }
    let Ok(brush) = brush(target, color) else {
        return;
    };
    let wide: Vec<u16> = value.encode_utf16().collect();
    let rect = self::rect(rect);
    unsafe {
        target.DrawText(
            &wide,
            &format,
            &rect,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

fn text_width(
    dwrite: &IDWriteFactory,
    value: &str,
    face: Face,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> f32 {
    let value = crate::ui::language::translate(value);
    let Some(format) = text_format(dwrite, face, size, weight) else {
        return 0.0;
    };
    let wide: Vec<u16> = value.encode_utf16().collect();
    let Ok(layout) = (unsafe { dwrite.CreateTextLayout(&wide, &format, 10_000.0, 100.0) }) else {
        return 0.0;
    };
    let mut metrics = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut metrics) }.is_err() {
        return 0.0;
    }
    metrics.width
}

fn draw_icon(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    glyph: &str,
    size: f32,
    color: Color,
    rect: Rect,
) {
    draw_text(
        dwrite,
        target,
        glyph,
        Face::Icon,
        size,
        DWRITE_FONT_WEIGHT_NORMAL,
        color,
        rect,
        HAlign::Center,
        true,
    );
}

fn inset(rect: Rect, all: f32) -> Rect {
    Rect {
        x: rect.x + all,
        y: rect.y + all,
        w: (rect.w - all * 2.0).max(0.0),
        h: (rect.h - all * 2.0).max(0.0),
    }
}

fn inflate(rect: Rect, all: f32) -> Rect {
    Rect {
        x: rect.x - all,
        y: rect.y - all,
        w: rect.w + all * 2.0,
        h: rect.h + all * 2.0,
    }
}

fn hovered(state: &UiState, id: WidgetId) -> bool {
    state.hover == Some(id)
}

fn pressed(state: &UiState, id: WidgetId) -> bool {
    state.pressed == Some(id)
}

/// Standard Fluent button (subtle fill) or accent button, icon + label centred.
#[allow(clippy::too_many_arguments)]
fn draw_button(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    rect: Rect,
    glyph: &str,
    label: &str,
    accent: Color,
    accent_text: Color,
    is_accent: bool,
    hovered: bool,
    pressed: bool,
) {
    if is_accent {
        let fill = if pressed {
            mix(accent, Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, 0.10)
        } else if hovered {
            mix(accent, Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, 0.10)
        } else {
            accent
        };
        fill_round(target, rect, theme::RADIUS_CONTROL, fill);
    } else {
        let fill = if pressed {
            with_alpha(theme::TEXT, 0.10)
        } else if hovered {
            theme::CARD_HOVER
        } else {
            theme::SUBTLE
        };
        fill_round(target, rect, theme::RADIUS_CONTROL, fill);
        stroke_round(target, rect, theme::RADIUS_CONTROL, theme::STROKE_STRONG);
    }
    let color = if is_accent { accent_text } else { theme::TEXT };
    let weight = if is_accent {
        DWRITE_FONT_WEIGHT_SEMI_BOLD
    } else {
        DWRITE_FONT_WEIGHT_NORMAL
    };
    let label = crate::ui::language::translate(label);
    let available = (rect.w - 16.0 - 8.0 - 8.0).max(0.0);
    let (label, label_size, label_width) = fit_label(dwrite, label, weight, available);
    let content_width = 16.0 + 8.0 + label_width;
    let start = rect.x + ((rect.w - content_width) / 2.0).max(2.0);
    draw_icon(
        dwrite,
        target,
        glyph,
        16.0,
        color,
        Rect {
            x: start,
            y: rect.y,
            w: 16.0,
            h: rect.h,
        },
    );
    draw_text(
        dwrite,
        target,
        &label,
        Face::Text,
        label_size,
        weight,
        color,
        Rect {
            x: start + 24.0,
            y: rect.y,
            w: label_width + 2.0,
            h: rect.h,
        },
        HAlign::Start,
        true,
    );
}

/// Fit a button label inside `max_width` by reducing the font size, then truncating with an ellipsis.
fn fit_label(
    dwrite: &IDWriteFactory,
    label: &str,
    weight: DWRITE_FONT_WEIGHT,
    max_width: f32,
) -> (String, f32, f32) {
    let mut size = theme::FONT_BODY;
    let mut width = text_width(dwrite, label, Face::Text, size, weight);
    while width > max_width && size > 10.0 {
        size -= 1.0;
        width = text_width(dwrite, label, Face::Text, size, weight);
    }
    if width <= max_width {
        return (label.to_string(), size, width);
    }
    let mut text = label.to_string();
    while !text.is_empty() {
        text.pop();
        let candidate = format!("{}…", text.trim_end());
        width = text_width(dwrite, &candidate, Face::Text, size, weight);
        if width <= max_width {
            return (candidate, size, width);
        }
    }
    let ellipsis = "…".to_string();
    let width = text_width(dwrite, &ellipsis, Face::Text, size, weight);
    (ellipsis, size, width)
}

fn draw_icon_button(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    rect: Rect,
    glyph: &str,
    hovered: bool,
    pressed: bool,
) {
    if pressed {
        fill_round(target, rect, theme::RADIUS_CONTROL, with_alpha(theme::TEXT, 0.10));
    } else if hovered {
        fill_round(target, rect, theme::RADIUS_CONTROL, theme::SUBTLE);
    }
    draw_icon(
        dwrite,
        target,
        glyph,
        16.0,
        if hovered {
            theme::TEXT
        } else {
            theme::TEXT_SECONDARY
        },
        Rect {
            x: rect.x + (rect.w - 16.0) / 2.0,
            y: rect.y + (rect.h - 16.0) / 2.0,
            w: 16.0,
            h: 16.0,
        },
    );
}

fn section_header(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    card_rect: Rect,
    glyph: &str,
    title: &str,
    action: Option<(WidgetId, &str)>,
    state: &UiState,
) {
    let x = card_rect.x + 16.0;
    let y = card_rect.y + 14.0;
    draw_icon(
        dwrite,
        target,
        glyph,
        16.0,
        theme::TEXT_SECONDARY,
        Rect {
            x,
            y: y + 2.0,
            w: 16.0,
            h: 16.0,
        },
    );
    draw_text(
        dwrite,
        target,
        title,
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect {
            x: x + 24.0,
            y,
            w: (card_rect.w - 80.0).max(0.0),
            h: 20.0,
        },
        HAlign::Start,
        false,
    );
    if let Some((id, glyph)) = action {
        let rect = widgets::section_more(card_rect);
        draw_icon_button(
            dwrite,
            target,
            rect,
            glyph,
            hovered(state, id),
            pressed(state, id),
        );
    }
}

fn empty_state(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    card_rect: Rect,
    glyph: &str,
    label: &str,
) {
    let cx = card_rect.x + card_rect.w / 2.0;
    let cy = card_rect.y + card_rect.h / 2.0;
    draw_icon(
        dwrite,
        target,
        glyph,
        32.0,
        theme::TEXT_TERTIARY,
        Rect {
            x: cx - 16.0,
            y: cy - 36.0,
            w: 32.0,
            h: 32.0,
        },
    );
    draw_text(
        dwrite,
        target,
        label,
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_SECONDARY,
        Rect {
            x: cx - 110.0,
            y: cy + 4.0,
            w: 220.0,
            h: 18.0,
        },
        HAlign::Center,
        true,
    );
}

fn draw_nav(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
) {
    fill_rect(target, shell.nav, theme::BG_DEEP);
    fill_rect(
        target,
        Rect {
            x: shell.nav.x + shell.nav.w - 1.0,
            y: shell.nav.y,
            w: 1.0,
            h: shell.nav.h,
        },
        theme::STROKE,
    );

    let items = [
        (View::Connection, icons::HOME),
        (View::Activity, icons::HISTORY),
        (View::Saved, icons::SAVED),
    ];
    for (index, (view, glyph)) in items.iter().enumerate() {
        draw_nav_item(
            dwrite,
            target,
            widgets::nav_cell(shell, index),
            *view,
            glyph,
            state,
            accent,
        );
    }

    let about = widgets::nav_about(shell);
    draw_nav_item(
        dwrite,
        target,
        about,
        View::About,
        icons::INFO,
        state,
        accent,
    );
    let footer = widgets::nav_footer(shell);
    fill_rect(
        target,
        Rect {
            x: shell.nav.x + 12.0,
            y: about.y - 8.0,
            w: 24.0,
            h: 1.0,
        },
        theme::STROKE,
    );
    draw_nav_item(
        dwrite,
        target,
        footer,
        View::Settings,
        icons::SETTINGS,
        state,
        accent,
    );
}

fn draw_nav_item(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    cell: Rect,
    view: View,
    glyph: &str,
    state: &UiState,
    accent: Color,
) {
    let id = WidgetId::Nav(view);
    let active = state.view == view;
    let is_hovered = hovered(state, id);
    let is_pressed = pressed(state, id);
    if active || is_hovered || is_pressed {
        let fill = if is_pressed {
            with_alpha(theme::TEXT, 0.10)
        } else {
            theme::SUBTLE
        };
        fill_round(target, cell, theme::RADIUS_CONTROL, fill);
    }
    if active {
        fill_round(
            target,
            Rect {
                x: cell.x - 8.0,
                y: cell.y + 12.0,
                w: 3.0,
                h: 16.0,
            },
            1.5,
            accent,
        );
    }
    draw_icon(
        dwrite,
        target,
        glyph,
        16.0,
        if active {
            accent
        } else if is_hovered {
            theme::TEXT
        } else {
            theme::TEXT_SECONDARY
        },
        cell,
    );
}


fn draw_header(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
) {
    draw_text(
        dwrite,
        target,
        state.view.title(),
        Face::Display,
        theme::FONT_TITLE,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect {
            x: shell.header.x,
            y: shell.header.y,
            w: shell.header.w - 96.0,
            h: 38.0,
        },
        HAlign::Start,
        false,
    );
    draw_text(
        dwrite,
        target,
        state.view.subtitle(),
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_SECONDARY,
        Rect {
            x: shell.header.x,
            y: shell.header.y + 38.0,
            w: shell.header.w - 96.0,
            h: 22.0,
        },
        HAlign::Start,
        false,
    );

    match state.view {
        View::Connection => {
            let add = widgets::header_primary(shell);
            draw_icon_button(
                dwrite,
                target,
                add,
                icons::ADD,
                hovered(state, WidgetId::HeaderPrimary),
                pressed(state, WidgetId::HeaderPrimary),
            );
            let more = widgets::header_secondary(shell);
            draw_icon_button(
                dwrite,
                target,
                more,
                icons::MORE,
                hovered(state, WidgetId::HeaderSecondary),
                pressed(state, WidgetId::HeaderSecondary),
            );
        }
        View::Activity => {
            if !state.activities.is_empty() {
                let clear = widgets::header_primary(shell);
                draw_icon_button(
                    dwrite,
                    target,
                    clear,
                    icons::TRASH,
                    hovered(state, WidgetId::HeaderPrimary),
                    pressed(state, WidgetId::HeaderPrimary),
                );
            }
        }
        View::Saved => {}
        View::About => {}
        View::Settings => {}
    }
}

fn draw_infobar(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
) {
    let Some(hint) = state.hint.as_deref() else {
        return;
    };
    if shell.infobar.h <= 0.0 {
        return;
    }
    fill_round(
        target,
        shell.infobar,
        theme::RADIUS_CARD,
        with_alpha(accent, 0.10),
    );
    stroke_round(target, shell.infobar, theme::RADIUS_CARD, theme::STROKE);
    draw_icon(
        dwrite,
        target,
        icons::INFO,
        16.0,
        accent,
        Rect {
            x: shell.infobar.x + 16.0,
            y: shell.infobar.y + 14.0,
            w: 16.0,
            h: 16.0,
        },
    );
    draw_text(
        dwrite,
        target,
        hint,
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_SECONDARY,
        Rect {
            x: shell.infobar.x + 44.0,
            y: shell.infobar.y + 12.0,
            w: shell.infobar.w - 44.0 - 52.0,
            h: 20.0,
        },
        HAlign::Start,
        false,
    );
    let close = widgets::info_close(shell);
    draw_icon_button(
        dwrite,
        target,
        close,
        icons::CLOSE,
        hovered(state, WidgetId::InfoClose),
        pressed(state, WidgetId::InfoClose),
    );
}

fn draw_status(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
    accent_text: Color,
) {
    card(target, shell.status);
    let inner = inset(shell.status, 16.0);
    let folded = shell.folded;

    let (pill_text, title, sentence, dot): (&str, &str, String, Color) = match &state.connection {
        Connection::Idle if state.devices.is_empty() => (
            "Cihaz bekleniyor",
            "Cihazınızı bağlayın",
            "Aynı ağdaki cihazlar burada listelenir.".to_string(),
            theme::TEXT_TERTIARY,
        ),
        Connection::Idle => (
            "Cihaz bulundu",
            "Bağlantıya hazır",
            "Cihazlar kartından bir cihaz seçin.".to_string(),
            accent,
        ),
        Connection::Connecting => (
            "Bağlanıyor…",
            "Cihaza bağlantı kuruluyor",
            "Bağlantı kuruluyor; birkaç saniye sürebilir.".to_string(),
            accent,
        ),
        Connection::Mounted(drive) => (
            "Bağlı",
            "Cihaz bağlı",
            crate::ui::language::format("{drive}: Bu cihazda kullanılabilir.", &[&drive.to_string()]),
            theme::SUCCESS,
        ),
        Connection::Error(message)
            if message.contains("durdurdu") || message.contains("stopped sharing") =>
        (
            "Bağlantı kesildi",
            "Cihaz bağlantısı kesildi",
            message.clone(),
            theme::DANGER,
        ),
        Connection::Error(message) => (
            "Bağlanamadı",
            "Bağlantı kurulamadı",
            message.clone(),
            theme::DANGER,
        ),
    };
    let text_w_px = text_width(dwrite, pill_text, Face::Text, theme::FONT_CAPTION, DWRITE_FONT_WEIGHT_NORMAL);
    let pill = Rect { x: inner.x, y: inner.y, w: 27.0 + text_w_px + 12.0, h: 24.0 };
    fill_round(target, pill, 12.0, theme::SUBTLE);
    fill_round(target, Rect { x: pill.x + 10.0, y: pill.y + 9.0, w: 6.0, h: 6.0 }, 3.0, dot);
    draw_text(dwrite, target, pill_text, Face::Text, theme::FONT_CAPTION, DWRITE_FONT_WEIGHT_NORMAL, theme::TEXT_SECONDARY,
        Rect { x: pill.x + 27.0, y: pill.y + 4.0, w: text_w_px + 4.0, h: 16.0 }, HAlign::Start, false);

    let tile = Rect { x: inner.x, y: inner.y + if folded { 32.0 } else { 34.0 }, w: 48.0, h: 48.0 };
    fill_round(target, tile, theme::RADIUS_CARD, with_alpha(accent, 0.14));
    draw_icon(dwrite, target, icons::PHONE, 22.0, accent, tile);

    let text_x = inner.x + 64.0;
    let secondary = widgets::status_secondary(shell);
    let primary = widgets::status_primary(shell);
    let has_buttons = matches!(state.connection, Connection::Connecting | Connection::Mounted(_) | Connection::Error(_));
    let text_w = if folded && has_buttons { (secondary.x - 16.0 - text_x).max(120.0) } else { (inner.w - 64.0).max(120.0) };
    let title_y = inner.y + if folded { 30.0 } else { 32.0 };
    let sentence_y = inner.y + if folded { 62.0 } else { 64.0 };
    draw_text(dwrite, target, title, Face::Display, theme::FONT_SUBTITLE, DWRITE_FONT_WEIGHT_SEMI_BOLD, theme::TEXT,
        Rect { x: text_x, y: title_y, w: text_w, h: 28.0 }, HAlign::Start, false);
    draw_text(dwrite, target, &sentence, Face::Text, theme::FONT_BODY, DWRITE_FONT_WEIGHT_NORMAL, theme::TEXT_SECONDARY,
        Rect { x: text_x, y: sentence_y, w: text_w, h: 20.0 }, HAlign::Start, false);

    match state.connection {
        Connection::Connecting => {
            draw_button(dwrite, target, secondary, icons::CLOSE, "İptal", accent, accent_text, false,
                hovered(state, WidgetId::StatusSecondary), pressed(state, WidgetId::StatusSecondary));
        }
        Connection::Mounted(_) => {
            draw_button(dwrite, target, secondary, icons::POWER, "Bağlantıyı kes", accent, accent_text, false,
                hovered(state, WidgetId::StatusSecondary), pressed(state, WidgetId::StatusSecondary));
            draw_button(dwrite, target, primary, icons::FOLDER, "Gezginde aç", accent, accent_text, true,
                hovered(state, WidgetId::StatusPrimary), pressed(state, WidgetId::StatusPrimary));
        }
        Connection::Error(_) => {
            draw_button(dwrite, target, primary, icons::REFRESH, "Yeniden dene", accent, accent_text, true,
                hovered(state, WidgetId::StatusPrimary), pressed(state, WidgetId::StatusPrimary));
        }
        Connection::Idle => {}
    }

    if folded {
        fill_rect(target, Rect { x: inner.x, y: shell.status.y + 110.0, w: inner.w, h: 1.0 }, theme::STROKE);
        draw_storage_strip(dwrite, target, Rect { x: inner.x, y: shell.status.y + 122.0, w: inner.w, h: 36.0 }, state, accent);
    }
}

fn draw_storage_strip(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    strip: Rect,
    state: &UiState,
    accent: Color,
) {
    draw_text(
        dwrite,
        target,
        "Depolama",
        Face::Text,
        theme::FONT_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_TERTIARY,
        Rect {
            x: strip.x,
            y: strip.y,
            w: 110.0,
            h: 14.0,
        },
        HAlign::Start,
        false,
    );
    draw_text(
        dwrite,
        target,
        &state.total_label(),
        Face::Display,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect {
            x: strip.x,
            y: strip.y + 16.0,
            w: 110.0,
            h: 18.0,
        },
        HAlign::Start,
        false,
    );

    let stats_width = 240.0;
    let bar_w = (strip.w - 120.0 - stats_width - 16.0).clamp(80.0, 220.0);
    let track = Rect {
        x: strip.x + 120.0,
        y: strip.y + 14.0,
        w: bar_w,
        h: 6.0,
    };
    fill_round(target, track, 3.0, theme::STROKE);
    let used = (bar_w * state.used_ratio()).max(0.0);
    if used > 0.0 {
        fill_round(
            target,
            Rect { w: used, ..track },
            3.0,
            accent,
        );
    }

    let stats_x = strip.right() - stats_width;
    let col = stats_width / 3.0;
    let stats = [
        ("Boş", state.free_label()),
        ("Dolu", state.used_label()),
        ("Toplam", state.total_label()),
    ];
    for (index, (label, value)) in stats.iter().enumerate() {
        let x = stats_x + col * index as f32;
        draw_text(
            dwrite,
            target,
            label,
            Face::Text,
            theme::FONT_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::TEXT_TERTIARY,
            Rect { x, y: strip.y, w: col, h: 14.0 },
            HAlign::Start,
            false,
        );
        draw_text(
            dwrite,
            target,
            value,
            Face::Text,
            theme::FONT_BODY,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            theme::TEXT,
            Rect { x, y: strip.y + 16.0, w: col, h: 18.0 },
            HAlign::Start,
            false,
        );
    }
}

fn draw_storage(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    _state: &UiState,
    _accent: Color,
) {
    card(target, shell.storage);
    let inner = inset(shell.storage, 16.0);

    draw_text(
        dwrite,
        target,
        "Depolama",
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect {
            x: inner.x,
            y: inner.y,
            w: inner.w - 24.0,
            h: 20.0,
        },
        HAlign::Start,
        false,
    );
    draw_icon(
        dwrite,
        target,
        icons::FOLDER,
        16.0,
        theme::TEXT_SECONDARY,
        Rect {
            x: inner.right() - 16.0,
            y: inner.y + 2.0,
            w: 16.0,
            h: 16.0,
        },
    );

    draw_text(
        dwrite,
        target,
        "—",
        Face::Display,
        28.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect {
            x: inner.x,
            y: inner.y + 26.0,
            w: inner.w,
            h: 36.0,
        },
        HAlign::Start,
        false,
    );
    draw_text(
        dwrite,
        target,
        "Toplam alan",
        Face::Text,
        theme::FONT_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_TERTIARY,
        Rect {
            x: inner.x,
            y: inner.y + 62.0,
            w: inner.w,
            h: 16.0,
        },
        HAlign::Start,
        false,
    );

    let track = Rect {
        x: inner.x,
        y: inner.y + 86.0,
        w: inner.w,
        h: 6.0,
    };
    fill_round(target, track, 3.0, theme::STROKE);

    let gap = 8.0;
    let col_w = (inner.w - gap * 2.0) / 3.0;
    let stats = [
        ("Boş", "—", None),
        ("Okunan", "—", Some(icons::DOWNLOAD)),
        ("Yazılan", "—", Some(icons::UPLOAD)),
    ];
    for (index, (label, value, glyph)) in stats.iter().enumerate() {
        let x = inner.x + (col_w + gap) * index as f32;
        let label_x = if let Some(glyph) = glyph {
            draw_icon(
                dwrite,
                target,
                glyph,
                12.0,
                theme::TEXT_TERTIARY,
                Rect {
                    x,
                    y: inner.y + 105.0,
                    w: 12.0,
                    h: 12.0,
                },
            );
            x + 16.0
        } else {
            x
        };
        draw_text(
            dwrite,
            target,
            label,
            Face::Text,
            theme::FONT_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::TEXT_TERTIARY,
            Rect {
                x: label_x,
                y: inner.y + 104.0,
                w: col_w - (label_x - x),
                h: 14.0,
            },
            HAlign::Start,
            false,
        );
        draw_text(
            dwrite,
            target,
            value,
            Face::Text,
            theme::FONT_BODY,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            theme::TEXT,
            Rect {
                x,
                y: inner.y + 118.0,
                w: col_w,
                h: 18.0,
            },
            HAlign::Start,
            false,
        );
    }
}

fn draw_activity_rows(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    card_rect: Rect,
    state: &UiState,
    accent: Color,
    start_y: f32,
    row_height: f32,
    max_rows: usize,
) -> usize {
    let rows = state.activities.iter().take(max_rows).count();
    for (index, entry) in state.activities.iter().take(rows).enumerate() {
        let y = start_y + index as f32 * row_height;
        let (glyph, color) = match entry.kind {
            ActivityKind::Device => (icons::PHONE, accent),
            ActivityKind::Connect => (icons::CHECK, theme::SUCCESS),
            ActivityKind::Settings => (icons::SETTINGS, theme::TEXT_SECONDARY),
            ActivityKind::Error => (icons::WARNING, theme::DANGER),
        };
        draw_icon(
            dwrite,
            target,
            glyph,
            16.0,
            color,
            Rect {
                x: card_rect.x + 16.0,
                y: y + (row_height - 16.0) / 2.0,
                w: 16.0,
                h: 16.0,
            },
        );
        draw_text(
            dwrite,
            target,
            &entry.text,
            Face::Text,
            theme::FONT_BODY,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::TEXT_SECONDARY,
            Rect {
                x: card_rect.x + 44.0,
                y: y + (row_height - 20.0) / 2.0,
                w: card_rect.w - 60.0,
                h: 20.0,
            },
            HAlign::Start,
            false,
        );
        if index + 1 < rows {
            fill_rect(
                target,
                Rect {
                    x: card_rect.x + 16.0,
                    y: y + row_height - 1.0,
                    w: card_rect.w - 32.0,
                    h: 1.0,
                },
                theme::STROKE,
            );
        }
    }
    rows
}

fn draw_devices_empty(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
    accent_text: Color,
) {
    let card = shell.devices;
    let inner = inset(card, 16.0);
    draw_text(
        dwrite,
        target,
        "Cihaz bulunamadı.",
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect {
            x: inner.x,
            y: card.y + 46.0,
            w: inner.w,
            h: 20.0,
        },
        HAlign::Start,
        false,
    );
    draw_text(
        dwrite,
        target,
        "Bağlanan cihaz burada listelenir.",
        Face::Text,
        theme::FONT_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_TERTIARY,
        Rect {
            x: inner.x,
            y: card.y + 66.0,
            w: inner.w,
            h: 18.0,
        },
        HAlign::Start,
        false,
    );

    if card.h >= 224.0 {
        let steps = [
            "Cihazınızda NearMount uygulamasını açın.",
            "Her iki cihazın da aynı ağa bağlı olması gerekir.",
            "Cihaz otomatik olarak listelenir.",
        ];
        for (index, step) in steps.iter().enumerate() {
            let y = card.y + 92.0 + index as f32 * 28.0;
            let dot = Rect {
                x: inner.x,
                y,
                w: 18.0,
                h: 18.0,
            };
            fill_round(target, dot, 9.0, with_alpha(accent, 0.16));
            draw_text(
                dwrite,
                target,
                &(index + 1).to_string(),
                Face::Text,
                10.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                accent,
                dot,
                HAlign::Center,
                true,
            );
            draw_text(
                dwrite,
                target,
                step,
                Face::Text,
                theme::FONT_CAPTION,
                DWRITE_FONT_WEIGHT_NORMAL,
                theme::TEXT_SECONDARY,
                Rect {
                    x: inner.x + 26.0,
                    y: y - 1.0,
                    w: inner.w - 26.0,
                    h: 20.0,
                },
                HAlign::Start,
                true,
            );
        }
    }

    draw_button(
        dwrite,
        target,
        widgets::devices_add(shell),
        icons::ADD,
        "Cihaz ekle",
        accent,
        accent_text,
        false,
        hovered(state, WidgetId::DevicesAdd),
        pressed(state, WidgetId::DevicesAdd),
    );
}

/// Vertical layout for one device row, derived from the row height and from
/// whether a subtitle (drive/free-space info) is present. Both the icon and
/// the text block are centered, so the row stays aligned when the subtitle
/// appears or disappears.
fn device_row_layout(row: Rect, has_subtitle: bool) -> (Rect, Rect, Rect) {
    const ICON: f32 = 18.0;
    const NAME_H: f32 = 20.0;
    const SUBTITLE_H: f32 = 18.0;
    let icon = Rect {
        x: row.x + 12.0,
        y: row.y + ((row.h - ICON) / 2.0).max(0.0),
        w: ICON,
        h: ICON,
    };
    let text_h = if has_subtitle { NAME_H + SUBTITLE_H } else { NAME_H };
    let text_y = row.y + ((row.h - text_h) / 2.0).max(0.0);
    let name = Rect {
        x: row.x + 40.0,
        y: text_y,
        w: row.w - 96.0,
        h: NAME_H,
    };
    let subtitle = Rect {
        x: row.x + 40.0,
        y: text_y + NAME_H,
        w: row.w - 96.0,
        h: SUBTITLE_H,
    };
    (icon, name, subtitle)
}

fn draw_device_rows(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    _accent: Color,
    _accent_text: Color,
) {
    let rows = ((shell.devices.h - 60.0) / 56.0).floor() as usize;
    for (index, device) in state.devices.iter().take(rows.max(1)).enumerate() {
        let row = widgets::device_row(shell, index);
        let id = WidgetId::DeviceRow(index as u8);
        if state.hover == Some(id) || state.pressed == Some(id) {
            fill_round(
                target,
                row,
                theme::RADIUS_CONTROL,
                if state.pressed == Some(id) {
                    with_alpha(theme::TEXT, 0.10)
                } else {
                    theme::SUBTLE
                },
            );
        }
        let subtitle = match (&device.drive, device.free) {
            (Some(drive), Some(free)) => crate::ui::language::format(
                "{drive} · {} boş alan",
                &[drive, &crate::ui::state::format_size(free)],
            ),
            (Some(drive), None) => crate::ui::language::format("{drive} · bağlı", &[drive]),
            _ => String::new(),
        };
        let has_subtitle = !subtitle.is_empty();
        let (icon, name, subtitle_rect) = device_row_layout(row, has_subtitle);
        draw_icon(
            dwrite,
            target,
            icons::PHONE,
            18.0,
            theme::TEXT_SECONDARY,
            icon,
        );
        draw_text(
            dwrite,
            target,
            device.label(),
            Face::Text,
            theme::FONT_BODY,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            theme::TEXT,
            name,
            HAlign::Start,
            false,
        );
        if has_subtitle {
            draw_text(
                dwrite,
                target,
                &subtitle,
                Face::Text,
                theme::FONT_CAPTION,
                DWRITE_FONT_WEIGHT_NORMAL,
                theme::TEXT_TERTIARY,
                subtitle_rect,
                HAlign::Start,
                false,
            );
        }
        draw_icon(
            dwrite,
            target,
            icons::CHEVRON,
            12.0,
            theme::TEXT_SECONDARY,
            Rect {
                x: row.right() - 30.0,
                y: row.y + ((row.h - 12.0) / 2.0).max(0.0),
                w: 12.0,
                h: 12.0,
            },
        );
    }
}

#[cfg(test)]
mod device_row_tests {
    use super::*;

    fn center_y(rect: Rect) -> f32 {
        rect.y + rect.h / 2.0
    }

    #[test]
    fn device_row_centers_icon_and_text_with_or_without_subtitle() {
        let row = Rect { x: 0.0, y: 100.0, w: 320.0, h: 56.0 };
        let row_center = center_y(row);

        let (icon_plain, name_plain, _) = device_row_layout(row, false);
        assert_eq!(center_y(icon_plain), row_center);
        assert_eq!(center_y(name_plain), row_center);

        let (icon_full, name_full, subtitle) = device_row_layout(row, true);
        assert_eq!(center_y(icon_full), row_center);
        let group_center = (name_full.y + subtitle.y + subtitle.h) / 2.0;
        assert_eq!(group_center, row_center);
        assert!(name_full.y < name_plain.y);
        assert_eq!(subtitle.y, name_full.y + name_full.h);
    }
}

fn draw_lists(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
    accent_text: Color,
) {
    card(target, shell.devices);
    section_header(
        dwrite,
        target,
        shell.devices,
        icons::PHONE,
        "Cihazlar",
        Some((WidgetId::DevicesMore, icons::MORE)),
        state,
    );
    if state.devices.is_empty() {
        draw_devices_empty(dwrite, target, shell, state, accent, accent_text);
    } else {
        draw_device_rows(dwrite, target, shell, state, accent, accent_text);
    }

    card(target, shell.activity);
    section_header(
        dwrite,
        target,
        shell.activity,
        icons::CHART,
        "Son işlemler",
        Some((WidgetId::ActivityMore, icons::MORE)),
        state,
    );
    if state.activities.is_empty() {
        empty_state(
            dwrite,
            target,
            shell.activity,
            icons::HISTORY,
            "Henüz işlem kaydı bulunmamaktadır.",
        );
        return;
    }

    let max_rows = (((shell.activity.h - 88.0) / 40.0).floor() as usize).clamp(1, 5);
    draw_activity_rows(
        dwrite,
        target,
        shell.activity,
        state,
        accent,
        shell.activity.y + 44.0,
        40.0,
        max_rows,
    );

    let open = widgets::activity_open(shell);
    if hovered(state, WidgetId::ActivityOpen) || pressed(state, WidgetId::ActivityOpen) {
        fill_round(
            target,
            open,
            theme::RADIUS_CONTROL,
            if pressed(state, WidgetId::ActivityOpen) {
                with_alpha(theme::TEXT, 0.10)
            } else {
                theme::SUBTLE
            },
        );
    }
    draw_text(
        dwrite,
        target,
        "Tümünü gör",
        Face::Text,
        theme::FONT_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_SECONDARY,
        Rect {
            x: open.x + 6.0,
            y: open.y,
            w: open.w - 28.0,
            h: open.h,
        },
        HAlign::Start,
        true,
    );
    draw_icon(
        dwrite,
        target,
        icons::CHEVRON,
        12.0,
        theme::TEXT_SECONDARY,
        Rect {
            x: open.right() - 22.0,
            y: open.y + 10.0,
            w: 12.0,
            h: 12.0,
        },
    );
}

fn draw_connection(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
    accent_text: Color,
) {
    draw_infobar(dwrite, target, shell, state, accent);
    draw_status(dwrite, target, shell, state, accent, accent_text);
    if !shell.folded {
        draw_storage(dwrite, target, shell, state, accent);
    }
    draw_lists(dwrite, target, shell, state, accent, accent_text);
}

fn draw_activity(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
) {
    let body = widgets::full_content(shell);
    card(target, body);
    if state.activities.is_empty() {
        empty_state(dwrite, target, body, icons::HISTORY, "Henüz işlem kaydı bulunmamaktadır.");
        return;
    }

    let max_rows = (((body.h - 16.0) / 48.0).floor() as usize).max(1);
    draw_activity_rows(dwrite, target, body, state, accent, body.y + 8.0, 48.0, max_rows);
}

fn draw_toggle(
    target: &ID2D1RenderTarget,
    rect: Rect,
    on: bool,
    hovered: bool,
    accent: Color,
    accent_text: Color,
) {
    if on {
        fill_round(target, rect, 10.0, accent);
    } else {
        if hovered {
            fill_round(target, rect, 10.0, theme::SUBTLE);
        }
        stroke_round(target, rect, 10.0, theme::TEXT_SECONDARY);
    }
    let knob = Rect {
        x: if on { rect.x + 24.0 } else { rect.x + 4.0 },
        y: rect.y + 4.0,
        w: 12.0,
        h: 12.0,
    };
    fill_round(
        target,
        knob,
        6.0,
        if on { accent_text } else { theme::TEXT_SECONDARY },
    );
}

#[derive(Clone, Copy)]
enum SettingControl {
    Toggle { on: bool, id: WidgetId },
    DriveButton { drive: char, id: WidgetId },
    LanguageButton { label: &'static str, id: WidgetId },
}

impl SettingControl {
    fn id(self) -> Option<WidgetId> {
        match self {
            SettingControl::Toggle { id, .. }
            | SettingControl::DriveButton { id, .. }
            | SettingControl::LanguageButton { id, .. } => Some(id),
        }
    }
}

fn draw_settings_card(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    card_rect: Rect,
    title: &str,
    rows: &[(&str, &str, SettingControl)],
    state: &UiState,
    accent: Color,
    accent_text: Color,
) {
    card(target, card_rect);
    draw_text(
        dwrite,
        target,
        title,
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect {
            x: card_rect.x + 16.0,
            y: card_rect.y + 12.0,
            w: card_rect.w - 32.0,
            h: 20.0,
        },
        HAlign::Start,
        false,
    );

    for (index, (label, description, control)) in rows.iter().enumerate() {
        let row = widgets::settings_row(card_rect, index);
        let id = control.id();
        let is_hovered = id.is_some_and(|id| hovered(state, id));
        let is_pressed = id.is_some_and(|id| pressed(state, id));
        if is_hovered || is_pressed {
            fill_round(
                target,
                row,
                theme::RADIUS_CONTROL,
                if is_pressed {
                    with_alpha(theme::TEXT, 0.10)
                } else {
                    theme::SUBTLE
                },
            );
        }
        draw_text(
            dwrite,
            target,
            label,
            Face::Text,
            theme::FONT_BODY,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            theme::TEXT,
            Rect {
                x: row.x + 8.0,
                y: row.y + 8.0,
                w: row.w - 16.0 - 120.0,
                h: 20.0,
            },
            HAlign::Start,
            false,
        );
        draw_text(
            dwrite,
            target,
            description,
            Face::Text,
            theme::FONT_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::TEXT_TERTIARY,
            Rect {
                x: row.x + 8.0,
                y: row.y + 26.0,
                w: row.w - 16.0 - 120.0,
                h: 18.0,
            },
            HAlign::Start,
            false,
        );

        match control {
            SettingControl::Toggle { on, .. } => {
                draw_toggle(
                    target,
                    Rect {
                        x: row.right() - 16.0 - 40.0,
                        y: row.y + 16.0,
                        w: 40.0,
                        h: 20.0,
                    },
                    *on,
                    is_hovered,
                    accent,
                    accent_text,
                );
            }
            SettingControl::DriveButton { drive, id } => {
                let button = widgets::settings_control(card_rect, index, 64.0);
                let open = state.drive_menu_open;
                let fill = if pressed(state, *id) || open {
                    with_alpha(accent, 0.20)
                } else if hovered(state, *id) {
                    theme::CARD_HOVER
                } else {
                    theme::SUBTLE
                };
                fill_round(target, button, theme::RADIUS_CONTROL, fill);
                stroke_round(
                    target,
                    button,
                    theme::RADIUS_CONTROL,
                    if open { accent } else { theme::STROKE_STRONG },
                );
                draw_text(
                    dwrite,
                    target,
                    &format!("{drive}:"),
                    Face::Text,
                    theme::FONT_BODY,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    theme::TEXT,
                    Rect { x: button.x + 8.0, y: button.y, w: 32.0, h: button.h },
                    HAlign::Start,
                    true,
                );
                draw_icon(
                    dwrite,
                    target,
                    icons::CHEVRON,
                    12.0,
                    theme::TEXT_TERTIARY,
                    Rect { x: button.right() - 20.0, y: button.y + 8.0, w: 16.0, h: 16.0 },
                );
            }
            SettingControl::LanguageButton { label, id } => {
                let button = widgets::settings_control(card_rect, index, 84.0);
                let fill = if pressed(state, *id) {
                    with_alpha(accent, 0.20)
                } else if hovered(state, *id) {
                    theme::CARD_HOVER
                } else {
                    theme::SUBTLE
                };
                fill_round(target, button, theme::RADIUS_CONTROL, fill);
                stroke_round(target, button, theme::RADIUS_CONTROL, theme::STROKE_STRONG);
                draw_text(
                    dwrite,
                    target,
                    label,
                    Face::Text,
                    theme::FONT_BODY,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    theme::TEXT,
                    Rect { x: button.x + 6.0, y: button.y, w: 54.0, h: button.h },
                    HAlign::Start,
                    true,
                );
                draw_icon(
                    dwrite,
                    target,
                    icons::CHEVRON,
                    12.0,
                    theme::TEXT_TERTIARY,
                    Rect { x: button.right() - 20.0, y: button.y + 8.0, w: 16.0, h: 16.0 },
                );
            }
        }
    }
}

fn draw_saved(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
    accent_text: Color,
) {
    let card = widgets::saved_card(shell);
    fill_round(target, card, theme::RADIUS_CARD, theme::CARD);
    stroke_round(target, card, theme::RADIUS_CARD, theme::STROKE);
    if state.saved.is_empty() {
        empty_state(
            dwrite,
            target,
            card,
            icons::SAVED,
            "Kayıtlı cihaz bulunmamaktadır.",
        );
        draw_text(
            dwrite,
            target,
            "Cihaz bağlantısında otomatik bağlantıyı etkinleştirin.",
            Face::Text,
            theme::FONT_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::TEXT_TERTIARY,
            Rect {
                x: card.x + 24.0,
                y: card.y + card.h / 2.0 + 44.0,
                w: card.w - 48.0,
                h: 20.0,
            },
            HAlign::Center,
            false,
        );
        return;
    }

    let rows = ((card.h - 16.0) / 64.0).floor() as usize;
    for (index, saved) in state.saved.iter().take(rows.max(1)).enumerate() {
        let row = widgets::saved_row(card, index);
        if index > 0 {
            fill_rect(
                target,
                Rect { x: row.x, y: row.y - 4.0, w: row.w, h: 1.0 },
                theme::STROKE,
            );
        }
        draw_icon(
            dwrite,
            target,
            icons::PHONE,
            18.0,
            accent,
            Rect { x: row.x + 8.0, y: row.y + 18.0, w: 20.0, h: 20.0 },
        );
        draw_text(
            dwrite,
            target,
            &saved.name,
            Face::Text,
            theme::FONT_BODY,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            theme::TEXT,
            Rect { x: row.x + 40.0, y: row.y + 8.0, w: row.w - 144.0, h: 20.0 },
            HAlign::Start,
            false,
        );
        draw_text(
            dwrite,
            target,
            if saved.auto {
                "Otomatik bağlantı etkin · Gezgin'de açılır"
            } else {
                "Kayıtlı cihaz · otomatik bağlantı devre dışı"
            },
            Face::Text,
            theme::FONT_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::TEXT_TERTIARY,
            Rect { x: row.x + 40.0, y: row.y + 28.0, w: row.w - 144.0, h: 18.0 },
            HAlign::Start,
            false,
        );
        let forget = widgets::saved_forget(card, index);
        draw_button(
            dwrite,
            target,
            forget,
            icons::TRASH,
            "Kaldır",
            accent,
            accent_text,
            false,
            hovered(state, WidgetId::SavedForget(index as u8)),
            pressed(state, WidgetId::SavedForget(index as u8)),
        );
    }
}

fn draw_settings(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
    accent_text: Color,
) {
    let (left, right) = widgets::settings_cards(shell);
    let connection = [
        (
            "Arka planda çalış",
            "Pencere kapalıyken bağlantıyı ve cihaz keşfini sürdürür.",
            SettingControl::Toggle {
                on: state.background,
                id: WidgetId::ToggleBackground,
            },
        ),
        (
            "Otomatik bağlan",
            "Aynı cihaza otomatik olarak bağlanır.",
            SettingControl::Toggle {
                on: state.auto_connect,
                id: WidgetId::ToggleAuto,
            },
        ),
        (
            "Yeni cihaz bildirimi",
            "Yeni cihaz algılandığında bildirim gösterir.",
            SettingControl::Toggle {
                on: state.notifications,
                id: WidgetId::ToggleNotifications,
            },
        ),
    ];
    let app = [
        (
            "Açılışta başlat",
            "Windows oturum açılışında uygulamayı başlatır.",
            SettingControl::Toggle {
                on: state.startup,
                id: WidgetId::ToggleStartup,
            },
        ),
        (
            "Sürücü harfi",
            "Listeden boş bir sürücü harfi seçin.",
            SettingControl::DriveButton { drive: state.drive, id: WidgetId::DriveLetter },
        ),
        (
            "Dil",
            "Arayüz dili",
            SettingControl::LanguageButton {
                label: match state.language {
                    crate::ui::language::Language::English => "English",
                    crate::ui::language::Language::Turkish => "Türkçe",
                },
                id: WidgetId::ToggleLanguage,
            },
        ),
    ];
    draw_settings_card(
        dwrite, target, left, "Bağlantı", &connection, state, accent, accent_text,
    );
    draw_settings_card(
        dwrite, target, right, "Uygulama", &app, state, accent, accent_text,
    );
}

fn draw_about(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
    accent_text: Color,
    about_bitmap: Option<&ID2D1Bitmap>,
) {
    let card_rect = widgets::about_card(shell);
    card(target, card_rect);
    let inner_x = card_rect.x + widgets::ABOUT_INSET;
    let inner_y = card_rect.y + widgets::ABOUT_INSET;
    let inner_w = card_rect.w - widgets::ABOUT_INSET * 2.0;

    let tile = Rect { x: inner_x, y: inner_y, w: 48.0, h: 48.0 };
    if let Some(bitmap) = about_bitmap {
        let destination = D2D_RECT_F {
            left: tile.x,
            top: tile.y,
            right: tile.x + tile.w,
            bottom: tile.y + tile.h,
        };
        unsafe {
            let _ = target.DrawBitmap(
                bitmap,
                Some(&destination),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    } else {
        fill_round(target, tile, theme::RADIUS_CARD, accent);
        draw_icon(
            dwrite,
            target,
            icons::WIFI,
            22.0,
            Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            tile,
        );
    }

    draw_text(
        dwrite,
        target,
        about::APP_NAME,
        Face::Display,
        theme::FONT_SUBTITLE,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect { x: inner_x + 60.0, y: inner_y, w: inner_w - 60.0, h: 28.0 },
        HAlign::Start,
        false,
    );
    draw_text(
        dwrite,
        target,
        &crate::ui::language::format("Sürüm {}  ·  {}", &[about::VERSION, crate::ui::language::translate(about::TAGLINE)]),
        Face::Text,
        theme::FONT_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_SECONDARY,
        Rect { x: inner_x + 60.0, y: inner_y + 28.0, w: inner_w - 60.0, h: 18.0 },
        HAlign::Start,
        false,
    );
    draw_text(
        dwrite,
        target,
        about::DESCRIPTION,
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_SECONDARY,
        Rect { x: inner_x, y: inner_y + 60.0, w: inner_w, h: 20.0 },
        HAlign::Start,
        false,
    );
    let download = widgets::about_download(shell);
    draw_button(
        dwrite,
        target,
        download,
        icons::DOWNLOAD,
        "Android uygulaması",
        accent,
        accent_text,
        false,
        hovered(state, WidgetId::AboutDownload),
        pressed(state, WidgetId::AboutDownload),
    );
    let repository = widgets::about_repository(shell);
    draw_button(
        dwrite,
        target,
        repository,
        icons::CODE,
        "Kaynak Kod",
        accent,
        accent_text,
        false,
        hovered(state, WidgetId::AboutRepository),
        pressed(state, WidgetId::AboutRepository),
    );
    fill_rect(
        target,
        Rect { x: inner_x, y: inner_y + 88.0, w: inner_w, h: 1.0 },
        theme::STROKE,
    );
    draw_text(
        dwrite,
        target,
        "Üçüncü taraf bileşenler",
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect { x: inner_x, y: inner_y + 100.0, w: 240.0, h: 20.0 },
        HAlign::Start,
        false,
    );
    draw_text(
        dwrite,
        target,
        "Depoyu tarayıcıda açmak için tıklayın",
        Face::Text,
        theme::FONT_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_TERTIARY,
        Rect { x: inner_x + inner_w - 170.0, y: inner_y + 101.0, w: 170.0, h: 18.0 },
        HAlign::Start,
        false,
    );

    for (index, library) in about::LIBRARIES.iter().enumerate() {
        let cell = widgets::about_link(shell, index);
        let id = WidgetId::AboutLink(index as u8);
        let is_hovered = hovered(state, id);
        let is_pressed = pressed(state, id);
        if is_hovered || is_pressed {
            fill_round(
                target,
                cell,
                theme::RADIUS_CONTROL,
                if is_pressed {
                    with_alpha(theme::TEXT, 0.10)
                } else {
                    theme::SUBTLE
                },
            );
        }
        let license_w = text_width(
            dwrite,
            library.license,
            Face::Text,
            theme::FONT_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
        );
        draw_text(
            dwrite,
            target,
            library.name,
            Face::Text,
            theme::FONT_BODY,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            theme::TEXT,
            Rect { x: cell.x + 8.0, y: cell.y + 4.0, w: cell.w - 16.0 - license_w - 8.0, h: 18.0 },
            HAlign::Start,
            false,
        );
        draw_text(
            dwrite,
            target,
            library.license,
            Face::Text,
            theme::FONT_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::TEXT_TERTIARY,
            Rect {
                x: cell.x + cell.w - 8.0 - license_w,
                y: cell.y + 6.0,
                w: license_w + 2.0,
                h: 16.0,
            },
            HAlign::Start,
            false,
        );
        draw_text(
            dwrite,
            target,
            library.url.trim_start_matches("https://"),
            Face::Text,
            theme::FONT_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            accent,
            Rect { x: cell.x + 8.0, y: cell.y + 23.0, w: cell.w - 16.0, h: 16.0 },
            HAlign::Start,
            false,
        );
    }

    let startup = widgets::about_update_startup(shell);
    let startup_id = WidgetId::UpdateStartup;
    if hovered(state, startup_id) || pressed(state, startup_id) {
        fill_round(
            target,
            startup,
            theme::RADIUS_CONTROL,
            if pressed(state, startup_id) {
                with_alpha(theme::TEXT, 0.10)
            } else {
                theme::SUBTLE
            },
        );
    }
    draw_checkbox(
        dwrite,
        target,
        Rect { x: startup.x + 4.0, y: startup.y + 6.0, w: 20.0, h: 20.0 },
        !state.update.skip_startup,
        false,
        hovered(state, startup_id),
        pressed(state, startup_id),
        accent,
        accent_text,
    );
    draw_text(
        dwrite,
        target,
        "Açılışta güncellemeleri denetle",
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT,
        Rect { x: startup.x + 32.0, y: startup.y, w: startup.w - 40.0, h: startup.h },
        HAlign::Start,
        true,
    );
    let check = widgets::about_update_check(shell);
    if state.update.checking {
        draw_button(
            dwrite,
            target,
            check,
            icons::REFRESH,
            "Denetleniyor…",
            theme::CARD_HOVER,
            theme::TEXT_TERTIARY,
            true,
            false,
            false,
        );
    } else {
        draw_button(
            dwrite,
            target,
            check,
            icons::REFRESH,
            "Güncellemeleri denetle",
            accent,
            accent_text,
            false,
            hovered(state, WidgetId::UpdateCheck),
            pressed(state, WidgetId::UpdateCheck),
        );
    }
}

fn ellipsize(
    dwrite: &IDWriteFactory,
    value: &str,
    face: Face,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    max_width: f32,
) -> String {
    if text_width(dwrite, value, face, size, weight) <= max_width {
        return value.to_string();
    }
    let mut chars: Vec<char> = value.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let candidate: String = chars.iter().collect::<String>() + "…";
        if text_width(dwrite, &candidate, face, size, weight) <= max_width {
            return candidate;
        }
    }
    String::new()
}

fn clip_text_lines(text: &str, max_lines: usize, max_chars: usize) -> String {
    let mut out = Vec::new();
    let mut truncated = false;
    for line in text.lines() {
        if out.len() >= max_lines {
            truncated = true;
            break;
        }
        let chars: Vec<char> = line.chars().collect();
        if chars.len() > max_chars {
            let mut shortened: String = chars.into_iter().take(max_chars.saturating_sub(1)).collect();
            shortened.push('…');
            out.push(shortened);
            truncated = true;
        } else {
            out.push(line.to_string());
        }
    }
    if truncated && !out.is_empty() {
        if let Some(last) = out.last_mut() {
            if !last.ends_with('…') {
                let mut chars: Vec<char> = last.chars().collect();
                if chars.len() >= max_chars {
                    chars.pop();
                }
                last.clear();
                last.extend(chars);
                last.push('…');
            }
        }
    }
    out.join("\n")
}

fn format_download_size(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    }
}

fn draw_update_status(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
) {
    let Some(status) = state.update.status.as_ref() else {
        return;
    };
    let client_w = shell.content.right().max(320.0);
    let client_h = shell.nav.h.max(1.0);
    let width = 440.0f32.min(client_w - 32.0);
    let rect = Rect {
        x: (client_w - width) / 2.0,
        y: client_h - 24.0 - 44.0,
        w: width,
        h: 44.0,
    };
    fill_round(target, rect, theme::RADIUS_CARD, theme::LAYER);
    stroke_round(target, rect, theme::RADIUS_CARD, theme::STROKE_STRONG);
    let (glyph, color) = match status.tone {
        crate::ui::update::UpdateTone::Info => (icons::INFO, accent),
        crate::ui::update::UpdateTone::Success => (icons::CHECK, theme::SUCCESS),
        crate::ui::update::UpdateTone::Error => (icons::WARNING, theme::DANGER),
    };
    draw_icon(
        dwrite,
        target,
        glyph,
        16.0,
        color,
        Rect { x: rect.x + 14.0, y: rect.y, w: 16.0, h: rect.h },
    );
    let message = ellipsize(
        dwrite,
        &status.message,
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_NORMAL,
        rect.w - 52.0,
    );
    draw_text(
        dwrite,
        target,
        &message,
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT,
        Rect { x: rect.x + 40.0, y: rect.y, w: rect.w - 52.0, h: rect.h },
        HAlign::Start,
        true,
    );
}

fn draw_update_dialog(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
    accent_text: Color,
) {
    let Some(prompt) = state.update.prompt.as_ref() else {
        return;
    };
    let client_w = shell.content.right().max(1.0);
    let client_h = shell.nav.h.max(1.0);
    fill_rect(
        target,
        Rect { x: 0.0, y: 0.0, w: client_w, h: client_h },
        Color { r: 0.0, g: 0.0, b: 0.0, a: 0.55 },
    );
    let dialog = widgets::update_dialog_rect(shell, prompt.offer_skip);
    fill_round(target, dialog, theme::RADIUS_CARD, theme::CARD);
    stroke_round(target, dialog, theme::RADIUS_CARD, theme::STROKE_STRONG);

    let x = dialog.x;
    let y = dialog.y;
    let tile = Rect { x: x + 24.0, y: y + 24.0, w: 40.0, h: 40.0 };
    fill_round(target, tile, 20.0, with_alpha(accent, 0.16));
    draw_icon(dwrite, target, icons::DOWNLOAD, 18.0, accent, tile);
    draw_text(
        dwrite,
        target,
        "Güncelleme mevcut",
        Face::Display,
        theme::FONT_SUBTITLE,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect { x: x + 76.0, y: y + 21.0, w: dialog.w - 100.0, h: 26.0 },
        HAlign::Start,
        false,
    );
    let intro = crate::ui::language::format("NearMount v{} yüklenmeye hazır.", &[&prompt.info.latest_version]);
    draw_text(
        dwrite,
        target,
        &intro,
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_SECONDARY,
        Rect { x: x + 76.0, y: y + 48.0, w: dialog.w - 100.0, h: 18.0 },
        HAlign::Start,
        false,
    );

    let versions = Rect { x: x + 24.0, y: y + 80.0, w: dialog.w - 48.0, h: 64.0 };
    fill_round(target, versions, theme::RADIUS_CARD, theme::BG);
    stroke_round(target, versions, theme::RADIUS_CARD, theme::STROKE);
    draw_text(
        dwrite,
        target,
        "Yüklü sürüm",
        Face::Text,
        theme::FONT_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_SECONDARY,
        Rect { x: versions.x + 16.0, y: versions.y + 10.0, w: 150.0, h: 16.0 },
        HAlign::Start,
        false,
    );
    draw_text(
        dwrite,
        target,
        &format!("v{}", about::VERSION),
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect { x: versions.x + 16.0, y: versions.y + 30.0, w: 150.0, h: 20.0 },
        HAlign::Start,
        false,
    );
    draw_icon(
        dwrite,
        target,
        icons::CHEVRON,
        14.0,
        theme::TEXT_TERTIARY,
        Rect { x: versions.x + (versions.w - 20.0) / 2.0, y: versions.y + 22.0, w: 20.0, h: 20.0 },
    );
    let right_x = versions.x + versions.w / 2.0 + 14.0;
    let right_w = versions.right() - 16.0 - right_x;
    draw_text(
        dwrite,
        target,
        "Kullanılabilir sürüm",
        Face::Text,
        theme::FONT_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_SECONDARY,
        Rect { x: right_x, y: versions.y + 10.0, w: right_w, h: 16.0 },
        HAlign::Start,
        false,
    );
    let size = format_download_size(prompt.info.file_size);
    let latest = if size.is_empty() {
        format!("v{}", prompt.info.latest_version)
    } else {
        format!("v{}  ·  {size}", prompt.info.latest_version)
    };
    draw_text(
        dwrite,
        target,
        &latest,
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        accent,
        Rect { x: right_x, y: versions.y + 30.0, w: right_w, h: 20.0 },
        HAlign::Start,
        false,
    );

    draw_text(
        dwrite,
        target,
        "Sürüm notları",
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect { x: x + 24.0, y: y + 156.0, w: 200.0, h: 18.0 },
        HAlign::Start,
        false,
    );
    let notes_box = Rect { x: x + 24.0, y: y + 178.0, w: dialog.w - 48.0, h: 110.0 };
    fill_round(target, notes_box, theme::RADIUS_CARD, theme::BG);
    stroke_round(target, notes_box, theme::RADIUS_CARD, theme::STROKE);
    let notes_text = if prompt.info.release_notes.trim().is_empty() {
        "Bu sürüm için sürüm notu bulunmamaktadır.".to_string()
    } else {
        clip_text_lines(&prompt.info.release_notes, 6, 74)
    };
    draw_text(
        dwrite,
        target,
        &notes_text,
        Face::Text,
        theme::FONT_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_SECONDARY,
        Rect {
            x: notes_box.x + 12.0,
            y: notes_box.y + 9.0,
            w: notes_box.w - 24.0,
            h: notes_box.h - 16.0,
        },
        HAlign::Start,
        false,
    );

    if prompt.offer_skip {
        let row = widgets::update_dialog_skip_row(shell, true);
        let id = WidgetId::UpdateDialogSkip;
        if hovered(state, id) || pressed(state, id) {
            fill_round(
                target,
                row,
                theme::RADIUS_CONTROL,
                if pressed(state, id) {
                    with_alpha(theme::TEXT, 0.10)
                } else {
                    theme::SUBTLE
                },
            );
        }
        draw_checkbox(
            dwrite,
            target,
            Rect { x: row.x + 4.0, y: row.y + 4.0, w: 20.0, h: 20.0 },
            !state.update.skip_startup,
            false,
            hovered(state, id),
            pressed(state, id),
            accent,
            accent_text,
        );
        draw_text(
            dwrite,
            target,
            "Açılışta güncellemeleri denetle",
            Face::Text,
            theme::FONT_BODY,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::TEXT,
            Rect { x: row.x + 32.0, y: row.y, w: row.w - 40.0, h: row.h },
            HAlign::Start,
            true,
        );
    }

    let status_y = if prompt.offer_skip { y + 334.0 } else { y + 298.0 };
    if prompt.downloading {
        let track = Rect { x: x + 24.0, y: status_y + 4.0, w: dialog.w - 48.0, h: 6.0 };
        fill_round(target, track, 3.0, theme::STROKE);
        let filled = (track.w * prompt.progress.clamp(0.0, 1.0) as f32).max(0.0);
        if filled > 0.0 {
            fill_round(target, Rect { w: filled, ..track }, 3.0, accent);
        }
        draw_text(
            dwrite,
            target,
            &crate::ui::language::format("İndiriliyor… %{}", &[&prompt.percent().to_string()]),
            Face::Text,
            theme::FONT_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::TEXT_SECONDARY,
            Rect { x: x + 24.0, y: status_y + 14.0, w: dialog.w - 48.0, h: 16.0 },
            HAlign::Start,
            false,
        );
    } else if let Some(error) = prompt.error.as_deref() {
        draw_text(
            dwrite,
            target,
            error,
            Face::Text,
            theme::FONT_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::DANGER,
            Rect { x: x + 24.0, y: status_y + 2.0, w: dialog.w - 48.0, h: 30.0 },
            HAlign::Start,
            false,
        );
    }

    let close = widgets::update_dialog_close_button(shell, prompt.offer_skip);
    draw_button(
        dwrite,
        target,
        close,
        icons::CLOSE,
        "Daha sonra",
        accent,
        accent_text,
        false,
        hovered(state, WidgetId::UpdateNotNow),
        pressed(state, WidgetId::UpdateNotNow),
    );
    let install = widgets::update_dialog_install_button(shell, prompt.offer_skip);
    if prompt.downloading {
        draw_button(
            dwrite,
            target,
            install,
            icons::DOWNLOAD,
            "İndiriliyor…",
            theme::CARD_HOVER,
            theme::TEXT_TERTIARY,
            true,
            false,
            false,
        );
    } else {
        draw_button(
            dwrite,
            target,
            install,
            icons::DOWNLOAD,
            "İndir ve yükle",
            accent,
            accent_text,
            true,
            hovered(state, WidgetId::UpdateInstall),
            pressed(state, WidgetId::UpdateInstall),
        );
    }
}

fn draw_menu(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    hits: &[HitArea],
) {
    let Some(kind) = state.menu else {
        return;
    };
    let Some(anchor) = hits
        .iter()
        .find(|hit| {
            hit.id
                == match kind {
                    crate::ui::state::MenuKind::Header => WidgetId::HeaderSecondary,
                    crate::ui::state::MenuKind::Devices => WidgetId::DevicesMore,
                    crate::ui::state::MenuKind::Activity => WidgetId::ActivityMore,
                }
        })
        .map(|hit| hit.rect)
    else {
        return;
    };
    let menu = widgets::menu_rect(anchor, shell, kind);
    fill_round(target, menu, theme::RADIUS_CARD, theme::LAYER);
    stroke_round(target, menu, theme::RADIUS_CARD, theme::STROKE_STRONG);

    for (index, entry) in widgets::menu_entries(kind).iter().enumerate() {
        let item = widgets::menu_item_rect(menu, index);
        let id = WidgetId::MenuItem(index as u8);
        if hovered(state, id) || pressed(state, id) {
            fill_round(
                target,
                item,
                theme::RADIUS_CONTROL,
                if pressed(state, id) {
                    with_alpha(theme::TEXT, 0.10)
                } else {
                    theme::SUBTLE
                },
            );
        }
        draw_icon(
            dwrite,
            target,
            entry.glyph,
            16.0,
            theme::TEXT_SECONDARY,
            Rect {
                x: item.x + 12.0,
                y: item.y + 8.0,
                w: 16.0,
                h: 16.0,
            },
        );
        draw_text(
            dwrite,
            target,
            entry.label,
            Face::Text,
            theme::FONT_BODY,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::TEXT,
            Rect {
                x: item.x + 36.0,
                y: item.y,
                w: item.w - 44.0,
                h: item.h,
            },
            HAlign::Start,
            true,
        );
    }
}

fn draw_drive_menu(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
) {
    let Some(menu) = widgets::drive_menu_rect(shell, state) else {
        return;
    };
    fill_round(target, menu, theme::RADIUS_CARD, theme::LAYER);
    stroke_round(target, menu, theme::RADIUS_CARD, theme::STROKE_STRONG);

    let choices = state.drive_choices();
    if choices.is_empty() {
        draw_text(
            dwrite,
            target,
            "Boş harf yok",
            Face::Text,
            theme::FONT_CAPTION,
            DWRITE_FONT_WEIGHT_NORMAL,
            theme::TEXT_TERTIARY,
            Rect {
                x: menu.x + 8.0,
                y: menu.y + 4.0,
                w: menu.w - 16.0,
                h: 32.0,
            },
            HAlign::Center,
            true,
        );
        return;
    }

    let max_scroll = choices.len().saturating_sub(DRIVE_MENU_VISIBLE_ROWS);
    let start = state.drive_scroll.min(max_scroll);
    for (slot, letter) in choices
        .iter()
        .skip(start)
        .take(DRIVE_MENU_VISIBLE_ROWS)
        .enumerate()
    {
        let item = widgets::drive_menu_item_rect(menu, slot);
        let id = WidgetId::DriveOption(*letter);
        let selected = *letter == state.drive;
        if selected {
            fill_round(target, item, theme::RADIUS_CONTROL, with_alpha(accent, 0.16));
        } else if hovered(state, id) || pressed(state, id) {
            fill_round(
                target,
                item,
                theme::RADIUS_CONTROL,
                if pressed(state, id) {
                    with_alpha(theme::TEXT, 0.10)
                } else {
                    theme::SUBTLE
                },
            );
        }
        draw_text(
            dwrite,
            target,
            &format!("{letter}:"),
            Face::Text,
            theme::FONT_BODY,
            if selected {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            },
            theme::TEXT,
            Rect {
                x: item.x + 8.0,
                y: item.y,
                w: item.w - 30.0,
                h: item.h,
            },
            HAlign::Start,
            true,
        );
        if selected {
            draw_icon(
                dwrite,
                target,
                icons::CHECK,
                12.0,
                accent,
                Rect {
                    x: item.right() - 22.0,
                    y: item.y + 10.0,
                    w: 12.0,
                    h: 12.0,
                },
            );
        }
    }

    let total = choices.len();
    if total > DRIVE_MENU_VISIBLE_ROWS {
        let track = Rect {
            x: menu.right() - 9.0,
            y: menu.y + 4.0,
            w: 4.0,
            h: menu.h - 8.0,
        };
        fill_round(target, track, 2.0, theme::STROKE);
        let visible = DRIVE_MENU_VISIBLE_ROWS as f32;
        let max_scroll = (total - DRIVE_MENU_VISIBLE_ROWS) as f32;
        let thumb_h = (track.h * visible / total as f32).max(16.0);
        let travel = (track.h - thumb_h).max(0.0);
        let offset = if max_scroll > 0.0 {
            (state.drive_scroll.min(total - DRIVE_MENU_VISIBLE_ROWS) as f32 / max_scroll) * travel
        } else {
            0.0
        };
        fill_round(
            target,
            Rect {
                x: track.x,
                y: track.y + offset,
                w: track.w,
                h: thumb_h,
            },
            2.0,
            accent,
        );
    }
}

fn draw_focus(
    target: &ID2D1RenderTarget,
    state: &UiState,
    hits: &[HitArea],
) {
    if !state.keyboard {
        return;
    }
    let Some(focus) = state.focus else {
        return;
    };
    let Some(rect) = hits.iter().find(|hit| hit.id == focus).map(|hit| hit.rect) else {
        return;
    };
    let radius = if matches!(focus, WidgetId::Nav(_)) || focus == WidgetId::Quit {
        theme::RADIUS_CONTROL
    } else {
        theme::RADIUS_CONTROL
    };
    stroke_round_w(
        target,
        inflate(rect, 3.0),
        radius + 3.0,
        Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        },
        1.0,
    );
    stroke_round_w(
        target,
        inflate(rect, 1.0),
        radius + 1.0,
        theme::FOCUS,
        2.0,
    );
}

#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
fn draw_sheet(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    accent: Color,
    accent_text: Color,
) {
    let Some(index) = state.sheet else { return };
    let Some(device) = state.devices.get(index) else { return };
    let s = widgets::sheet(shell);
    fill_round(target, s, theme::RADIUS_CARD, theme::CARD);
    stroke_round(target, s, theme::RADIUS_CARD, theme::STROKE_STRONG);

    draw_text(
        dwrite,
        target,
        "Cihaz bağlantısı",
        Face::Display,
        theme::FONT_SUBTITLE,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect { x: s.x + 24.0, y: s.y + 16.0, w: s.w - 80.0, h: 28.0 },
        HAlign::Start,
        false,
    );
    let close = widgets::sheet_close(s);
    draw_icon_button(
        dwrite,
        target,
        close,
        icons::CLOSE,
        hovered(state, WidgetId::SheetClose),
        pressed(state, WidgetId::SheetClose),
    );

    draw_text(
        dwrite,
        target,
        device.label(),
        Face::Display,
        theme::FONT_SUBTITLE,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        theme::TEXT,
        Rect { x: s.x + 24.0, y: s.y + 64.0, w: s.w - 48.0, h: 28.0 },
        HAlign::Start,
        false,
    );
    draw_text(
        dwrite,
        target,
        &device.name,
        Face::Text,
        theme::FONT_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT_SECONDARY,
        Rect { x: s.x + 24.0, y: s.y + 92.0, w: s.w - 48.0, h: 18.0 },
        HAlign::Start,
        false,
    );

    let status_text = match &state.connection {
        Connection::Idle => "Bağlantıya hazır".to_string(),
        Connection::Connecting => "Bağlanıyor…".to_string(),
        Connection::Mounted(drive) => crate::ui::language::format("Bağlı · {drive}:", &[&drive.to_string()]),
        Connection::Error(message) => message.clone(),
    };
    draw_text(
        dwrite,
        target,
        &status_text,
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_NORMAL,
        if matches!(state.connection, Connection::Error(_)) {
            theme::DANGER
        } else {
            theme::TEXT_SECONDARY
        },
        Rect { x: s.x + 24.0, y: s.y + 148.0, w: s.w - 48.0, h: 20.0 },
        HAlign::Start,
        false,
    );

    let auto = widgets::sheet_auto(s);
    let auto_on = state.saved_auto(&device.id);
    if hovered(state, WidgetId::SheetAuto) || pressed(state, WidgetId::SheetAuto) {
        fill_round(target, auto, theme::RADIUS_CONTROL, theme::SUBTLE);
    }
    draw_text(
        dwrite,
        target,
        "Bu cihaza otomatik bağlan",
        Face::Text,
        theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_NORMAL,
        theme::TEXT,
        Rect { x: auto.x + 8.0, y: auto.y, w: auto.w - 64.0, h: auto.h },
        HAlign::Start,
        true,
    );
    draw_toggle(
        target,
        Rect { x: auto.right() - 56.0, y: auto.y + 10.0, w: 40.0, h: 20.0 },
        auto_on,
        hovered(state, WidgetId::SheetAuto),
        accent,
        accent_text,
    );

    let primary = widgets::sheet_primary(s);
    let secondary = widgets::sheet_secondary(s);
    match state.connection {
        Connection::Mounted(_) => {
            draw_button(
                dwrite, target, primary, icons::FOLDER, "Gezginde aç", accent, accent_text, true,
                hovered(state, WidgetId::SheetPrimary), pressed(state, WidgetId::SheetPrimary),
            );
            draw_button(
                dwrite, target, secondary, icons::POWER, "Bağlantıyı kes", accent, accent_text, false,
                hovered(state, WidgetId::SheetSecondary), pressed(state, WidgetId::SheetSecondary),
            );
        }
        Connection::Connecting => {
            draw_button(
                dwrite, target, secondary, icons::CLOSE, "İptal", accent, accent_text, false,
                hovered(state, WidgetId::SheetSecondary), pressed(state, WidgetId::SheetSecondary),
            );
        }
        _ => {
            draw_button(
                dwrite, target, primary, icons::LINK, "Bağlan", accent, accent_text, true,
                hovered(state, WidgetId::SheetPrimary), pressed(state, WidgetId::SheetPrimary),
            );
        }
    }
}

fn draw_shell(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    shell: &Shell,
    state: &UiState,
    hits: &[HitArea],
    accent: Color,
    accent_text: Color,
    about_bitmap: Option<&ID2D1Bitmap>,
) {
    draw_nav(dwrite, target, shell, state, accent);
    draw_header(dwrite, target, shell, state);
    match state.view {
        View::Connection => {
            draw_connection(dwrite, target, shell, state, accent, accent_text);
        }
        View::Activity => {
            draw_infobar(dwrite, target, shell, state, accent);
            draw_activity(dwrite, target, shell, state, accent);
        }
        View::Saved => {
            draw_saved(dwrite, target, shell, state, accent, accent_text);
        }
        View::About => {
            draw_about(dwrite, target, shell, state, accent, accent_text, about_bitmap);
        }
        View::Settings => {
            draw_settings(dwrite, target, shell, state, accent, accent_text);
        }
    }
    draw_menu(dwrite, target, shell, state, hits);
    draw_drive_menu(dwrite, target, shell, state, accent);
    draw_update_status(dwrite, target, shell, state, accent);
    draw_update_dialog(dwrite, target, shell, state, accent, accent_text);
    draw_focus(target, state, hits);
}


#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectMode {
    #[default]
    Quick,
    Secure,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlyoutPage {
    #[default]
    Connect,
    Pairing,
    Result,
    Devices,
}

#[derive(Clone, Debug, Default)]
pub struct FlyoutDevice {
    pub name: String,
    pub status: String,
}

pub const FLYOUT_DEVICE_ROWS: usize = 6;

#[derive(Clone, Debug, Default)]
pub struct FlyoutView {
    pub name: String,
    pub devices: Vec<FlyoutDevice>,
    pub status: String,
    pub auto: bool,
    pub auto_open: bool,
    pub mounted: bool,
    pub connecting: bool,
    pub mode: ConnectMode,
    pub page: FlyoutPage,
    pub code: String,
    pub result_ok: bool,
    pub result_drive: String,
    pub result_error: String,
    pub focus: u8,
    pub focus_visible: bool,
    pub tick: u64,
    pub hover: u8,
    pub pressed: u8,
}

pub const FLYOUT_HEIGHT: i32 = 500;

pub fn flyout_height() -> i32 {
    FLYOUT_HEIGHT
}

// WinUI 3 / Fluent 2 role tokens, sourced from the same theme as the shell.
const UI_BG: Color = theme::BG;
const UI_CARD: Color = theme::CARD;
const UI_HOVER: Color = theme::CARD_HOVER;
const UI_PRESSED: Color = Color { r: 0.2353, g: 0.2353, b: 0.2353, a: 1.0 };
const UI_STROKE: Color = theme::STROKE_STRONG;
const UI_TEXT: Color = theme::TEXT;
const UI_TEXT_2: Color = theme::TEXT_SECONDARY;
const UI_TERTIARY: Color = theme::TEXT_TERTIARY;
const UI_SUCCESS: Color = theme::SUCCESS;
const UI_ERROR: Color = theme::DANGER;
const UI_WHITE: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };

pub fn flyout_hit(x: f32, y: f32, view: &FlyoutView) -> u8 {
    let hit = |r: Rect| x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h;
    match view.page {
        FlyoutPage::Devices => {
            if hit(Rect { x: 272.0, y: 16.0, w: 32.0, h: 32.0 }) {
                1
            } else {
                for index in 0..view.devices.len().min(FLYOUT_DEVICE_ROWS) {
                    let top = 84.0 + index as f32 * 64.0;
                    if hit(Rect { x: 16.0, y: top, w: 288.0, h: 56.0 }) {
                        return 10 + index as u8;
                    }
                }
                0
            }
        }
        FlyoutPage::Connect => {
            if hit(Rect { x: 272.0, y: 16.0, w: 32.0, h: 32.0 }) {
                1
            } else if hit(Rect { x: 16.0, y: 128.0, w: 288.0, h: 72.0 }) {
                5
            } else if hit(Rect { x: 16.0, y: 208.0, w: 288.0, h: 72.0 }) {
                6
            } else if hit(Rect { x: 16.0, y: 344.0, w: 288.0, h: 32.0 }) {
                4
            } else if view.mounted
                && hit(Rect { x: 16.0, y: 384.0, w: 288.0, h: 44.0 })
            {
                3
            } else if view.connecting && hit(Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 }) {
                3
            } else if hit(Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 }) {
                2
            } else {
                0
            }
        }
        FlyoutPage::Pairing => {
            if hit(Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 }) {
                3
            } else {
                0
            }
        }
        FlyoutPage::Result => {
            if hit(Rect { x: 16.0, y: 216.0, w: 288.0, h: 36.0 }) {
                4
            } else if hit(Rect { x: 16.0, y: 384.0, w: 288.0, h: 44.0 }) {
                2
            } else if hit(Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 }) {
                3
            } else {
                0
            }
        }
    }
}

fn draw_radio(target: &ID2D1HwndRenderTarget, circle: Rect, selected: bool, hover: bool, accent: Color) {
    if hover {
        fill_round(target, circle, 10.0, UI_HOVER);
    }
    let border = if selected {
        accent
    } else if hover {
        UI_TEXT_2
    } else {
        UI_TERTIARY
    };
    stroke_round_w(target, circle, 10.0, border, if selected { 2.0 } else { 1.0 });
    if selected {
        fill_round(
            target,
            Rect { x: circle.x + 6.0, y: circle.y + 6.0, w: 8.0, h: 8.0 },
            4.0,
            accent,
        );
    }
}

fn draw_qr(target: &ID2D1HwndRenderTarget, area: Rect, code: &str) {
    fill_round(target, area, theme::RADIUS_CARD, UI_WHITE);
    let Ok(qr) = qrcode::QrCode::new(code.as_bytes()) else {
        return;
    };
    let colors = qr.to_colors();
    let count = qr.width() as f32;
    let quiet = 8.0;
    let inner = area.w - quiet * 2.0;
    let module = inner / count;
    for y in 0..qr.width() {
        for x in 0..qr.width() {
            if colors[y * qr.width() + x] == qrcode::types::Color::Dark {
                fill_rect(
                    target,
                    Rect {
                        x: area.x + quiet + x as f32 * module,
                        y: area.y + quiet + y as f32 * module,
                        w: module + 0.15,
                        h: module + 0.15,
                    },
                    Color { r: 0.063, g: 0.063, b: 0.063, a: 1.0 },
                );
            }
        }
    }
}

fn draw_progress_ring(target: &ID2D1HwndRenderTarget, area: Rect, accent: Color, tick: u64) {
    let cx = area.x + area.w / 2.0;
    let cy = area.y + area.h / 2.0;
    let radius = 12.5;
    let dots = 10u64;
    let head = tick % dots;
    for index in 0..dots {
        let angle = (index as f32 / dots as f32) * std::f32::consts::TAU
            - std::f32::consts::FRAC_PI_2;
        let cx_dot = cx + angle.cos() * radius;
        let cy_dot = cy + angle.sin() * radius;
        let age = (head + dots - index) % dots;
        let alpha = match age {
            0 => 1.0,
            1 => 0.85,
            2 => 0.65,
            3 => 0.45,
            4 => 0.28,
            _ => 0.14,
        };
        fill_round(
            target,
            Rect { x: cx_dot - 2.0, y: cy_dot - 2.0, w: 4.0, h: 4.0 },
            2.0,
            Color { r: accent.r, g: accent.g, b: accent.b, a: alpha },
        );
    }
}

fn focus_ring(target: &ID2D1HwndRenderTarget, rect: Rect, radius: f32, _accent: Color) {
    let outer = Rect { x: rect.x - 3.0, y: rect.y - 3.0, w: rect.w + 6.0, h: rect.h + 6.0 };
    stroke_round_w(target, outer, radius + 3.0, UI_WHITE, 2.0);
    let inner = Rect { x: rect.x - 1.0, y: rect.y - 1.0, w: rect.w + 2.0, h: rect.h + 2.0 };
    stroke_round_w(target, inner, radius + 1.0, Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, 1.0);
}

fn focus_rect(view: &FlyoutView) -> Option<(Rect, f32)> {
    match view.page {
        FlyoutPage::Devices => {
            if view.focus == 1 {
                Some((Rect { x: 272.0, y: 16.0, w: 32.0, h: 32.0 }, 8.0))
            } else if view.focus >= 10 {
                let index = (view.focus - 10) as usize;
                if index < view.devices.len().min(FLYOUT_DEVICE_ROWS) {
                    Some((
                        Rect { x: 16.0, y: 84.0 + index as f32 * 64.0, w: 288.0, h: 56.0 },
                        8.0,
                    ))
                } else {
                    None
                }
            } else {
                None
            }
        }
        FlyoutPage::Connect => match view.focus {
            1 => Some((Rect { x: 272.0, y: 16.0, w: 32.0, h: 32.0 }, 8.0)),
            4 => Some((Rect { x: 16.0, y: 344.0, w: 288.0, h: 32.0 }, 4.0)),
            5 => Some((Rect { x: 16.0, y: 128.0, w: 288.0, h: 72.0 }, 8.0)),
            6 => Some((Rect { x: 16.0, y: 208.0, w: 288.0, h: 72.0 }, 8.0)),
            4 => Some((Rect { x: 16.0, y: 344.0, w: 288.0, h: 32.0 }, 4.0)),
            7 if view.auto => Some((Rect { x: 16.0, y: 384.0, w: 288.0, h: 32.0 }, 4.0)),
            3 if view.mounted => {
                Some((Rect { x: 16.0, y: 384.0, w: 288.0, h: 44.0 }, 4.0))
            }
            3 if view.connecting => {
                Some((Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 }, 4.0))
            }
            2 => Some((Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 }, 4.0)),
            _ => None,
        },
        FlyoutPage::Pairing => Some((Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 }, 4.0)),
        FlyoutPage::Result => match view.focus {
            4 => Some((Rect { x: 16.0, y: 216.0, w: 288.0, h: 36.0 }, 8.0)),
            5 => Some((Rect { x: 16.0, y: 256.0, w: 288.0, h: 36.0 }, 8.0)),
            2 => Some((Rect { x: 16.0, y: 384.0, w: 288.0, h: 44.0 }, 4.0)),
            3 => Some((Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 }, 4.0)),
            _ => None,
        },
    }
}

pub fn paint_flyout(hwnd: HWND, view: &FlyoutView) -> Result<()> {
    let factory: ID2D1Factory =
        unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
    let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
    let mut rect = RECT::default();
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rect)? };
    let width = (rect.right - rect.left).max(1) as u32;
    let height = (rect.bottom - rect.top).max(1) as u32;
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) } as f32;
    let scale = dpi / 96.0;
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_UNKNOWN,
            alphaMode: D2D1_ALPHA_MODE_UNKNOWN,
        },
        ..Default::default()
    };
    let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES {
        hwnd,
        pixelSize: D2D_SIZE_U { width, height },
        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
    };
    let target = unsafe { factory.CreateHwndRenderTarget(&props, &hp)? };
    unsafe { target.SetDpi(dpi, dpi) };
    let card = Rect {
        x: 0.0,
        y: 0.0,
        w: width as f32 / scale,
        h: height as f32 / scale,
    };
    let hov = |id: u8| view.hover == id || view.pressed == id;
    let accent = system_accent().unwrap_or(theme::ACCENT);
    let accent_text = on_accent(accent);
    unsafe {
        target.BeginDraw();
        target.Clear(Some(&d2d(UI_BG)));
        fill_round(&target, card, theme::RADIUS_CARD, UI_BG);
        stroke_round(&target, card, theme::RADIUS_CARD, UI_STROKE);
    }

    match view.page {
        FlyoutPage::Devices => {
            draw_text(
                &dwrite, &target, "Cihazlar", Face::Display, theme::FONT_SUBTITLE,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, UI_TEXT,
                Rect { x: 16.0, y: 16.0, w: 240.0, h: 28.0 }, HAlign::Start, false,
            );
            draw_icon_button(
                &dwrite, &target, Rect { x: 272.0, y: 16.0, w: 32.0, h: 32.0 },
                icons::CLOSE, hov(1), view.pressed == 1,
            );
            draw_text(
                &dwrite, &target, "Aynı ağdaki cihazlar burada listelenir.", Face::Text,
                theme::FONT_CAPTION, DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
                Rect { x: 16.0, y: 52.0, w: 288.0, h: 20.0 }, HAlign::Start, false,
            );
            if view.devices.is_empty() {
                draw_icon(
                    &dwrite, &target, icons::PHONE, 32.0, UI_TERTIARY,
                    Rect { x: 144.0, y: 196.0, w: 32.0, h: 32.0 },
                );
                draw_text(
                    &dwrite, &target, "Cihaz bekleniyor", Face::Text, theme::FONT_BODY,
                    DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
                    Rect { x: 16.0, y: 244.0, w: 288.0, h: 40.0 }, HAlign::Center, true,
                );
            } else {
                for (index, device) in view.devices.iter().take(FLYOUT_DEVICE_ROWS).enumerate() {
                    let id = 10 + index as u8;
                    let rect = Rect { x: 16.0, y: 84.0 + index as f32 * 64.0, w: 288.0, h: 56.0 };
                    if hov(id) {
                        fill_round(&target, rect, theme::RADIUS_CARD, UI_HOVER);
                        stroke_round(&target, rect, theme::RADIUS_CARD, UI_STROKE);
                    } else {
                        fill_round(&target, rect, theme::RADIUS_CARD, UI_CARD);
                        stroke_round(&target, rect, theme::RADIUS_CARD, UI_STROKE);
                    }
                    draw_icon(
                        &dwrite, &target, icons::PHONE, 18.0, UI_TEXT_2,
                        Rect { x: rect.x + 14.0, y: rect.y + 19.0, w: 18.0, h: 18.0 },
                    );
                    draw_text(
                        &dwrite, &target, &device.name, Face::Text, theme::FONT_BODY,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD, UI_TEXT,
                        Rect { x: rect.x + 44.0, y: rect.y + 9.0, w: 216.0, h: 20.0 },
                        HAlign::Start, false,
                    );
                    draw_text(
                        &dwrite, &target, &device.status, Face::Text, theme::FONT_CAPTION,
                        DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
                        Rect { x: rect.x + 44.0, y: rect.y + 30.0, w: 216.0, h: 18.0 },
                        HAlign::Start, false,
                    );
                    draw_icon(
                        &dwrite, &target, icons::CHEVRON, 12.0, UI_TEXT_2,
                        Rect { x: rect.right() - 26.0, y: rect.y + 22.0, w: 12.0, h: 12.0 },
                    );
                }
            }
        }
        FlyoutPage::Connect => {
            draw_text(
                &dwrite, &target, "Cihaz bağlantısı", Face::Display, theme::FONT_SUBTITLE,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, UI_TEXT,
                Rect { x: 16.0, y: 16.0, w: 240.0, h: 28.0 }, HAlign::Start, false,
            );
            draw_icon_button(
                &dwrite, &target, Rect { x: 272.0, y: 16.0, w: 32.0, h: 32.0 },
                icons::CLOSE, hov(1), view.pressed == 1,
            );
            draw_text(
                &dwrite, &target, &view.name, Face::Text, theme::FONT_BODY,
                DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
                Rect { x: 16.0, y: 56.0, w: 288.0, h: 20.0 }, HAlign::Start, false,
            );
            draw_text(
                &dwrite, &target, "Bağlantı türü", Face::Text, theme::FONT_CAPTION,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, UI_TEXT_2,
                Rect { x: 16.0, y: 96.0, w: 288.0, h: 16.0 }, HAlign::Start, false,
            );
            let quick = Rect { x: 16.0, y: 128.0, w: 288.0, h: 72.0 };
            let secure = Rect { x: 16.0, y: 208.0, w: 288.0, h: 72.0 };
            draw_option_card(
                &dwrite, &target, quick, 5, view, true, "Hızlı bağlantı",
                "Diğer cihaz onayladığında bağlantı kurulur.", accent,
            );
            draw_option_card(
                &dwrite, &target, secure, 6, view, false, "Güvenli bağlantı",
                "QR kodu veya doğrulama koduyla güvenli bağlanın.", accent,
            );
            let info = Rect { x: 16.0, y: 296.0, w: 288.0, h: 40.0 };
            fill_round(&target, info, theme::RADIUS_CONTROL, UI_CARD);
            stroke_round(&target, info, theme::RADIUS_CONTROL, UI_STROKE);
            draw_icon(
                &dwrite,
                &target,
                icons::INFO,
                16.0,
                accent,
                Rect { x: info.x + 8.0, y: info.y, w: 16.0, h: info.h },
            );
            draw_text(
                &dwrite, &target,
                if view.mode == ConnectMode::Secure {
                    "Bağlan'a bastığınızda tek kullanımlık QR kodu ve doğrulama kodu gösterilir."
                } else {
                    "Bağlan'a bastığınızda iki cihazda aynı doğrulama kodu görüntülenir."
                },
                Face::Text, theme::FONT_CAPTION, DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
                Rect { x: info.x + 30.0, y: info.y, w: info.w - 38.0, h: info.h },
                HAlign::Start, true,
            );

            let auto_row = Rect { x: 16.0, y: 344.0, w: 288.0, h: 32.0 };
            if hov(4) {
                fill_round(&target, auto_row, theme::RADIUS_CONTROL, UI_HOVER);
            }
            draw_checkbox(
                &dwrite, &target, Rect { x: 24.0, y: 350.0, w: 20.0, h: 20.0 },
                view.auto, false, view.hover == 4, view.pressed == 4, accent, accent_text,
            );
            draw_text(
                &dwrite, &target, "Bu cihaza otomatik bağlan", Face::Text, theme::FONT_BODY,
                DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT,
                Rect { x: 52.0, y: 344.0, w: 252.0, h: 32.0 }, HAlign::Start, true,
            );

            if view.mounted {
                draw_button(
                    &dwrite, &target, Rect { x: 16.0, y: 384.0, w: 288.0, h: 44.0 },
                    icons::POWER, "Bağlantıyı kes", accent, accent_text, false, hov(3),
                    view.pressed == 3,
                );
                draw_button(
                    &dwrite, &target, Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 },
                    icons::FOLDER, "Gezginde aç", accent, accent_text, true, hov(2),
                    view.pressed == 2,
                );
            } else if view.connecting {
                draw_button(
                    &dwrite, &target, Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 },
                    icons::CLOSE, "İptal", accent, accent_text, false, hov(3),
                    view.pressed == 3,
                );
            } else {
                let label = if view.mode == ConnectMode::Secure {
                    "Güvenli bağlan"
                } else {
                    "Bağlan"
                };
                draw_button(
                    &dwrite, &target, Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 },
                    icons::LINK, label, accent, accent_text, true, hov(2), view.pressed == 2,
                );
            }
        }
        FlyoutPage::Pairing => {
            draw_text(
                &dwrite, &target, "Eşleştirme", Face::Display, theme::FONT_SUBTITLE,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, UI_TEXT,
                Rect { x: 16.0, y: 16.0, w: 288.0, h: 28.0 }, HAlign::Start, false,
            );
            draw_text(
                &dwrite, &target,
                if view.mode == ConnectMode::Secure {
                    "Güvenli bağlantı"
                } else {
                    "Hızlı bağlantı"
                },
                Face::Text, theme::FONT_BODY, DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
                Rect { x: 16.0, y: 56.0, w: 288.0, h: 20.0 }, HAlign::Start, false,
            );
            if view.mode == ConnectMode::Secure {
                draw_qr(
                    &target, Rect { x: 72.0, y: 80.0, w: 176.0, h: 176.0 },
                    &view.code,
                );
                draw_text(
                    &dwrite, &target, "veya kodu diğer cihaza girin", Face::Text,
                    theme::FONT_CAPTION, DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
                    Rect { x: 16.0, y: 264.0, w: 288.0, h: 20.0 }, HAlign::Center, false,
                );
                draw_text(
                    &dwrite, &target, &view.code, Face::Display, 24.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD, UI_TEXT,
                    Rect { x: 16.0, y: 288.0, w: 288.0, h: 32.0 }, HAlign::Center, false,
                );
                draw_text(
                    &dwrite, &target, "Kod tek kullanımlıktır.", Face::Text,
                    theme::FONT_CAPTION, DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
                    Rect { x: 16.0, y: 328.0, w: 288.0, h: 20.0 }, HAlign::Center, false,
                );
            } else {
                draw_text(
                    &dwrite, &target, &view.name, Face::Text, theme::FONT_BODY,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD, UI_TEXT,
                    Rect { x: 16.0, y: 84.0, w: 288.0, h: 24.0 }, HAlign::Start, false,
                );
                draw_text(
                    &dwrite, &target, "Doğrulama kodu", Face::Text, theme::FONT_CAPTION,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD, UI_TEXT_2,
                    Rect { x: 16.0, y: 116.0, w: 288.0, h: 18.0 }, HAlign::Center, false,
                );
                let code_card = Rect { x: 60.0, y: 140.0, w: 200.0, h: 76.0 };
                fill_round(&target, code_card, theme::RADIUS_CARD, UI_CARD);
                stroke_round_w(&target, code_card, theme::RADIUS_CARD, accent, 1.0);
                let code_text = if view.code.is_empty() {
                    "••••-••••"
                } else {
                    view.code.as_str()
                };
                draw_text(
                    &dwrite, &target, code_text, Face::Display, 26.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    if view.code.is_empty() { UI_TERTIARY } else { UI_TEXT },
                    code_card, HAlign::Center, true,
                );
                draw_text(
                    &dwrite, &target, "Doğrulama kodunu diğer cihazda da onaylayın.", Face::Text,
                    theme::FONT_CAPTION, DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
                    Rect { x: 16.0, y: 228.0, w: 288.0, h: 20.0 }, HAlign::Center, false,
                );
                draw_progress_ring(
                    &target, Rect { x: 144.0, y: 276.0, w: 32.0, h: 32.0 }, accent, view.tick,
                );
                draw_text(
                    &dwrite, &target, "Onay bekleniyor…", Face::Text, theme::FONT_CAPTION,
                    DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
                    Rect { x: 16.0, y: 324.0, w: 288.0, h: 20.0 }, HAlign::Center, false,
                );
            }
            draw_button(
                &dwrite, &target, Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 },
                icons::CLOSE, "İptal", accent, accent_text, false, hov(3),
                view.pressed == 3,
            );
        }
        FlyoutPage::Result => {
            let (glyph, color, title, body) = if view.result_ok {
                (icons::CHECK, UI_SUCCESS, "Bağlantı kuruldu", view.result_drive.clone())
            } else {
                (icons::WARNING, UI_ERROR, "Bağlantı kurulamadı", view.result_error.clone())
            };
            fill_round(
                &target, Rect { x: 136.0, y: 64.0, w: 48.0, h: 48.0 }, 24.0,
                Color { r: color.r, g: color.g, b: color.b, a: 0.14 },
            );
            draw_icon(
                &dwrite, &target, glyph, 26.0, color,
                Rect { x: 136.0, y: 64.0, w: 48.0, h: 48.0 },
            );
            draw_text(
                &dwrite, &target, title, Face::Display, theme::FONT_SUBTITLE,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, UI_TEXT,
                Rect { x: 16.0, y: 128.0, w: 288.0, h: 28.0 }, HAlign::Center, false,
            );
            draw_text(
                &dwrite, &target, &body, Face::Text, theme::FONT_BODY,
                DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
                Rect { x: 16.0, y: 160.0, w: 288.0, h: 40.0 }, HAlign::Center, false,
            );
            if view.result_ok {
                draw_text(
                    &dwrite, &target, "Bağlantı sonrası", Face::Text, theme::FONT_CAPTION,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD, UI_TEXT_2,
                    Rect { x: 16.0, y: 202.0, w: 288.0, h: 16.0 }, HAlign::Start, false,
                );
                if hov(4) {
                    fill_round(&target, Rect { x: 16.0, y: 220.0, w: 288.0, h: 32.0 }, theme::RADIUS_CONTROL, UI_HOVER);
                }
                draw_checkbox(
                    &dwrite, &target, Rect { x: 24.0, y: 226.0, w: 20.0, h: 20.0 },
                    view.auto_open, false, view.hover == 4,
                    view.pressed == 4, accent, accent_text,
                );
                draw_text(
                    &dwrite, &target, "Dosyaları otomatik aç", Face::Text, theme::FONT_BODY,
                    DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT,
                    Rect { x: 52.0, y: 220.0, w: 252.0, h: 32.0 }, HAlign::Start, true,
                );
            }
            let primary = if view.result_ok {
                (icons::FOLDER, "Gezginde aç")
            } else {
                (icons::REFRESH, "Yeniden dene")
            };
            draw_button(
                &dwrite, &target, Rect { x: 16.0, y: 384.0, w: 288.0, h: 44.0 },
                primary.0, primary.1, accent, accent_text, true, hov(2),
                view.pressed == 2,
            );
            draw_button(
                &dwrite, &target, Rect { x: 16.0, y: 440.0, w: 288.0, h: 44.0 },
                icons::CLOSE, "Kapat", accent, accent_text, false, hov(3),
                view.pressed == 3,
            );
        }
    }

    if view.focus_visible {
        if let Some((rect, radius)) = focus_rect(view) {
            focus_ring(&target, rect, radius, accent);
        }
    }
    unsafe {
        let _ = target.EndDraw(None, None);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_checkbox(
    dwrite: &IDWriteFactory,
    target: &ID2D1RenderTarget,
    rect: Rect,
    checked: bool,
    disabled: bool,
    hovered: bool,
    pressed: bool,
    accent: Color,
    accent_text: Color,
) {
    if disabled {
        let fill = if checked {
            with_alpha(accent, 0.28)
        } else {
            with_alpha(theme::TEXT, 0.03)
        };
        fill_round(target, rect, theme::RADIUS_CONTROL, fill);
        stroke_round(
            target,
            rect,
            theme::RADIUS_CONTROL,
            with_alpha(theme::TEXT, 0.14),
        );
        if checked {
            draw_icon(
                dwrite,
                target,
                icons::CHECK,
                12.0,
                with_alpha(theme::TEXT, 0.40),
                rect,
            );
        }
        return;
    }
    if checked {
        let fill = if pressed {
            mix(accent, Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, 0.10)
        } else if hovered {
            mix(accent, Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, 0.10)
        } else {
            accent
        };
        fill_round(target, rect, theme::RADIUS_CONTROL, fill);
        draw_icon(dwrite, target, icons::CHECK, 12.0, accent_text, rect);
    } else {
        let fill = if pressed {
            with_alpha(theme::TEXT, 0.10)
        } else if hovered {
            theme::CARD_HOVER
        } else {
            theme::SUBTLE
        };
        fill_round(target, rect, theme::RADIUS_CONTROL, fill);
        stroke_round(
            target,
            rect,
            theme::RADIUS_CONTROL,
            if hovered { UI_TEXT_2 } else { theme::TEXT_TERTIARY },
        );
    }
}

fn draw_option_card(
    dwrite: &IDWriteFactory,
    target: &ID2D1HwndRenderTarget,
    rect: Rect,
    id: u8,
    view: &FlyoutView,
    quick: bool,
    title: &str,
    description: &str,
    accent: Color,
) {
    let selected = if quick {
        view.mode == ConnectMode::Quick
    } else {
        view.mode == ConnectMode::Secure
    };
    let fill = if view.pressed == id {
        UI_PRESSED
    } else if view.hover == id {
        UI_HOVER
    } else {
        UI_CARD
    };
    fill_round(target, rect, theme::RADIUS_CARD, fill);
    if selected {
        stroke_round_w(target, rect, theme::RADIUS_CARD, accent, 2.0);
    } else {
        stroke_round(target, rect, theme::RADIUS_CARD, UI_STROKE);
    }
    let circle = Rect { x: rect.x + 16.0, y: rect.y + 26.0, w: 20.0, h: 20.0 };
    draw_radio(target, circle, selected, view.hover == id, accent);
    draw_text(
        dwrite, target, title, Face::Text, theme::FONT_BODY,
        DWRITE_FONT_WEIGHT_SEMI_BOLD, UI_TEXT,
        Rect { x: rect.x + 48.0, y: rect.y + 14.0, w: rect.w - 56.0, h: 20.0 },
        HAlign::Start, false,
    );
    draw_text(
        dwrite, target, description, Face::Text, theme::FONT_CAPTION,
        DWRITE_FONT_WEIGHT_NORMAL, UI_TEXT_2,
        Rect { x: rect.x + 48.0, y: rect.y + 36.0, w: rect.w - 56.0, h: 18.0 },
        HAlign::Start, false,
    );
}

#[cfg(test)]
mod flyout_tests {
    use super::*;

    #[test]
    fn flyout_size_is_constant() {
        assert_eq!(flyout_height(), 500);
    }

    #[test]
    fn flyout_targets_are_stable() {
        let mut view = FlyoutView::default();
        assert_eq!(flyout_hit(20.0, 130.0, &view), 5);
        assert_eq!(flyout_hit(20.0, 210.0, &view), 6);
        assert_eq!(flyout_hit(20.0, 450.0, &view), 2);
        assert_eq!(flyout_hit(300.0, 20.0, &view), 1);

        view.page = FlyoutPage::Pairing;
        assert_eq!(flyout_hit(20.0, 450.0, &view), 3);

        view.page = FlyoutPage::Result;
        view.result_ok = true;
        // The post-connection auto-open option is always interactive.
        assert_eq!(flyout_hit(20.0, 230.0, &view), 4);
        view.auto = true;
        assert_eq!(flyout_hit(20.0, 230.0, &view), 4);
        assert_eq!(flyout_hit(20.0, 270.0, &view), 0);
        assert_eq!(flyout_hit(20.0, 400.0, &view), 2);
        assert_eq!(flyout_hit(20.0, 430.0, &view), 0);
        assert_eq!(flyout_hit(20.0, 450.0, &view), 3);

        // Connected: "Bağlantıyı kes" sits on the 384 row, "Gezginde aç" on 440,
        // leaving a 12 px gap between the two buttons.
        view.page = FlyoutPage::Connect;
        view.auto = false;
        view.mounted = true;
        assert_eq!(flyout_hit(20.0, 400.0, &view), 3);
        assert_eq!(flyout_hit(20.0, 430.0, &view), 0);
        assert_eq!(flyout_hit(20.0, 450.0, &view), 2);

        // Connecting: the single visible cancel button is the 440 row.
        view.mounted = false;
        view.connecting = true;
        assert_eq!(flyout_hit(20.0, 450.0, &view), 3);
        assert_eq!(flyout_hit(20.0, 400.0, &view), 0);

        // The auto-connect checkbox sits only on the connection page.
        view.connecting = false;
        view.auto = false;
        assert_eq!(flyout_hit(20.0, 360.0, &view), 4);
        view.auto = true;
        assert_eq!(flyout_hit(20.0, 360.0, &view), 4);

        // Devices page (A): rows select a device, top-right closes the screen.
        view.page = FlyoutPage::Devices;
        view.devices.push(FlyoutDevice {
            name: "Phone".to_string(),
            status: "Bağlantıya hazır".to_string(),
        });
        assert_eq!(flyout_hit(20.0, 90.0, &view), 10);
        assert_eq!(flyout_hit(20.0, 140.0, &view), 0);
        assert_eq!(flyout_hit(300.0, 20.0, &view), 1);
    }
}
