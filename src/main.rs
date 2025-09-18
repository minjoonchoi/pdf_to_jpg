use clap::{ArgAction, Parser};
use image::codecs::jpeg::JpegEncoder;
use image::imageops;
use image::ColorType;
use pdfium_render::prelude::*;
use std::env;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use eframe::egui;
use std::process::Command;
use egui_extras::image::load_svg_bytes_with_size;
use egui::SizeHint;
use usvg::Options as UsvgOptions;

// ---- UI constants ----
const BUTTON_HEIGHT: f32 = 28.0;
const ICON_DISPLAY_SIZE: f32 = 18.0;
const CLEAR_ICON_SIZE: f32 = 16.0;
const HEADER_HEIGHT: f32 = 40.0;
const FOOTER_HEIGHT: f32 = 40.0;
const WINDOW_WIDTH: f32 = 620.0;
const WINDOW_HEIGHT_INITIAL: f32 = 330.0;
const WINDOW_HEIGHT_NO_THUMBS: f32 = 260.0;
const WINDOW_HEIGHT_WITH_THUMBS: f32 = 280.0;
const WINDOW_HEIGHT_MAX: f32 = 1200.0;
const THUMB_WIDTH: u32 = 180;
const THUMB_TARGET_HEIGHT: f32 = 150.0;
const THUMB_LANDSCAPE_WIDTH: f32 = 260.0;
const PREVIEW_MAX_W: f32 = 260.0;
const PREVIEW_LANDSCAPE_MAX_W: f32 = 380.0;
const THUMB_SCALE: f32 = 0.7;

#[derive(Parser, Debug)]
#[command(name = "pdf_to_jpg", version, about = "Convert each PDF page to JPG images", long_about = None)]
struct Cli {
    /// Input PDF file path (if omitted, a desktop UI opens)
    input: Option<PathBuf>,

    /// Output directory. Defaults to <input_dir>/<input_filename_stem>/
    #[arg(short = 'o', long = "out")] 
    out_dir: Option<PathBuf>,

    /// Rendering DPI
    #[arg(long = "dpi", default_value_t = 144u32)]
    dpi: u32,

    /// JPEG quality (1-100)
    #[arg(long = "quality", default_value_t = 85u8)]
    quality: u8,

    /// Filename prefix for output images (default: input file name + "_")
    #[arg(long = "prefix")]
    prefix: Option<String>,

    /// Start page (1-based, inclusive)
    #[arg(long = "start", default_value_t = 1usize)]
    start_page: usize,

    /// End page (1-based, inclusive). Defaults to last page
    #[arg(long = "end")]
    end_page: Option<usize>,

    /// Specific pages or ranges, e.g. "1,3,5-7" (1-based). Conflicts with --start/--end
    #[arg(long = "pages", value_name = "LIST", conflicts_with_all = ["start_page", "end_page"])]
    pages: Option<String>,

    /// Overwrite existing files without prompt
    #[arg(long = "force", action = ArgAction::SetTrue)]
    force: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    if let Some(input_path) = cli.input.clone() {
        // CLI path
        let mut progress = |msg: String| println!("{}", msg);
        convert_pdf_to_jpg_core(
            &input_path,
            cli.out_dir.as_deref(),
            cli.dpi,
            cli.quality,
            cli.pages.as_deref(),
            cli.prefix.as_deref(),
            cli.force,
            None,
            Some(&mut progress),
        )?;
        return Ok(());
    }

    // No input provided: launch desktop UI
    launch_gui()?;
    Ok(())
}

