#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod language;
use language::{tr, Language};
mod contours;
mod stl_gen;

use contours::{
    bounding_box, font_preview_contours, offset_shapes, scan_windows_fonts,
    split_shapes_with_dovetail, svg_to_shapes, text_to_shapes, FontEntry, Pt, Shapes,
};
use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use stl_gen::{generate_parts, verify_watertight, write_3mf, write_stl, BuildMode, BuildParams};

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputSource {
    Text,
    Svg,
}

#[derive(Clone)]
struct PrinterPreset {
    name: &'static str,
    x: f64,
    y: f64,
    z: f64,
}

const PRINTERS: &[PrinterPreset] = &[
    PrinterPreset { name: "Anycubic Kobra 2 Pro (220×220×250)", x: 220.0, y: 220.0, z: 250.0 },
    PrinterPreset { name: "Anycubic Kobra 3 / Bambu A1 / P1S (256×256×256)", x: 256.0, y: 256.0, z: 256.0 },
    PrinterPreset { name: "Bambu A1 Mini (180×180×180)", x: 180.0, y: 180.0, z: 180.0 },
    PrinterPreset { name: "Creality Ender 3 (220×220×250)", x: 220.0, y: 220.0, z: 250.0 },
    PrinterPreset { name: "Anycubic Kobra 2 Max (420×420×500)", x: 420.0, y: 420.0, z: 500.0 },
    PrinterPreset { name: "", x: 220.0, y: 220.0, z: 250.0 },
];

impl PrinterPreset {
    fn display_name(&self) -> &'static str {
        if self.name.is_empty() { tr("Custom size", "Свой размер") } else { self.name }
    }
}

fn language_path() -> Option<PathBuf> {
    settings_dir().map(|p| p.join("language.txt"))
}

struct NeonApp {
    language_save_failed: bool,
    source: InputSource,
    text: String,
    fonts: Vec<FontEntry>,
    font_search: String,
    selected_font_idx: usize,
    custom_font_path: Option<PathBuf>,
    font_bytes_cache: Vec<u8>,
    font_preview_cache: HashMap<usize, Vec<Vec<[f32; 2]>>>,

    svg_path: Option<PathBuf>,
    svg_bytes_cache: Vec<u8>,

    target_height_mm: f64,
    letter_spacing_mm: f64,
    connect_bar_mm: f64,
    auto_split_sections: bool,
    preview_section_idx: usize,
    split_sections: Vec<Shapes>,

    printer_idx: usize,
    bed_x: f64,
    bed_y: f64,
    bed_z: f64,

    params: BuildParams,

    project_name: String,
    output_dir: PathBuf,

    preview_shapes: Shapes,
    preview_inner: Shapes,
    preview_bbox: Option<(Pt, Pt)>,
    status_msg: String,
    error_msg: Option<String>,
    dirty: bool,
    show_tips: bool,
    show_donate_popup: bool,
    dont_show_donate_again: bool,
    logo: egui::TextureHandle,
    donate_qr_tex: Option<egui::TextureHandle>,
}

