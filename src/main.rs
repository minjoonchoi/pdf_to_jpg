use clap::{ArgAction, Parser};
use image::codecs::jpeg::JpegEncoder;
use image::ColorType;
use pdfium_render::prelude::*;
use std::env;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(name = "pdf_to_jpg", version, about = "Convert each PDF page to JPG images", long_about = None)]
struct Cli {
    /// Input PDF file path
    input: PathBuf,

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

    if !cli.input.exists() {
        return Err(format!("Input not found: {}", cli.input.display()).into());
    }

    // Compute prefix: provided value or default to input stem + '_'
    let default_stem = cli
        .input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("page");
    let prefix = cli.prefix.clone().unwrap_or_else(|| format!("{}_", default_stem));

    // Compute output directory default: <input_dir>/<input_filename_stem>/
    let input_dir = cli.input.parent().unwrap_or_else(|| Path::new("."));
    let out_dir = cli
        .out_dir
        .clone()
        .unwrap_or_else(|| input_dir.join(default_stem));

    if !out_dir.exists() {
        fs::create_dir_all(&out_dir)?;
    }

    let pdfium = load_pdfium()?;

    let document = pdfium.load_pdf_from_file(&cli.input, None)?;
    let total_pages: usize = usize::from(document.pages().len());

    if total_pages == 0 {
        println!("PDF has no pages.");
        return Ok(());
    }

    let dpi = cli.dpi.max(36).min(6000); // clamp to a sensible range
    let quality = cli.quality.clamp(1, 100);

    // Determine which pages to render (1-based indices). If --pages not provided, default is all pages.
    let pages_to_render: Vec<usize> = if let Some(spec) = &cli.pages {
        parse_pages_spec(spec, total_pages)?
    } else {
        let start = 1;
        let end = total_pages;
        (start..=end).collect()
    };

    for index_1based in pages_to_render {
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

        let dyn_image = bitmap.as_image();
        let rgb8 = dyn_image.to_rgb8();

        let filename = format!("{}{:04}.jpg", prefix, index_1based);
        let out_path = out_dir.join(filename);

        if out_path.exists() && !cli.force {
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

        println!("Saved {}", out_path.display());
    }

    println!(
        "Done. Converted selected pages to {}.",
        out_dir.display()
    );

    Ok(())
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