fn convert_pdf_to_jpg_core(
    input_path: &Path,
    out_dir_opt: Option<&Path>,
    dpi: u32,
    quality: u8,
    pages_spec: Option<&str>,
    prefix_opt: Option<&str>,
    force: bool,
    rotations: Option<&std::collections::BTreeMap<usize, u8>>,
    mut progress: Option<&mut dyn FnMut(String)>,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if !input_path.exists() {
        return Err(format!("Input not found: {}", input_path.display()).into());
    }

    // Compute prefix: provided value or default to input stem + '_'
    let default_stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("page");
    let prefix = prefix_opt
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{}_", default_stem));

    // Compute output directory default: <input_dir>/<input_filename_stem>/
    let input_dir = input_path.parent().unwrap_or_else(|| Path::new("."));
    let out_dir = out_dir_opt
        .map(PathBuf::from)
        .unwrap_or_else(|| input_dir.join(default_stem));

    // If output directory exists, remove and recreate to ensure a clean extract
    if out_dir.exists() {
        if out_dir.is_dir() {
            if let Some(cb) = progress.as_deref_mut() { cb(format!("Cleaning output directory {}", out_dir.display())); }
            fs::remove_dir_all(&out_dir)?;
        } else {
            return Err(format!("Output path exists and is not a directory: {}", out_dir.display()).into());
        }
    }
    fs::create_dir_all(&out_dir)?;

    let pdfium = load_pdfium()?;

    let document = pdfium.load_pdf_from_file(input_path, None)?;
    let total_pages: usize = usize::from(document.pages().len());

    if total_pages == 0 {
        if let Some(cb) = progress.as_deref_mut() { cb("PDF has no pages.".to_string()); }
        return Ok(out_dir);
    }

    let dpi = dpi.max(36).min(6000); // clamp to a sensible range
    let quality = quality.clamp(1, 100);

    // Determine which pages to render (1-based indices)
    let pages_to_render: Vec<usize> = if let Some(spec) = pages_spec {
        parse_pages_spec(spec, total_pages)?
    } else {
        (1..=total_pages).collect()
    };

    for index_1based in pages_to_render {
        if let Some(cb) = progress.as_deref_mut() {
            cb(format!("Rendering page {}…", index_1based));
        }
        let page_index_u16: u16 = (index_1based - 1)
            .try_into()
            .map_err(|_| format!("Page index out of range for u16: {}", index_1based - 1))?;
        let page = document.pages().get(page_index_u16)?;

        // Convert from points (1/72") to pixels at the requested DPI
        let page_width_pts: f32 = page.width().value;
        let page_height_pts: f32 = page.height().value;

        let target_width_px = ((page_width_pts / 72.0) * dpi as f32).ceil() as u32;
        let target_height_px = ((page_height_pts / 72.0) * dpi as f32).ceil() as u32;

        let bitmap = page.render_with_config(
            &PdfRenderConfig::new()
                .set_target_width(target_width_px as i32)
                .set_target_height(target_height_px as i32),
        )?;

        let mut dyn_image = bitmap.as_image().clone();
        if let Some(map) = rotations {
            if let Some(&q) = map.get(&index_1based) {
                match q % 4 {
                    1 => { dyn_image = image::DynamicImage::ImageRgba8(imageops::rotate90(&dyn_image.to_rgba8())); }
                    2 => { dyn_image = image::DynamicImage::ImageRgba8(imageops::rotate180(&dyn_image.to_rgba8())); }
                    3 => { dyn_image = image::DynamicImage::ImageRgba8(imageops::rotate270(&dyn_image.to_rgba8())); }
                    _ => {}
                }
            }
        }
        let rgb8 = dyn_image.to_rgb8();

        let filename = format!("{}{:04}.jpg", prefix, index_1based);
        let out_path = out_dir.join(filename);

        if out_path.exists() && !force {
            return Err(format!(
                "Output file exists: {} (use --force to overwrite)",
                out_path.display()
            )
            .into());
        }

        let file = File::create(&out_path)?;
        let mut writer = BufWriter::new(file);
        let mut encoder = JpegEncoder::new_with_quality(&mut writer, quality);
        encoder.encode(rgb8.as_raw(), rgb8.width(), rgb8.height(), ColorType::Rgb8.into())?;

        if let Some(cb) = progress.as_deref_mut() {
            cb(format!("Saved {}", out_path.display()));
        }
    }

    if let Some(cb) = progress.as_deref_mut() {
        cb(format!("Done. Converted to {}.", out_dir.display()));
    }

    Ok(out_dir)
}

fn parse_pages_spec(spec: &str, total_pages: usize) -> Result<Vec<usize>, Box<dyn std::error::Error>> {
    use std::collections::BTreeSet;
    let mut selected: BTreeSet<usize> = BTreeSet::new();

    for part in spec.split(',') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        if let Some((start_s, end_s)) = token.split_once('-') {
            let mut start: usize = start_s.trim().parse()?;
            let mut end: usize = end_s.trim().parse()?;
            if start == 0 || end == 0 {
                return Err("Pages are 1-based; 0 is invalid".into());
            }
            if start > end {
                std::mem::swap(&mut start, &mut end);
            }
            start = start.clamp(1, total_pages);
            end = end.clamp(1, total_pages);
            for p in start..=end {
                selected.insert(p);
            }
        } else {
            let mut p: usize = token.parse()?;
            if p == 0 {
                return Err("Pages are 1-based; 0 is invalid".into());
            }
            p = p.clamp(1, total_pages);
            selected.insert(p);
        }
    }

    if selected.is_empty() {
        return Err("No valid pages selected".into());
    }

    Ok(selected.into_iter().collect())
}

fn load_pdfium() -> Result<Pdfium, Box<dyn std::error::Error>> {
    // 1) Executable directory (bundled library next to the binary)
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join(Pdfium::pdfium_platform_library_name());
            if candidate.exists() {
                return Ok(Pdfium::new(Pdfium::bind_to_library(candidate)?));
            }
        }
    }

    // 2) Explicit environment variable
    if let Ok(path) = env::var("PDFIUM_LIB_PATH") {
        if !path.is_empty() {
            return Ok(Pdfium::new(Pdfium::bind_to_library(path)?));
        }
    }

    // 3) System / default search paths
    let platform_name = Pdfium::pdfium_platform_library_name();
    Ok(Pdfium::new(Pdfium::bind_to_library(platform_name)?))
}