impl NeonApp {
    fn new(ctx: &egui::Context) -> Self {
        install_cyrillic_font(ctx);
        ctx.all_styles_mut(|style| {
            style.spacing.scroll = egui::style::ScrollStyle {
                dormant_handle_opacity: 0.65,
                dormant_background_opacity: 0.15,
                foreground_color: true,
                ..egui::style::ScrollStyle::solid()
            };
        });

        let fonts = scan_windows_fonts();
        let default_idx = fonts
            .iter()
            .position(|f| {
                let n = f.name.to_lowercase();
                n.contains("arial bold") || n == "arial" || n.contains("impact") || n.contains("segoe ui bold")
            })
            .unwrap_or(0);

        let font_bytes_cache = fonts
            .get(default_idx)
            .and_then(|f| std::fs::read(&f.path).ok())
            .unwrap_or_default();

        let output_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

        let donate_qr_tex = load_donate_qr_texture(ctx);
        let hide_flag_path = donate_hide_flag_path();
        let hidden_by_user = hide_flag_path.as_ref().map(|p| p.exists()).unwrap_or(false);

        let mut app = Self {
            language_save_failed: false,
            source: InputSource::Text,
            text: "A".to_string(),
            fonts,
            font_search: String::new(),
            selected_font_idx: default_idx,
            custom_font_path: None,
            font_bytes_cache,
            font_preview_cache: HashMap::new(),
            svg_path: None,
            svg_bytes_cache: Vec::new(),
            target_height_mm: 150.0,
            letter_spacing_mm: 2.0,
            connect_bar_mm: 0.0,
            auto_split_sections: false,
            preview_section_idx: 0,
            split_sections: Vec::new(),
            printer_idx: 0,
            bed_x: PRINTERS[0].x,
            bed_y: PRINTERS[0].y,
            bed_z: PRINTERS[0].z,
            params: BuildParams::default(),
            project_name: "neon_sign".to_string(),
            output_dir,
            preview_shapes: Vec::new(),
            preview_inner: Vec::new(),
            preview_bbox: None,
            status_msg: tr("Ready", "Готово к работе").to_string(),
            error_msg: None,
            dirty: true,
            show_tips: false,
            show_donate_popup: !hidden_by_user,
            dont_show_donate_again: hidden_by_user,
            logo: ctx.load_texture("Neon N", {
                let icon = app_icon();
                egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize], &icon.rgba,
                )
            }, egui::TextureOptions::LINEAR),
            donate_qr_tex,
        };
        app.rebuild_preview();
        app
    }

    fn switch_language(&mut self, lang: Language, path: Option<&std::path::Path>) {
        lang.activate();
        self.language_save_failed = !path.is_some_and(|p| lang.save(p).is_ok());
        self.status_msg = tr("Ready", "Готово к работе").into();
        if self.error_msg.is_some() {
            self.rebuild_preview();
        }
    }

    fn load_selected_font(&mut self) {
        if let Some(ref p) = self.custom_font_path {
            if let Ok(b) = std::fs::read(p) {
                self.font_bytes_cache = b;
            }
        } else if let Some(f) = self.fonts.get(self.selected_font_idx) {
            if let Ok(b) = std::fs::read(&f.path) {
                self.font_bytes_cache = b;
            }
        }
        self.dirty = true;
    }

    fn rebuild_preview(&mut self) {
        self.dirty = false;
        self.error_msg = None;

        let res = match self.source {
            InputSource::Text => {
                if self.font_bytes_cache.is_empty() {
                    Err(tr("No font loaded", "Шрифт не загружен").to_string())
                } else {
                    let bar = if self.auto_split_sections { 0.0 } else { self.connect_bar_mm };
                    text_to_shapes(
                        &self.font_bytes_cache,
                        &self.text,
                        self.target_height_mm,
                        self.letter_spacing_mm,
                        bar,
                    )
                }
            }
            InputSource::Svg => {
                if self.svg_bytes_cache.is_empty() {
                    Err(tr("Select an SVG file", "Выберите SVG-файл").to_string())
                } else {
                    svg_to_shapes(&self.svg_bytes_cache, self.target_height_mm)
                }
            }
        };

        match res {
            Ok(raw_shapes) => {
                self.split_sections = if self.auto_split_sections {
                    split_shapes_with_dovetail(
                        &raw_shapes,
                        self.bed_x,
                        self.connect_bar_mm.max(12.0),
                        self.params.clearance_mm,
                    )
                } else {
                    vec![raw_shapes]
                };
                if self.preview_section_idx >= self.split_sections.len() {
                    self.preview_section_idx = 0;
                }
                let shapes = self
                    .split_sections
                    .get(self.preview_section_idx)
                    .cloned()
                    .unwrap_or_default();
                self.preview_bbox = bounding_box(&shapes);
                let inset = match self.params.mode {
                    BuildMode::ThreePartLightbox => {
                        -(self.params.outer_wall_mm + self.params.clearance_mm + self.params.liner_wall_mm)
                    }
                    BuildMode::TwoPartBox => -(self.params.outer_wall_mm + self.params.shelf_width_mm),
                    BuildMode::SolidExtrude => 0.0,
                };
                self.preview_inner = if inset < -0.1 {
                    offset_shapes(&shapes, inset)
                } else {
                    Vec::new()
                };
                self.preview_shapes = shapes;
            }
            Err(e) => {
                self.preview_shapes.clear();
                self.preview_inner.clear();
                self.preview_bbox = None;
                self.error_msg = Some(e);
            }
        }
    }

    fn fit_to_bed(&mut self, count: usize) {
        if self.dirty {
            self.rebuild_preview();
        }
        let original = self.target_height_mm;
        // Recheck because letter spacing in mm changes the aspect ratio.
        for _ in 0..6 {
            let Some((min, max)) = self.preview_bbox else { break };
            let w = (max[0] - min[0]).max(1.0);
            let h = (max[1] - min[1]).max(1.0);
            let cell = |bed: f64, n: usize| {
                (bed - 10.0 - (n - 1) as f64 * stl_gen::GAP_MM) / n as f64
            };
            let scale = (1..=count).map(|cols| {
                let rows = count.div_ceil(cols);
                (cell(self.bed_x, cols) / w).min(cell(self.bed_y, rows) / h)
            }).fold(0.0, f64::max);
            let height = (self.target_height_mm * scale).clamp(20.0, 600.0);
            if scale >= 0.9999 && height <= self.target_height_mm + 0.01 {
                return;
            }
            self.target_height_mm = height;
            self.rebuild_preview();
        }
        self.target_height_mm = original;
        self.rebuild_preview();
        self.error_msg = Some(tr("Cannot fit the model with 5 mm margins. Check the bed size and letter spacing.", "Не удалось вписать модель с полями 5 мм. Проверьте размер стола и интервалы между буквами.").into());
    }

    fn report_wire_hole(&mut self, omitted: bool) {
        if omitted {
            self.status_msg.push_str(tr(
                "\nNo room for the wire hole. Exported without it. Try a smaller diameter or a bolder font.",
                "\nОтверстие под провод не поместилось. Файл сохранён без него. Выберите меньший диаметр или более жирный шрифт.",
            ));
        }
    }

    fn export_3mf(&mut self) {
        if self.dirty {
            self.rebuild_preview();
        }
        if self.preview_shapes.is_empty() {
            self.error_msg = Some(tr("No geometry to export", "Нет геометрии для экспорта").into());
            return;
        }
        if self.split_sections.len() > 1 {
            let mut saved_files = Vec::new();
            let mut any_hole_omitted = false;
            for (idx, sec) in self.split_sections.iter().enumerate() {
                match generate_parts(sec, &self.params) {
                    Ok(result) => {
                        any_hole_omitted |= result.hole_omitted;
                        let filename = format!("{}_part{}.3mf", self.project_name.trim(), idx + 1);
                        let path = self.output_dir.join(&filename);
                        if let Err(e) = write_3mf(&path, &result.parts, self.bed_x, self.bed_y) {
                            self.error_msg = Some(e);
                            return;
                        }
                        saved_files.push(filename);
                    }
                    Err(e) => {
                        self.error_msg = Some(e);
                        return;
                    }
                }
            }
            self.error_msg = None;
            self.status_msg = localized_format!(
                "Saved {} 3MF section projects to {}:\n{}",
                "Сохранено {} секций (.3mf) в {}:\n{}",
                saved_files.len(),
                self.output_dir.display(),
                saved_files.join("\n")
            );
            self.report_wire_hole(any_hole_omitted);
            return;
        }
        match generate_parts(&self.preview_shapes, &self.params) {
            Ok(result) => {
                let parts = result.parts;
                let filename = format!("{}.3mf", self.project_name.trim());
                let path = self.output_dir.join(&filename);
                if let Err(e) = write_3mf(&path, &parts, self.bed_x, self.bed_y) {
                    self.error_msg = Some(e);
                    return;
                }
                self.error_msg = None;
                self.status_msg = localized_format!("Saved 3MF project to {}\nParts with print settings: {}", "Проект .3mf сохранён: {}\n({} деталей с настройками печати)",
                    path.display(),
                    parts.len()
                );
                self.report_wire_hole(result.hole_omitted);
            }
            Err(e) => {
                self.error_msg = Some(e);
            }
        }
    }

    fn export_stls(&mut self) {
        if self.dirty {
            self.rebuild_preview();
        }
        if self.preview_shapes.is_empty() {
            self.error_msg = Some(tr("No geometry to export", "Нет геометрии для экспорта").into());
            return;
        }
        if self.split_sections.len() > 1 {
            let mut saved = Vec::new();
            let mut any_hole_omitted = false;
            for (idx, sec) in self.split_sections.iter().enumerate() {
                match generate_parts(sec, &self.params) {
                    Ok(result) => {
                        any_hole_omitted |= result.hole_omitted;
                        for part in &result.parts {
                            let bad = verify_watertight(&part.tris);
                            let filename = format!("{}_part{}_{}.stl", self.project_name.trim(), idx + 1, part.suffix);
                            let path = self.output_dir.join(&filename);
                            if let Err(e) = write_stl(&path, &part.tris) {
                                self.error_msg = Some(e);
                                return;
                            }
                            saved.push(localized_format!(
                                "{} ({} triangles, unmatched edges: {})",
                                "{} ({} треуг., дыр: {})",
                                filename,
                                part.tris.len(),
                                bad
                            ));
                        }
                    }
                    Err(e) => {
                        self.error_msg = Some(e);
                        return;
                    }
                }
            }
            self.error_msg = None;
            self.status_msg = localized_format!(
                "Saved {} sections to {}:\n{}",
                "Сохранено {} секций в {}:\n{}",
                self.split_sections.len(),
                self.output_dir.display(),
                saved.join("\n")
            );
            self.report_wire_hole(any_hole_omitted);
            return;
        }
        match generate_parts(&self.preview_shapes, &self.params) {
            Ok(result) => {
                let parts = result.parts;
                let mut saved = Vec::new();
                for part in &parts {
                    let bad = verify_watertight(&part.tris);
                    let filename = format!("{}_{}.stl", self.project_name.trim(), part.suffix);
                    let path = self.output_dir.join(&filename);
                    if let Err(e) = write_stl(&path, &part.tris) {
                        self.error_msg = Some(e);
                        return;
                    }
                    saved.push(localized_format!("{} ({} triangles, unmatched edges: {})", "{} ({} треуг., дыр: {})", filename, part.tris.len(), bad));
                }
                self.error_msg = None;
                self.status_msg = localized_format!("Saved to {}:\n{}", "Сохранено в {}:\n{}", self.output_dir.display(), saved.join("\n"));
                self.report_wire_hole(result.hole_omitted);
            }
            Err(e) => {
                self.error_msg = Some(e);
            }
        }
    }
}