// ---------------- GUI ----------------

fn launch_gui() -> Result<(), Box<dyn std::error::Error>> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(egui::vec2(WINDOW_WIDTH, WINDOW_HEIGHT_INITIAL))
            .with_min_inner_size(egui::vec2(WINDOW_WIDTH, WINDOW_HEIGHT_INITIAL))
            .with_max_inner_size(egui::vec2(WINDOW_WIDTH, WINDOW_HEIGHT_INITIAL))
            .with_resizable(false),
        ..Default::default()
    };
    eframe::run_native(
        "pdf_to_jpg",
        native_options,
        Box::new(|_cc| Ok(Box::new(GuiApp::default()))),
    )?;
    Ok(())
}

struct PageThumb {
    page_index_1based: usize,
    selected: bool,
    tex: Option<egui::TextureHandle>,
    size: egui::Vec2,
    // rotation in 90° steps: 0,1,2,3
    rotation_quadrants: u8,
    // original RGBA8 bytes and dimensions for regenerating rotated thumbnails
    base_w: u32,
    base_h: u32,
    base_rgba: Vec<u8>,
}

struct GuiApp {
    input_path: Option<PathBuf>,
    out_dir: Option<PathBuf>,
    status: String,
    busy: bool,
    // thumbnails
    thumbs_for_path: Option<PathBuf>,
    thumbnails: Vec<PageThumb>,
    generating_thumbs: bool,
    // icons as textures
    icon_pdf: Option<egui::TextureHandle>,
    icon_folder: Option<egui::TextureHandle>,
    icon_extract: Option<egui::TextureHandle>,
    icon_clear: Option<egui::TextureHandle>,
    last_height: Option<f32>,
    show_selection_alert: bool,
    styled: bool,
    focused_index: Option<usize>,
}

impl Default for GuiApp {
    fn default() -> Self {
        Self {
            input_path: None,
            out_dir: None,
            status: String::new(),
            busy: false,
            thumbs_for_path: None,
            thumbnails: Vec::new(),
            generating_thumbs: false,
            icon_pdf: None,
            icon_folder: None,
            icon_extract: None,
            icon_clear: None,
            last_height: None,
            show_selection_alert: false,
            styled: false,
            focused_index: None,
        }
    }
}

impl GuiApp {
    fn generate_thumbnails(&mut self, ctx: &egui::Context) {
        if self.generating_thumbs { return; }
        let Some(path) = self.input_path.clone() else { return; };
        self.generating_thumbs = true;
        self.thumbnails.clear();
        self.thumbs_for_path = Some(path.clone());

        // Synchronous thumbnail generation (simple)
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            let pdfium = load_pdfium()?;
            let document = pdfium.load_pdf_from_file(&path, None)?;
            let total_pages: usize = usize::from(document.pages().len());
            let thumb_width: u32 = THUMB_WIDTH;

            for i in 0..total_pages {
                let page = document.pages().get(i.try_into().unwrap())?;
                let w_pt = page.width().value;
                let h_pt = page.height().value;
                let aspect = if w_pt > 0.0 { h_pt / w_pt } else { 1.0 };
                let width_px = thumb_width;
                let height_px = ((thumb_width as f32) * aspect).ceil() as u32;

                let bitmap = page.render_with_config(
                    &PdfRenderConfig::new()
                        .set_target_width(width_px as i32)
                        .set_target_height(height_px as i32),
                )?;

                let rgba = bitmap.as_image().to_rgba8();
                let base_w = rgba.width();
                let base_h = rgba.height();
                let size = [base_w as usize, base_h as usize];
                let base_bytes = rgba.as_raw().to_vec();
                let color_image = egui::ColorImage::from_rgba_unmultiplied(size, &base_bytes);
                let tex = ctx.load_texture(
                    format!("thumb-{}-{}", path.display(), i + 1),
                    color_image,
                    egui::TextureOptions::default(),
                );

                // initial displayed size based on width target
                let aspect = if base_w > 0 { base_h as f32 / base_w as f32 } else { 1.0 };
                let width_target = if aspect < 1.0 { THUMB_LANDSCAPE_WIDTH } else { THUMB_WIDTH as f32 };
                let init_size = if aspect < 1.0 {
                    egui::vec2(width_target, (width_target * aspect).ceil()) * THUMB_SCALE
                } else {
                    egui::vec2(THUMB_TARGET_HEIGHT / aspect, THUMB_TARGET_HEIGHT) * THUMB_SCALE
                };

                self.thumbnails.push(PageThumb {
                    page_index_1based: i + 1,
                    selected: true,
                    tex: Some(tex),
                    size: init_size,
                    rotation_quadrants: 0,
                    base_w,
                    base_h,
                    base_rgba: base_bytes,
                });
            }
            Ok(())
        })();

        if let Err(e) = result {
            self.status = format!("❌ Thumbnail error: {}", e);
        }

        self.generating_thumbs = false;
        ctx.request_repaint();
    }
}

impl eframe::App for GuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        use egui::{Align, Layout};
        let button_height: f32 = BUTTON_HEIGHT;

        // Lazy-load SVG icons into textures
        if self.icon_pdf.is_none() {
            // These are simple embedded SVGs; replace with your assets if desired
            let svg_pdf = include_bytes!("./assets/pdf.svg");
            let svg_folder = include_bytes!("./assets/folder.svg");
            let svg_extract = include_bytes!("./assets/extract.svg");
            let svg_clear = include_bytes!("./assets/clear.svg");
            let sz = egui::vec2(ICON_DISPLAY_SIZE, ICON_DISPLAY_SIZE);
            let opts = UsvgOptions::default();
            let size_hint = SizeHint::Size { width: sz.x as u32, height: sz.y as u32, maintain_aspect_ratio: true };
            if let Ok(img) = load_svg_bytes_with_size(svg_pdf, size_hint, &opts) {
                self.icon_pdf = Some(ctx.load_texture("icon-pdf", img, egui::TextureOptions::default()));
            }
            if let Ok(img) = load_svg_bytes_with_size(svg_folder, size_hint, &opts) {
                self.icon_folder = Some(ctx.load_texture("icon-folder", img, egui::TextureOptions::default()));
            }
            if let Ok(img) = load_svg_bytes_with_size(svg_extract, size_hint, &opts) {
                self.icon_extract = Some(ctx.load_texture("icon-extract", img, egui::TextureOptions::default()));
            }
            if let Ok(img) = load_svg_bytes_with_size(svg_clear, SizeHint::Size { width: CLEAR_ICON_SIZE as u32, height: CLEAR_ICON_SIZE as u32, maintain_aspect_ratio: true }, &opts) {
                self.icon_clear = Some(ctx.load_texture("icon-clear", img, egui::TextureOptions::default()));
            }
        }

        // Dynamically adjust window height based on content (thumbnails)
        let desired_h = if self.thumbnails.is_empty() {
            WINDOW_HEIGHT_NO_THUMBS
        } else {
            // header + footer + controls + preview + strip height
            let max_thumb_h = self.thumbnails.iter().map(|t| t.size.y).fold(0.0_f32, f32::max);
            let strip_h = (max_thumb_h + 50.0).max(72.0);
            (HEADER_HEIGHT + FOOTER_HEIGHT + 260.0 + strip_h).clamp(WINDOW_HEIGHT_WITH_THUMBS, WINDOW_HEIGHT_MAX)
        };
        if self.last_height.map_or(true, |h| (h - desired_h).abs() > f32::EPSILON) {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(WINDOW_WIDTH, desired_h)));
            self.last_height = Some(desired_h);
        }

        // Apply a cohesive style once
        if !self.styled {
            let mut style = (*ctx.style()).clone();
            style.visuals = egui::Visuals::light();
            let rounding = egui::CornerRadius::same(6);
            style.visuals.widgets.inactive.corner_radius = rounding;
            style.visuals.widgets.hovered.corner_radius = rounding;
            style.visuals.widgets.active.corner_radius = rounding;
            style.visuals.widgets.open.corner_radius = rounding;
            style.spacing.item_spacing = egui::vec2(6.0, 6.0);
            style.spacing.button_padding = egui::vec2(8.0, 6.0);
            style.spacing.window_margin = egui::Margin::symmetric(10, 8);
            ctx.set_style(style);
            self.styled = true;
        }

        // Drag-and-drop disabled; input via header buttons only

        // Generate thumbnails when input is set/changed
        if self.input_path.is_some() && self.thumbs_for_path != self.input_path {
            self.generate_thumbnails(ctx);
            // focus first page when new thumbnails are generated
            self.focused_index = Some(0);
        }

        // Fixed top header bar
        egui::TopBottomPanel::top("header").exact_height(HEADER_HEIGHT).show(ctx, |ui| {
            let header_frame = egui::Frame {
                fill: egui::Color32::from_rgb(248, 249, 250),
                stroke: egui::Stroke::new(0.0, egui::Color32::from_rgb(236, 238, 241)),
                inner_margin: egui::Margin::symmetric(0, 0),
                corner_radius: egui::CornerRadius::same(0),
                ..Default::default()
            };
            header_frame.show(ui, |ui| {
                ui.columns(2, |cols| {
                    // Left: Choose buttons
                    cols[0].horizontal(|ui| {
                        if let Some(tex) = &self.icon_pdf {
                            if ui
                                .add(egui::Button::image_and_text((tex.id(), egui::vec2(ICON_DISPLAY_SIZE, ICON_DISPLAY_SIZE)), "Choose PDF…").min_size(egui::vec2(0.0, button_height)))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                if let Some(p) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).pick_file() {
                                    self.input_path = Some(p.clone());
                                    self.thumbnails.clear();
                                    self.thumbs_for_path = None;
                                }
                            }
                        } else if ui.add(egui::Button::new("Choose PDF…").min_size(egui::vec2(0.0, button_height))).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            if let Some(p) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).pick_file() {
                                self.input_path = Some(p.clone());
                                self.thumbnails.clear();
                                self.thumbs_for_path = None;
                            }
                        }
                        ui.add_space(6.0);
                        if let Some(tex) = &self.icon_folder {
                            if ui
                                .add(egui::Button::image_and_text((tex.id(), egui::vec2(ICON_DISPLAY_SIZE, ICON_DISPLAY_SIZE)), "Choose Output…").min_size(egui::vec2(0.0, button_height)))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                    self.out_dir = Some(folder.clone());
                                }
                            }
                        } else if ui.add(egui::Button::new("Choose Output…").min_size(egui::vec2(0.0, button_height))).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                self.out_dir = Some(folder.clone());
                            }
                        }
                    });

                    // Right: Selected filename + Clear (click anywhere to clear)
                    cols[1].with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut want_clear = false;
                        if let Some(name) = self
                            .input_path
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .and_then(|s| s.to_str())
                            .map(|s| s.to_string())
                        {
                            let icon_size = egui::vec2(CLEAR_ICON_SIZE, CLEAR_ICON_SIZE);
                            let padding = egui::vec2(3.0, 3.0);
                            let spacing = 6.0;
                            let font_id = egui::TextStyle::Small.resolve(ui.style());
                            let text_color = ui.visuals().text_color();
                            let galley = ui.fonts(|f| f.layout_no_wrap(name.clone(), font_id.clone(), text_color));
                            let text_size = galley.size();
                            let total_size = egui::vec2(
                                padding.x * 2.0 + icon_size.x + spacing + text_size.x,
                                button_height,
                            );

                            let (rect, response) = ui.allocate_exact_size(total_size, egui::Sense::click());
                            if response.hovered() {
                                ui.painter().rect_filled(
                                    rect,
                                    egui::CornerRadius::same(4),
                                    ui.visuals().widgets.hovered.weak_bg_fill,
                                );
                                ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
                            }

                            // Positions (center vertically)
                            let icon_pos = egui::pos2(
                                rect.min.x + padding.x,
                                rect.center().y - icon_size.y * 0.5,
                            );
                            let text_pos = egui::pos2(
                                icon_pos.x + icon_size.x + spacing,
                                rect.center().y - text_size.y * 0.5,
                            );
                            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                            if let Some(tex) = &self.icon_clear {
                                let img_rect = egui::Rect::from_min_size(icon_pos, icon_size);
                                ui.painter().image(tex.id(), img_rect, uv, egui::Color32::WHITE);
                            }
                            ui.painter().galley(text_pos, galley, text_color);
                            if response.clicked() { want_clear = true; }
                        }
                        if want_clear {
                            self.input_path = None;
                            self.thumbnails.clear();
                            self.thumbs_for_path = None;
                        }
                    });
                });
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            // Keyboard navigation
            if self.input_path.is_some() && !self.thumbnails.is_empty() {
                if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                    if let Some(mut fi) = self.focused_index { if fi > 0 { fi -= 1; self.focused_index = Some(fi); } }
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                    if let Some(mut fi) = self.focused_index { if fi + 1 < self.thumbnails.len() { fi += 1; self.focused_index = Some(fi); } }
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                    if let Some(fi) = self.focused_index {
                        let t = &mut self.thumbnails[fi];
                        t.rotation_quadrants = (t.rotation_quadrants + 3) % 4; // left
                        let mut img = image::RgbaImage::from_raw(t.base_w, t.base_h, t.base_rgba.clone()).unwrap();
                        match t.rotation_quadrants % 4 {
                            1 => { img = imageops::rotate90(&img); }
                            2 => { img = imageops::rotate180(&img); }
                            3 => { img = imageops::rotate270(&img); }
                            _ => {}
                        }
                        let rw = img.width();
                        let rh = img.height();
                        let size = [rw as usize, rh as usize];
                        let color_image = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                        if let Some(tex) = &mut t.tex { tex.set(color_image, egui::TextureOptions::default()); }
                        let aspect = if rw > 0 { rh as f32 / rw as f32 } else { 1.0 };
                        let height_first = egui::vec2(THUMB_TARGET_HEIGHT / aspect, THUMB_TARGET_HEIGHT) * THUMB_SCALE;
                        let width_target = if aspect < 1.0 { THUMB_LANDSCAPE_WIDTH } else { THUMB_WIDTH as f32 };
                        let width_first = egui::vec2(width_target, (width_target * aspect).ceil()) * THUMB_SCALE;
                        t.size = if aspect < 1.0 { width_first } else { height_first };
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                    if let Some(fi) = self.focused_index {
                        let t = &mut self.thumbnails[fi];
                        t.rotation_quadrants = (t.rotation_quadrants + 1) % 4; // right
                        let mut img = image::RgbaImage::from_raw(t.base_w, t.base_h, t.base_rgba.clone()).unwrap();
                        match t.rotation_quadrants % 4 {
                            1 => { img = imageops::rotate90(&img); }
                            2 => { img = imageops::rotate180(&img); }
                            3 => { img = imageops::rotate270(&img); }
                            _ => {}
                        }
                        let rw = img.width();
                        let rh = img.height();
                        let size = [rw as usize, rh as usize];
                        let color_image = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                        if let Some(tex) = &mut t.tex { tex.set(color_image, egui::TextureOptions::default()); }
                        let aspect = if rw > 0 { rh as f32 / rw as f32 } else { 1.0 };
                        let height_first = egui::vec2(THUMB_TARGET_HEIGHT / aspect, THUMB_TARGET_HEIGHT);
                        let width_target = if aspect < 1.0 { THUMB_LANDSCAPE_WIDTH } else { THUMB_WIDTH as f32 };
                        let width_first = egui::vec2(width_target, (width_target * aspect).ceil());
                        t.size = if aspect < 1.0 { width_first } else { height_first };
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::Space)) {
                    if let Some(fi) = self.focused_index { let t = &mut self.thumbnails[fi]; t.selected = !t.selected; }
                }
                if ui.input(|i| i.key_pressed(egui::Key::A)) {
                    if !self.thumbnails.is_empty() && !self.busy {
                        let any_unselected = self.thumbnails.iter().any(|t| !t.selected);
                        for t in &mut self.thumbnails { t.selected = any_unselected; }
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let can_extract = self.input_path.is_some() && !self.busy;
                    if can_extract {
                        if let Some(inp) = self.input_path.clone() {
                            let out = self.out_dir.clone();
                            self.busy = true;
                            self.status = "Converting…".to_string();
                            let mut selected_pages: Vec<usize> = self
                                .thumbnails
                                .iter()
                                .filter(|t| t.selected)
                                .map(|t| t.page_index_1based)
                                .collect();
                            if selected_pages.is_empty() && !self.thumbnails.is_empty() {
                                self.show_selection_alert = true;
                                self.status.clear();
                                self.busy = false;
                            } else {
                                selected_pages.sort_unstable();
                                let pages_spec = selected_pages
                                    .iter()
                                    .map(|p| p.to_string())
                                    .collect::<Vec<_>>()
                                    .join(",");
                                let mut rotations: std::collections::BTreeMap<usize, u8> = std::collections::BTreeMap::new();
                                for t in &self.thumbnails {
                                    if t.rotation_quadrants % 4 != 0 {
                                        rotations.insert(t.page_index_1based, t.rotation_quadrants % 4);
                                    }
                                }
                                let result = convert_pdf_to_jpg_core(
                                    &inp,
                                    out.as_deref(),
                                    144,
                                    85,
                                    if pages_spec.is_empty() { None } else { Some(pages_spec.as_str()) },
                                    None,
                                    false,
                                    Some(&rotations),
                                    None,
                                );
                                match result {
                                    Ok(dir) => {
                                        self.status = format!("✅ Done. Output: {}", dir.display());
                                        let _ = open_in_file_manager(&dir);
                                    }
                                    Err(e) => {
                                        self.status = format!("❌ Error: {}", e);
                                    }
                                }
                                self.busy = false;
                            }
                        }
                    }
                }
            }

            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    

                    // Input info row (no drag & drop)
                    if self.input_path.is_none() {
                        ui.horizontal(|ui| {
                            ui.label("📄 Use 'Choose PDF…' (top-left) to select a file.");
                        });
                    }

                    // Thumbnail selection controls (horizontal strip)
                    if !self.thumbnails.is_empty() {
                        ui.add_space(2.0);
 
                        // Preview on top
                        if let Some(fi) = self.focused_index {
                            if let Some(t) = self.thumbnails.get(fi) {
                                ui.with_layout(Layout::top_down(Align::Center), |ui| {
                                    ui.label(format!("Preview (Page {})", t.page_index_1based));
                                    if let Some(tex) = &t.tex {
                                        let aspect = if t.size.x > 0.0 { t.size.y / t.size.x } else { 1.0 };
                                        let max_w = if aspect < 1.0 { PREVIEW_LANDSCAPE_MAX_W } else { PREVIEW_MAX_W };
                                        let preview_size = egui::vec2(max_w, max_w * aspect);
                                        ui.image((tex.id(), preview_size));
                                    }
                                });
                            }
                        }

                        ui.add_space(8.0);

                        let tile_padding = egui::vec2(6.0, 6.0);
                        let max_thumb_h = self.thumbnails.iter().map(|t| t.size.y).fold(0.0_f32, f32::max);
                        let strip_h = (max_thumb_h + 50.0).max(72.0);

                        egui::Frame {
                            fill: egui::Color32::from_rgb(250, 250, 252),
                            stroke: egui::Stroke::new(1.0, egui::Color32::from_rgb(235, 237, 240)),
                            corner_radius: egui::CornerRadius::same(6),
                            inner_margin: egui::Margin::symmetric(6, 6),
                            ..Default::default()
                        }
                        .show(ui, |ui| {
                            egui::ScrollArea::horizontal()
                            .auto_shrink([false, false])
                            .max_height(strip_h)
                            .show(ui, |ui| {
                                ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                                    for (idx, t) in self.thumbnails.iter_mut().enumerate() {
                                        let size = t.size + tile_padding * 2.0;
                                        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());

                                        // Draw thumbnail centered inside padded rect
                                        if let Some(tex) = &t.tex {
                                            // Pin image to top-left inside tile to avoid vertical jump on rotation
                                            let img_rect = egui::Rect::from_min_size(
                                                egui::pos2(rect.min.x + tile_padding.x, rect.min.y + tile_padding.y),
                                                t.size,
                                            );
                                            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                                            ui.painter().image(tex.id(), img_rect, uv, egui::Color32::WHITE);
                                        }

                                        if response.hovered() {
                                            ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
                                        }
                                        // Toggle on click
                                        if response.clicked() {
                                            t.selected = !t.selected;
                                            self.focused_index = Some(idx);
                                        }

                                        // Selection highlight border
                                        let mut stroke = if t.selected { egui::Stroke::new(2.0, egui::Color32::from_rgb(66, 133, 244)) } else { egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.fg_stroke.color) };
                                        if self.focused_index == Some(idx) { stroke = egui::Stroke::new(3.0, egui::Color32::from_rgb(10, 132, 255)); }
                                        ui.painter().rect_stroke(rect, egui::CornerRadius::same(6), stroke, egui::StrokeKind::Middle);

                                        // Rotation controls overlay (top-right inside tile)
                                        let btn_size = egui::vec2(20.0, 20.0);
                                        let pad = 4.0;
                                        let top_right = egui::pos2(rect.max.x - pad - btn_size.x, rect.min.y + pad);
                                        let left_btn_rect = egui::Rect::from_min_size(top_right - egui::vec2(btn_size.x + 4.0, 0.0), btn_size);
                                        let right_btn_rect = egui::Rect::from_min_size(top_right, btn_size);

                                        // Draw backgrounds
                                        let bg = ui.visuals().widgets.inactive.bg_fill;
                                        ui.painter().rect_filled(left_btn_rect, egui::CornerRadius::same(4), bg);
                                        ui.painter().rect_filled(right_btn_rect, egui::CornerRadius::same(4), bg);
                                        // Draw labels '⟲' and '⟳'
                                        ui.painter().text(left_btn_rect.center(), egui::Align2::CENTER_CENTER, "⟲", egui::TextStyle::Small.resolve(ui.style()), ui.visuals().text_color());
                                        ui.painter().text(right_btn_rect.center(), egui::Align2::CENTER_CENTER, "⟳", egui::TextStyle::Small.resolve(ui.style()), ui.visuals().text_color());

                                        let left_resp = ui.interact(left_btn_rect, ui.id().with((t.page_index_1based, "rot_l")), egui::Sense::click());
                                        let right_resp = ui.interact(right_btn_rect, ui.id().with((t.page_index_1based, "rot_r")), egui::Sense::click());
                                        if left_resp.hovered() || right_resp.hovered() {
                                            ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
                                        }
                                        if left_resp.clicked() || right_resp.clicked() {
                                            if left_resp.clicked() { t.rotation_quadrants = (t.rotation_quadrants + 3) % 4; }
                                            if right_resp.clicked() { t.rotation_quadrants = (t.rotation_quadrants + 1) % 4; }

                                            // Rebuild thumbnail texture according to rotation
                                            let mut img = image::RgbaImage::from_raw(t.base_w, t.base_h, t.base_rgba.clone()).unwrap();
                                            match t.rotation_quadrants % 4 {
                                                1 => { img = imageops::rotate90(&img); }
                                                2 => { img = imageops::rotate180(&img); }
                                                3 => { img = imageops::rotate270(&img); }
                                                _ => {}
                                            }
                        let rotated_w = img.width();
                        let rotated_h = img.height();
                        let size = [rotated_w as usize, rotated_h as usize];
                                            let color_image = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                                            if let Some(tex) = &mut t.tex {
                                                tex.set(color_image, egui::TextureOptions::default());
                                            }
                        // Update displayed size with stronger landscape width target
                        let aspect = if rotated_w > 0 { rotated_h as f32 / rotated_w as f32 } else { 1.0 };
                        let height_first = egui::vec2(THUMB_TARGET_HEIGHT / aspect, THUMB_TARGET_HEIGHT);
                        // landscape uses a larger width target
                        let width_target = if aspect < 1.0 { THUMB_LANDSCAPE_WIDTH } else { THUMB_WIDTH as f32 };
                        let width_first = egui::vec2(width_target, (width_target * aspect).ceil());
                        t.size = if aspect < 1.0 { width_first } else { height_first };
                                        }
                                        // Auto-scroll to focused thumbnail
                                        if self.focused_index == Some(idx) {
                                            let target = egui::Rect::from_min_size(egui::pos2(rect.min.x - 12.0, rect.min.y), egui::vec2(rect.width() + 24.0, rect.height()));
                                            ui.scroll_to_rect(target, Some(egui::Align::Center));
                                        }
                                    }
                                });
                            });
                        });
                    }

                    // Log area
                    // (Logs removed; open file manager on completion instead)
                    ui.add_space(4.0);
                    if !self.status.is_empty() {
                        ui.label(&self.status);
                    }
                });
            });
        });

        // Footer with Extract button aligned to bottom-right
        egui::TopBottomPanel::bottom("footer").exact_height(FOOTER_HEIGHT).show(ctx, |ui| {
            let footer_frame = egui::Frame {
                fill: egui::Color32::from_rgb(248, 249, 250),
                stroke: egui::Stroke::new(0.0, egui::Color32::from_rgb(229, 231, 235)),
                inner_margin: egui::Margin::symmetric(0, 0),
                corner_radius: egui::CornerRadius::same(0),
                ..Default::default()
            };
            footer_frame.show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Left side: selection controls
                    let can_select = !self.thumbnails.is_empty() && !self.busy;
                    if ui
                        .add_enabled(can_select, egui::Button::new("✅ Select All").min_size(egui::vec2(0.0, button_height)))
                        .on_hover_text("Select all pages")
                        .clicked()
                    {
                        for t in &mut self.thumbnails { t.selected = true; }
                    }
                    if ui
                        .add_enabled(can_select, egui::Button::new("🚫 Deselect All").min_size(egui::vec2(0.0, button_height)))
                        .on_hover_text("Deselect all pages")
                        .clicked()
                    {
                        for t in &mut self.thumbnails { t.selected = false; }
                    }

                    // Right side: Extract button
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let can_extract = self.input_path.is_some() && !self.busy;
                        let mut extract_clicked = false;
                        if let Some(tex) = &self.icon_extract {
                            if ui
                                .add_enabled(
                                    can_extract,
                                    egui::Button::image_and_text((tex.id(), egui::vec2(ICON_DISPLAY_SIZE, ICON_DISPLAY_SIZE)), "Extract")
                                        .min_size(egui::vec2(0.0, button_height)),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                extract_clicked = true;
                            }
                        } else if ui
                            .add_enabled(can_extract, egui::Button::new("Extract").min_size(egui::vec2(0.0, button_height)))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            extract_clicked = true;
                        }

                        if extract_clicked {
                            if let Some(inp) = self.input_path.clone() {
                                let out = self.out_dir.clone();
                                self.busy = true;
                                self.status = "Converting…".to_string();

                                // Determine selected pages; if none selected, show alert and abort
                                let mut selected_pages: Vec<usize> = self
                                    .thumbnails
                                    .iter()
                                    .filter(|t| t.selected)
                                    .map(|t| t.page_index_1based)
                                    .collect();
                                if selected_pages.is_empty() && !self.thumbnails.is_empty() {
                                    // No pages selected: show alert and abort extraction
                                    self.show_selection_alert = true;
                                    self.status.clear();
                                    self.busy = false;
                                    return;
                                }
                                selected_pages.sort_unstable();
                                let pages_spec = selected_pages
                                    .iter()
                                    .map(|p| p.to_string())
                                    .collect::<Vec<_>>()
                                    .join(",");

                                // Build rotation map: page -> quadrants
                                let mut rotations: std::collections::BTreeMap<usize, u8> = std::collections::BTreeMap::new();
                                for t in &self.thumbnails {
                                    if t.rotation_quadrants % 4 != 0 {
                                        rotations.insert(t.page_index_1based, t.rotation_quadrants % 4);
                                    }
                                }

                                let result = convert_pdf_to_jpg_core(
                                    &inp,
                                    out.as_deref(),
                                    144,
                                    85,
                                    if pages_spec.is_empty() { None } else { Some(pages_spec.as_str()) },
                                    None,
                                    false,
                                    Some(&rotations),
                                    None,
                                );
                                match result {
                                    Ok(dir) => {
                                        self.status = format!("✅ Done. Output: {}", dir.display());
                                        let _ = open_in_file_manager(&dir);
                                    }
                                    Err(e) => {
                                        self.status = format!("❌ Error: {}", e);
                                    }
                                }
                                self.busy = false;
                            }
                        }
                    });
                });
            });
        });

        // Alert modal: shown when no pages are selected
        if self.show_selection_alert {
            egui::Window::new("Selection required")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.label("Please select at least one page to extract.");
                    ui.add_space(6.0);
                    if ui.add(egui::Button::new("OK").min_size(egui::vec2(0.0, button_height))).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.show_selection_alert = false;
                    }
                });
        }
    }
}

fn open_in_file_manager(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(path).status()?;
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer").arg(path).status()?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // Try xdg-open; ignore failure silently
        let _ = Command::new("xdg-open").arg(path).status();
        return Ok(());
    }
}