fn settings_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .map(|p| p.join("NeonSTLGen"))
}

fn donate_hide_flag_path() -> Option<PathBuf> {
    settings_dir().map(|p| p.join("hide_donate_popup"))
}

fn save_donate_hide_flag(hide: bool) {
    if let Some(path) = donate_hide_flag_path() {
        if hide {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(path, b"1");
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn load_donate_qr_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let bytes = include_bytes!("../assets/donate_qr.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color_img = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture("donate_qr", color_img, egui::TextureOptions::NEAREST))
}

fn install_cyrillic_font(ctx: &egui::Context) {
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\tahoma.ttf",
    ];
    for p in candidates {
        if let Ok(bytes) = std::fs::read(p) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "win_ui".to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "win_ui".to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("win_ui".to_owned());
            ctx.set_fonts(fonts);
            break;
        }
    }
}

fn error_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::LIGHT_RED
    } else {
        egui::Color32::from_rgb(174, 28, 38)
    }
}

fn preview_extent(bounds: Option<(Pt, Pt)>, bed_x: f64, bed_y: f64) -> (f64, f64) {
    let Some((min, max)) = bounds else { return (bed_x, bed_y) };
    (
        bed_x.max(2.0 * min[0].abs().max(max[0].abs())),
        bed_y.max(2.0 * min[1].abs().max(max[1].abs())),
    )
}

impl eframe::App for NeonApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.dirty {
            self.rebuild_preview();
        }

        egui::SidePanel::left("controls")
            .min_width(380.0)
            .max_width(420.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let mut selected = Language::current();
                    ui.label(tr("Language", "Язык"));
                    ui.selectable_value(&mut selected, Language::English, "English");
                    ui.selectable_value(&mut selected, Language::Russian, "Русский");
                    if selected != Language::current() {
                        self.switch_language(selected, language_path().as_deref());
                        ctx.send_viewport_cmd(egui::ViewportCommand::Title(window_title()));
                    }
                });
                if self.language_save_failed {
                    ui.colored_label(ui.visuals().warn_fg_color, tr(
                        "Could not save language. This choice applies to this session only.",
                        "Не удалось сохранить язык. Выбор действует до закрытия программы.",
                    ));
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.image((self.logo.id(), egui::vec2(28.0, 28.0)));
                        ui.heading(format!("NeonSTLGen v{}", env!("CARGO_PKG_VERSION")));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(tr("? Guide", "? Памятка")).clicked() {
                                self.show_tips = !self.show_tips;
                            }
                        });
                    });
                    ui.separator();

                    // 1. Source
                    ui.horizontal(|ui| {
                        ui.label(tr("Source:", "Источник:"));
                        if ui.selectable_value(&mut self.source, InputSource::Text, tr("Text + Font", "Текст + Шрифт")).changed() {
                            self.dirty = true;
                        }
                        if ui.selectable_value(&mut self.source, InputSource::Svg, tr("SVG file", "SVG-файл")).changed() {
                            self.dirty = true;
                        }
                    });

                    match self.source {
                        InputSource::Text => {
                            ui.label(tr("Text (multiple lines supported):", "Текст (поддерживается несколько строк):"));
                            if ui.add(egui::TextEdit::multiline(&mut self.text).desired_rows(2).desired_width(f32::INFINITY)).changed() {
                                self.dirty = true;
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(tr("Font:", "Шрифт:"));
                                ui.add(egui::TextEdit::singleline(&mut self.font_search).hint_text(tr("Search fonts...", "Поиск шрифта...")).desired_width(140.0));
                                if ui.button(tr("Load .ttf/.otf...", "Свой .ttf/.otf...")).clicked() {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .add_filter(tr("Fonts", "Шрифты"), &["ttf", "otf"])
                                        .pick_file()
                                    {
                                        self.custom_font_path = Some(p);
                                        self.load_selected_font();
                                    }
                                }
                            });

                            let current_font_label = if let Some(ref p) = self.custom_font_path {
                                localized_format!("File: {}", "Файл: {}", p.file_name().and_then(|s| s.to_str()).unwrap_or(tr("custom font", "свой шрифт")))
                            } else {
                                self.fonts
                                    .get(self.selected_font_idx)
                                    .map(|f| f.name.clone())
                                    .unwrap_or_else(|| tr("No fonts found", "Нет шрифтов").into())
                            };

                            let search_lc = self.font_search.to_lowercase();
                            let mut picked_idx = None;
                            let mut parsed_this_frame = 0usize;
                            egui::ComboBox::from_id_salt("font_combo")
                                .selected_text(current_font_label)
                                .width(ui.available_width())
                                .wrap()
                                .show_ui(ui, |ui| {
                                    ui.set_width(330.0);
                                    let mut found = false;
                                    for (idx, f) in self.fonts.iter().enumerate() {
                                        if !search_lc.is_empty() && !f.name.to_lowercase().contains(&search_lc) {
                                            continue;
                                        }
                                        found = true;
                                        if !self.font_preview_cache.contains_key(&idx) && parsed_this_frame < 24 {
                                            self.font_preview_cache.insert(idx, font_preview_contours(&f.path));
                                            parsed_this_frame += 1;
                                        }
                                        let is_sel = self.custom_font_path.is_none() && self.selected_font_idx == idx;
                                        let row_resp = ui.horizontal(|ui| {
                                            let (prev_rect, _) = ui.allocate_exact_size(egui::vec2(76.0, 20.0), egui::Sense::hover());
                                            let p = ui.painter_at(prev_rect);
                                            p.rect_filled(prev_rect, 2.0, egui::Color32::from_rgb(30, 34, 42));
                                            if let Some(contours) = self.font_preview_cache.get(&idx) {
                                                let inner = prev_rect.shrink(2.0);
                                                for c in contours {
                                                    if c.len() >= 2 {
                                                        let pts: Vec<egui::Pos2> = c.iter().map(|&[nx, ny]| {
                                                            egui::pos2(
                                                                inner.left() + nx * inner.width(),
                                                                inner.top() + ny * inner.height(),
                                                            )
                                                        }).collect();
                                                        p.add(egui::Shape::closed_line(pts, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(180, 220, 255))));
                                                    }
                                                }
                                            }
                                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                            if ui.selectable_label(is_sel, &f.name).clicked() {
                                                picked_idx = Some(idx);
                                            }
                                        });
                                        if row_resp.response.clicked() {
                                            picked_idx = Some(idx);
                                        }
                                    }
                                    if !found {
                                        ui.label(tr("No matching fonts", "Подходящих шрифтов нет"));
                                    }
                                    if parsed_this_frame >= 24 {
                                        ui.ctx().request_repaint();
                                    }
                                });
                            if let Some(idx) = picked_idx {
                                self.selected_font_idx = idx;
                                self.custom_font_path = None;
                                self.load_selected_font();
                            }

                            ui.horizontal(|ui| {
                                ui.label(tr("Letter spacing (mm):", "Интервал (мм):"));
                                if ui.add(egui::DragValue::new(&mut self.letter_spacing_mm).speed(0.2).range(-5.0..=30.0)).changed() {
                                    self.dirty = true;
                                }
                                ui.label(tr("Bottom bar (mm):", "Планка снизу (мм):"));
                                if ui.add(egui::DragValue::new(&mut self.connect_bar_mm).speed(0.2).range(0.0..=20.0)).changed() {
                                    self.dirty = true;
                                }
                            });
                            if ui.checkbox(&mut self.auto_split_sections, tr("Auto-split long signs with dovetail bar", "Авто-разбиение длинных надписей (планка + замок)")).changed() {
                                if self.auto_split_sections && self.connect_bar_mm < 10.0 {
                                    self.connect_bar_mm = 12.0;
                                }
                                self.dirty = true;
                            }
                        }
                        InputSource::Svg => {
                            ui.horizontal(|ui| {
                                if ui.button(tr("Open SVG file...", "Открыть SVG-файл...")).clicked() {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .add_filter("SVG", &["svg"])
                                        .pick_file()
                                    {
                                        if let Ok(bytes) = std::fs::read(&p) {
                                            self.svg_path = Some(p);
                                            self.svg_bytes_cache = bytes;
                                            self.dirty = true;
                                        }
                                    }
                                }
                                let lbl = self.svg_path.as_ref()
                                    .and_then(|p| p.file_name())
                                    .and_then(|s| s.to_str())
                                    .unwrap_or(tr("No file selected", "файл не выбран"));
                                ui.add(egui::Label::new(lbl).wrap());
                            });
                        }
                    }

                    ui.separator();

                    // 2. Printer
                    ui.label(tr("Printer (build volume):", "Принтер (область печати):"));
                    let prev_idx = self.printer_idx;
                    egui::ComboBox::from_id_salt("printer_combo")
                        .selected_text(PRINTERS[self.printer_idx].display_name())
                        .width(340.0)
                        .show_ui(ui, |ui| {
                            for (i, p) in PRINTERS.iter().enumerate() {
                                ui.selectable_value(&mut self.printer_idx, i, p.display_name());
                            }
                        });
                    if self.printer_idx != prev_idx && self.printer_idx < PRINTERS.len() - 1 {
                        self.bed_x = PRINTERS[self.printer_idx].x;
                        self.bed_y = PRINTERS[self.printer_idx].y;
                        self.bed_z = PRINTERS[self.printer_idx].z;
                    }
                    if self.printer_idx == PRINTERS.len() - 1 {
                        ui.horizontal(|ui| {
                            ui.label("X:");
                            ui.add(egui::DragValue::new(&mut self.bed_x).range(50.0..=1000.0));
                            ui.label("Y:");
                            ui.add(egui::DragValue::new(&mut self.bed_y).range(50.0..=1000.0));
                            ui.label("Z:");
                            ui.add(egui::DragValue::new(&mut self.bed_z).range(50.0..=1000.0));
                        });
                    }

                    ui.separator();

                    // 3. Mode & Dimensions
                    ui.label(tr("Construction:", "Тип конструкции:"));
                    if ui.radio_value(&mut self.params.mode, BuildMode::ThreePartLightbox, tr("3 parts: Black shell + White insert + Lid", "3 части: Чёрный корпус + Белый стакан + Крышка")).changed() {
                        self.dirty = true;
                    }
                    if ui.radio_value(&mut self.params.mode, BuildMode::TwoPartBox, tr("2 parts: Shell with ledge + Lid", "2 части: Корпус с полкой + Крышка")).changed() {
                        self.dirty = true;
                    }
                    if ui.radio_value(&mut self.params.mode, BuildMode::SolidExtrude, tr("Solid extrusion", "Объёмный контур (без полости)")).changed() {
                        self.dirty = true;
                    }

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(tr("Model height (mm):", "Высота модели (мм):"));
                        if ui.add(egui::DragValue::new(&mut self.target_height_mm).speed(1.0).range(20.0..=600.0)).changed() {
                            self.dirty = true;
                        }
                        if ui.button(tr("Fit to bed", "Вписать в стол")).clicked() {
                            self.fit_to_bed(1);
                        }
                    });

                    if ui.button(tr("Fit 3MF set to bed", "Вписать комплект 3MF в стол")).clicked() {
                        let count = match self.params.mode {
                            BuildMode::ThreePartLightbox => 3,
                            BuildMode::TwoPartBox => 2,
                            BuildMode::SolidExtrude => 1,
                        };
                        self.fit_to_bed(count);
                    }

                    egui::Grid::new("dims_grid").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                        ui.label(tr("Body depth (mm):", "Глубина корпуса (мм):"));
                        if ui.add(egui::DragValue::new(&mut self.params.total_depth_mm).speed(0.5).range(5.0..=120.0)).changed() {
                            self.dirty = true;
                        }
                        ui.end_row();

                        if self.params.mode != BuildMode::SolidExtrude {
                            ui.label(tr("Outer wall thickness (mm):", "Толщина внешней стенки (мм):"));
                            if ui.add(egui::DragValue::new(&mut self.params.outer_wall_mm).speed(0.1).range(0.8..=6.0)).changed() {
                                self.dirty = true;
                            }
                            ui.end_row();

                            ui.label(tr("Back thickness (mm):", "Толщина задней стенки (мм):"));
                            if ui.add(egui::DragValue::new(&mut self.params.back_thickness_mm).speed(0.1).range(0.8..=6.0)).changed() {
                                self.dirty = true;
                            }
                            ui.end_row();

                            if self.params.mode == BuildMode::ThreePartLightbox {
                                ui.label(tr("Insert wall thickness (mm):", "Стенка белого стакана (мм):"));
                                if ui.add(egui::DragValue::new(&mut self.params.liner_wall_mm).speed(0.1).range(0.6..=4.0)).changed() {
                                    self.dirty = true;
                                }
                                ui.end_row();
                            } else {
                                ui.label(tr("Lid ledge width (mm):", "Ширина полки под крышку (мм):"));
                                if ui.add(egui::DragValue::new(&mut self.params.shelf_width_mm).speed(0.1).range(0.6..=4.0)).changed() {
                                    self.dirty = true;
                                }
                                ui.end_row();
                            }

                            ui.label(tr("Lid thickness (mm):", "Толщина крышки (мм):"));
                            if ui.add(egui::DragValue::new(&mut self.params.lid_thickness_mm).speed(0.1).range(0.4..=3.0)).changed() {
                                self.dirty = true;
                            }
                            ui.end_row();

                            ui.label(tr("Fit clearance (mm):", "Зазор посадки (мм):"));
                            if ui.add(egui::DragValue::new(&mut self.params.clearance_mm).speed(0.05).range(0.05..=1.0)).changed() {
                                self.dirty = true;
                            }
                            ui.end_row();

                            ui.label(tr("Wire hole diameter (mm, 0 = off):", "Отверстие под провод (мм, 0=нет):"));
                            if ui.add(egui::DragValue::new(&mut self.params.wire_hole_dia_mm).speed(0.5).range(0.0..=15.0)).changed() {
                                self.dirty = true;
                            }
                            ui.end_row();
                        }
                    });

                    ui.separator();

                    // 4. Export
                    ui.horizontal(|ui| {
                        ui.label(tr("File name:", "Имя файлов:"));
                        ui.add(egui::TextEdit::singleline(&mut self.project_name).desired_width(140.0));
                    });
                    ui.horizontal(|ui| {
                        if ui.button(tr("Output folder...", "Папка сохранения...")).clicked() {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                self.output_dir = dir;
                            }
                        }
                        ui.add(egui::Label::new(self.output_dir.file_name().and_then(|s| s.to_str()).unwrap_or("...")).wrap())
                            .on_hover_text(self.output_dir.display().to_string());
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.add_sized([166.0, 36.0], egui::Button::new(tr("Export STL", "Сгенерировать STL"))).clicked() {
                            self.export_stls();
                        }
                        if ui.add_sized([166.0, 36.0], egui::Button::new(tr("Export 3MF project", "Проект .3mf (слайсер)"))).clicked() {
                            self.export_3mf();
                        }
                    });

                    if let Some(ref err) = self.error_msg {
                        ui.colored_label(error_color(ui), err);
                    } else {
                        ui.label(&self.status_msg);
                    }
                });
            });

        // Right panel: Live 2D Bed Preview
        egui::CentralPanel::default().show(ctx, |ui| {
            let (w_mm, h_mm) = self
                .preview_bbox
                .map(|(a, b)| (b[0] - a[0], b[1] - a[1]))
                .unwrap_or((0.0, 0.0));

            let fits = w_mm <= self.bed_x && h_mm <= self.bed_y && self.params.total_depth_mm <= self.bed_z;

            ui.horizontal_wrapped(|ui| {
                ui.heading(localized_format!("Size: {:.1} × {:.1} × {:.1} mm", "Габариты: {:.1} × {:.1} × {:.1} мм",
                    w_mm, h_mm, self.params.total_depth_mm
                ));
                if self.preview_shapes.is_empty() {
                    ui.label(tr("No outline", "Нет контура"));
                } else if fits {
                    ui.colored_label(if ui.visuals().dark_mode { egui::Color32::LIGHT_GREEN } else { egui::Color32::from_rgb(0, 110, 56) }, tr("Outline fits the bed", "Контур помещается на стол"));
                } else {
                    ui.colored_label(error_color(ui), tr("Exceeds build volume!", "Не помещается на стол!"));
                }
                if self.split_sections.len() > 1 {
                    ui.separator();
                    ui.label(localized_format!("Section {}/{}", "Секция {}/{}", self.preview_section_idx + 1, self.split_sections.len()));
                    if ui.button("<").clicked() && self.preview_section_idx > 0 {
                        self.preview_section_idx -= 1;
                        self.dirty = true;
                    }
                    if ui.button(">").clicked() && self.preview_section_idx + 1 < self.split_sections.len() {
                        self.preview_section_idx += 1;
                        self.dirty = true;
                    }
                }
            });

            let avail = ui.available_size();
            let (rect, _) = ui.allocate_exact_size(avail, egui::Sense::hover());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(26, 28, 34));

            let pad = 24.0;
            // Keep the entire outline visible even when it extends beyond the bed.
            let (view_w, view_h) = preview_extent(self.preview_bbox, self.bed_x, self.bed_y);
            let scale = ((rect.width() - 2.0 * pad).max(1.0) / view_w as f32)
                .min((rect.height() - 2.0 * pad).max(1.0) / view_h as f32);

            let bed_w = self.bed_x as f32 * scale;
            let bed_h = self.bed_y as f32 * scale;
            let bed_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(bed_w, bed_h));

            // Draw printer bed
            painter.rect_filled(bed_rect, 2.0, egui::Color32::from_rgb(38, 42, 50));
            painter.rect_stroke(bed_rect, 2.0, egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(110, 120, 140)), egui::StrokeKind::Outside);

            // 10mm grid
            let grid_step = 10.0 * scale;
            let mut gx = bed_rect.left() + grid_step;
            while gx < bed_rect.right() {
                painter.line_segment(
                    [egui::pos2(gx, bed_rect.top()), egui::pos2(gx, bed_rect.bottom())],
                    egui::Stroke::new(0.5_f32, egui::Color32::from_rgb(55, 60, 70)),
                );
                gx += grid_step;
            }
            let mut gy = bed_rect.top() + grid_step;
            while gy < bed_rect.bottom() {
                painter.line_segment(
                    [egui::pos2(bed_rect.left(), gy), egui::pos2(bed_rect.right(), gy)],
                    egui::Stroke::new(0.5_f32, egui::Color32::from_rgb(55, 60, 70)),
                );
                gy += grid_step;
            }

            let to_screen = |pt: Pt| -> egui::Pos2 {
                egui::pos2(
                    bed_rect.center().x + pt[0] as f32 * scale,
                    bed_rect.center().y - pt[1] as f32 * scale,
                )
            };

            let outer_color = if fits {
                egui::Color32::from_rgb(90, 220, 140)
            } else {
                error_color(ui)
            };

            for shape in &self.preview_shapes {
                for contour in shape {
                    if contour.len() >= 2 {
                        let pts: Vec<egui::Pos2> = contour.iter().map(|&p| to_screen(p)).collect();
                        painter.add(egui::Shape::closed_line(pts, egui::Stroke::new(2.0_f32, outer_color)));
                    }
                }
            }
            for shape in &self.preview_inner {
                for contour in shape {
                    if contour.len() >= 2 {
                        let pts: Vec<egui::Pos2> = contour.iter().map(|&p| to_screen(p)).collect();
                        painter.add(egui::Shape::closed_line(pts, egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(130, 190, 255))));
                    }
                }
            }
        });

        if self.show_tips {
            let mut open = self.show_tips;
            egui::Window::new(tr("Printing and assembly guide", "Рекомендации по печати и сборке"))
                .open(&mut open)
                .default_width(520.0)
                .resizable(true)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.heading(tr("1. How the three-part lightbox works", "1. Зачем 3-слойная схема (Чёрный + Белый + Крышка)"));
                        ui.label(tr("• The dark shell blocks stray light and keeps the outline sharp.", "• Чёрный (тёмный) корпус снаружи блокирует паразитный свет — контур буквы остаётся чётким."));
                        ui.label(tr("• The white insert reflects light and supports the lid along its top edge.", "• Белый внутренний стакан работает как отражатель и его верхний край служит полкой под крышку."));
                        ui.label(tr("• The diffuser rests on the insert, flush with the shell.", "• Крышка-рассеиватель ложится прямо на торец белого стакана и встаёт заподлицо."));
                        ui.add_space(6.0);

                        ui.heading(tr("2. Suggested print settings", "2. Рекомендуемые настройки печати"));
                        ui.label(tr("• Shell and insert: PETG or PLA, 3 walls, 15% Gyroid or Cross Hatch infill, no supports.", "• Корпус и белый стакан: PETG (или PLA), 3 периметра, заполнение Gyroid / Cross Hatch 15%, без поддержек."));
                        ui.label(tr("• Diffuser: white PLA or PETG, 100% infill, 4–5 solid layers, 0.8–1.2 mm thick.", "• Крышка-рассеиватель: белый PLA или PETG, 100% заполнение (4–5 сплошных слоёв, толщина 0.8–1.2 мм)."));
                        ui.label(tr("• Print the lid face down on textured PEI for a matte finish.", "• Лайфхак: печатайте крышку лицевой стороной вниз на текстурированный PEI-стол — получится аккуратная матовая фактура без видимых линий."));
                        ui.label(tr("• If the fit is tight, try increasing the clearance to 0.30–0.35 mm.", "• Если детали туго входят — увеличьте «Зазор посадки» до 0.30–0.35 мм."));
                        ui.add_space(6.0);

                        ui.heading(tr("3. LED strips and assembly", "3. Светодиодная лента и сборка"));
                        ui.label(tr("• A dense COB strip (320+ LEDs/m) helps reduce visible spots.", "• Лучше всего брать COB-ленту (320+ диодов/м) — она светит сплошной линией без точек."));
                        ui.label(tr("• Check the voltage and current requirements of your strip and power supply.", "• Проверьте требования к напряжению и току для ленты и блока питания."));
                        ui.label(tr("• Attach the strip to the inner walls or base before fitting the insert into the shell.", "• Клейте ленту по внутренним стенкам или на белое дно до установки стакана в чёрный корпус."));
                        ui.label(tr("• Cut only at the marked points. Use non-acidic soldering flux and insulate joints with heat shrink.", "• Режьте строго по меткам, паяйте бескислотным флюсом (канифоль, ЛТИ-120), изолируйте термоусадкой."));
                        ui.add_space(10.0);
                        ui.separator();
                        ui.heading(tr("Support the project", "Поддержать проект"));
                        ui.label(tr("If NeonSTLGen helped you build a lightbox, you can support development here.", "Если программа помогла в печати и сборке светильников, вы можете поддержать разработку донатом:"));
                        ui.horizontal(|ui| {
                            ui.hyperlink_to(tr("Donate on Boosty", "Boosty / Донат"), "https://boosty.to/garipov_aidar/donate");
                            ui.label("•");
                            ui.hyperlink_to(tr("Star on GitHub", "GitHub / Звезда"), "https://github.com/garipov-ar/NeonSTLGen");
                        });
                    });
                });
            self.show_tips = open;
        }

        if self.show_donate_popup {
            let mut open = self.show_donate_popup;
            egui::Window::new(tr("Support NeonSTLGen", "Поддержать проект NeonSTLGen"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(tr("NeonSTLGen is free to use.", "Программа полностью бесплатна."));
                        ui.label(tr("Enjoyed making your lightbox? You can support the developer.", "Если она помогла сделать крутой светильник — можно поддержать автора!"));
                        ui.add_space(8.0);
                        if let Some(ref tex) = self.donate_qr_tex {
                            ui.image((tex.id(), egui::vec2(160.0, 160.0)));
                            ui.add_space(6.0);
                        }
                        ui.hyperlink_to(tr("Open Boosty", "Открыть Boosty (донат)"), "https://boosty.to/garipov_aidar/donate");
                        ui.add_space(8.0);
                        if ui.checkbox(&mut self.dont_show_donate_again, tr("Don't show this again at startup", "Больше не показывать при запуске")).changed() {
                            save_donate_hide_flag(self.dont_show_donate_again);
                        }
                        ui.add_space(6.0);
                        if ui.add_sized([140.0, 28.0], egui::Button::new(tr("Close", "Закрыть"))).clicked() {
                            self.show_donate_popup = false;
                        }
                    });
                });
            if !open {
                self.show_donate_popup = false;
            }
        }
    }
}

fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/branding/app.png"))
        .expect("embedded Neon N PNG")
}

fn window_title() -> String {
    localized_format!(
        "NeonSTLGen v{} — Lightbox designer for 3D printing",
        "NeonSTLGen v{} — Генератор светильников для 3D-печати",
        env!("CARGO_PKG_VERSION")
    )
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(app_icon())
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([850.0, 560.0]),
        ..Default::default()
    };
    language_path().as_deref().map(Language::load).unwrap_or_default().activate();
    let title = window_title();
    eframe::run_native(
        &title,
        options,
        Box::new(|cc| Ok(Box::new(NeonApp::new(&cc.egui_ctx)))),
    )
}

#[test]
fn fit_and_export_lightbox_on_220mm_bed() {
    let mut app = NeonApp::new(&egui::Context::default());
    app.text = "AO".into();
    app.font_bytes_cache = std::fs::read(r"C:\Windows\Fonts\arial.ttf").unwrap();
    app.bed_x = 220.0;
    app.bed_y = 220.0;
    app.dirty = true;
    app.fit_to_bed(3);
    assert!(app.error_msg.is_none(), "{:?}", app.error_msg);
    app.output_dir = std::env::temp_dir();
    app.project_name = format!("neon-fit-{}", std::process::id());
    let result = generate_parts(&app.preview_shapes, &app.params).unwrap();
    assert!(result.hole_omitted);
    let parts = result.parts;
    assert_eq!(parts.len(), 3);
    for part in &parts {
        assert_eq!(verify_watertight(&part.tris), 0, "{}", part.suffix);
    }
    app.export_3mf();
    assert!(app.error_msg.is_none(), "{:?}", app.error_msg);
    let path = app.output_dir.join(format!("{}.3mf", app.project_name));
    assert!(path.metadata().unwrap().len() > 0);
    if let Some(dir) = std::env::var_os("NEON_SAMPLE_DIR") {
        std::fs::copy(&path, PathBuf::from(dir).join("AO.3mf")).unwrap();
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn export_svg_as_binary_stl() {
    let shapes = contours::svg_to_shapes(include_bytes!("../assets/branding/logo.svg"), 100.0)
        .expect("Neon N paths");
    let parts = generate_parts(&shapes, &BuildParams::default()).unwrap().parts;
    assert_eq!(parts.len(), 3);
    for part in parts {
        assert!(!part.tris.is_empty());
        assert_eq!(verify_watertight(&part.tris), 0);
        let path = std::env::temp_dir().join(format!("neon-svg-{}.stl", std::process::id()));
        stl_gen::write_stl(&path, &part.tris).unwrap();
        let data = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(data.len(), 84 + 50 * part.tris.len());
        assert_eq!(u32::from_le_bytes(data[80..84].try_into().unwrap()) as usize, part.tris.len());
    }
}

#[test]
fn switching_language_preserves_design_and_updates_messages() {
    let path = std::env::temp_dir().join(format!("neon-switch-{}.txt", std::process::id()));
    let mut app = NeonApp::new(&egui::Context::default());
    app.text = "Привет AO".into();
    app.bed_x = 321.0;
    app.source = InputSource::Svg;
    app.rebuild_preview();
    assert_eq!(app.error_msg.as_deref(), Some("Select an SVG file"));
    app.switch_language(Language::Russian, Some(&path));
    assert_eq!(Language::load(&path), Language::Russian);
    assert!(window_title().contains("Генератор"));
    assert_eq!(app.error_msg.as_deref(), Some("Выберите SVG-файл"));
    app.switch_language(Language::English, Some(&path));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "en");
    assert!(window_title().contains("Lightbox"));
    assert_eq!(app.error_msg.as_deref(), Some("Select an SVG file"));
    assert_eq!(app.text, "Привет AO");
    assert_eq!(app.bed_x, 321.0);
    assert!(!app.language_save_failed);
    app.switch_language(Language::Russian, None);
    assert!(app.language_save_failed);
    assert_eq!(Language::current(), Language::Russian);
    Language::English.activate();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn preview_encloses_bed_and_oversized_off_center_outlines() {
    assert_eq!(preview_extent(None, 220., 180.), (220., 180.));
    assert_eq!(preview_extent(Some(([-40., -20.], [40., 20.])), 220., 180.), (220., 180.));
    assert_eq!(preview_extent(Some(([-500., -30.], [300., 200.])), 220., 180.), (1000., 400.));
}
