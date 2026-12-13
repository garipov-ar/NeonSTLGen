#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod contours;
mod stl_gen;

use contours::{
    bounding_box, font_preview_contours, offset_shapes, scan_windows_fonts, svg_to_shapes,
    text_to_shapes, FontEntry, Pt, Shapes,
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
    PrinterPreset { name: "Свой размер", x: 220.0, y: 220.0, z: 250.0 },
];

struct NeonApp {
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
    donate_qr_tex: Option<egui::TextureHandle>,
}

impl NeonApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_cyrillic_font(&cc.egui_ctx);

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

        let donate_qr_tex = load_donate_qr_texture(&cc.egui_ctx);
        let hide_flag_path = donate_hide_flag_path();
        let hidden_by_user = hide_flag_path.as_ref().map(|p| p.exists()).unwrap_or(false);

        let mut app = Self {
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
            status_msg: "Готово к работе".to_string(),
            error_msg: None,
            dirty: true,
            show_tips: false,
            show_donate_popup: !hidden_by_user,
            dont_show_donate_again: hidden_by_user,
            donate_qr_tex,
        };
        app.rebuild_preview();
        app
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
                    Err("Шрифт не загружен".to_string())
                } else {
                    text_to_shapes(
                        &self.font_bytes_cache,
                        &self.text,
                        self.target_height_mm,
                        self.letter_spacing_mm,
                        self.connect_bar_mm,
                    )
                }
            }
            InputSource::Svg => {
                if self.svg_bytes_cache.is_empty() {
                    Err("Выберите SVG-файл".to_string())
                } else {
                    svg_to_shapes(&self.svg_bytes_cache, self.target_height_mm)
                }
            }
        };

        match res {
            Ok(shapes) => {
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

    fn fit_to_bed(&mut self) {
        if let Some((min_p, max_p)) = self.preview_bbox {
            let w = (max_p[0] - min_p[0]).max(1.0);
            let h = (max_p[1] - min_p[1]).max(1.0);
            let margin = 10.0;
            let sx = (self.bed_x - margin) / w;
            let sy = (self.bed_y - margin) / h;
            let scale = sx.min(sy);
            self.target_height_mm = (self.target_height_mm * scale).clamp(20.0, self.bed_y - margin);
            self.dirty = true;
        }
    }

    fn export_3mf(&mut self) {
        if self.dirty {
            self.rebuild_preview();
        }
        if self.preview_shapes.is_empty() {
            self.error_msg = Some("Нет геометрии для экспорта".into());
            return;
        }
        match generate_parts(&self.preview_shapes, &self.params) {
            Ok(parts) => {
                let filename = format!("{}.3mf", self.project_name.trim());
                let path = self.output_dir.join(&filename);
                if let Err(e) = write_3mf(&path, &parts, self.bed_x, self.bed_y) {
                    self.error_msg = Some(e);
                    return;
                }
                self.error_msg = None;
                self.status_msg = format!(
                    "Проект .3mf сохранён: {}\n({} деталей с настройками печати)",
                    path.display(),
                    parts.len()
                );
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
            self.error_msg = Some("Нет геометрии для экспорта".into());
            return;
        }
        match generate_parts(&self.preview_shapes, &self.params) {
            Ok(parts) => {
                let mut saved = Vec::new();
                for part in &parts {
                    let bad = verify_watertight(&part.tris);
                    let filename = format!("{}_{}.stl", self.project_name.trim(), part.suffix);
                    let path = self.output_dir.join(&filename);
                    if let Err(e) = write_stl(&path, &part.tris) {
                        self.error_msg = Some(e);
                        return;
                    }
                    saved.push(format!("{} ({} треуг., дыр: {})", filename, part.tris.len(), bad));
                }
                self.error_msg = None;
                self.status_msg = format!("Сохранено в {}:\n{}", self.output_dir.display(), saved.join("\n"));
            }
            Err(e) => {
                self.error_msg = Some(e);
            }
        }
    }
}

fn donate_hide_flag_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("NeonSTLGen").join("hide_donate_popup"))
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

impl eframe::App for NeonApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.dirty {
            self.rebuild_preview();
        }

        egui::SidePanel::left("controls")
            .min_width(370.0)
            .max_width(420.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading(format!("NeonSTLGen v{}", env!("CARGO_PKG_VERSION")));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("? Памятка").clicked() {
                                self.show_tips = !self.show_tips;
                            }
                        });
                    });
                    ui.separator();

                    // 1. Source
                    ui.horizontal(|ui| {
                        ui.label("Источник:");
                        if ui.selectable_value(&mut self.source, InputSource::Text, "Текст + Шрифт").changed() {
                            self.dirty = true;
                        }
                        if ui.selectable_value(&mut self.source, InputSource::Svg, "SVG-файл").changed() {
                            self.dirty = true;
                        }
                    });

                    match self.source {
                        InputSource::Text => {
                            ui.label("Текст (поддерживается несколько строк):");
                            if ui.add(egui::TextEdit::multiline(&mut self.text).desired_rows(2).desired_width(f32::INFINITY)).changed() {
                                self.dirty = true;
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label("Шрифт:");
                                ui.add(egui::TextEdit::singleline(&mut self.font_search).hint_text("Поиск шрифта...").desired_width(140.0));
                                if ui.button("Свой .ttf/.otf...").clicked() {
                                    if let Some(p) = rfd::FileDialog::new()
                                        .add_filter("Шрифты", &["ttf", "otf"])
                                        .pick_file()
                                    {
                                        self.custom_font_path = Some(p);
                                        self.load_selected_font();
                                    }
                                }
                            });

                            let current_font_label = if let Some(ref p) = self.custom_font_path {
                                format!("Файл: {}", p.file_name().and_then(|s| s.to_str()).unwrap_or("custom"))
                            } else {
                                self.fonts
                                    .get(self.selected_font_idx)
                                    .map(|f| f.name.clone())
                                    .unwrap_or_else(|| "Нет шрифтов".into())
                            };

                            let search_lc = self.font_search.to_lowercase();
                            let mut picked_idx = None;
                            let mut parsed_this_frame = 0usize;
                            egui::ComboBox::from_id_salt("font_combo")
                                .selected_text(current_font_label)
                                .width(360.0)
                                .show_ui(ui, |ui| {
                                    ui.set_min_width(340.0);
                                    for (idx, f) in self.fonts.iter().enumerate() {
                                        if !search_lc.is_empty() && !f.name.to_lowercase().contains(&search_lc) {
                                            continue;
                                        }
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
                                            if ui.selectable_label(is_sel, &f.name).clicked() {
                                                picked_idx = Some(idx);
                                            }
                                        });
                                        if row_resp.response.clicked() {
                                            picked_idx = Some(idx);
                                        }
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
                                ui.label("Интервал (мм):");
                                if ui.add(egui::DragValue::new(&mut self.letter_spacing_mm).speed(0.2).range(-5.0..=30.0)).changed() {
                                    self.dirty = true;
                                }
                                ui.label("Планка снизу (мм):");
                                if ui.add(egui::DragValue::new(&mut self.connect_bar_mm).speed(0.2).range(0.0..=20.0)).changed() {
                                    self.dirty = true;
                                }
                            });
                        }
                        InputSource::Svg => {
                            ui.horizontal(|ui| {
                                if ui.button("Открыть SVG-файл...").clicked() {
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
                                    .unwrap_or("файл не выбран");
                                ui.label(lbl);
                            });
                        }
                    }

                    ui.separator();

                    // 2. Printer
                    ui.label("Принтер (макс. стол):");
                    let prev_idx = self.printer_idx;
                    egui::ComboBox::from_id_salt("printer_combo")
                        .selected_text(PRINTERS[self.printer_idx].name)
                        .width(340.0)
                        .show_ui(ui, |ui| {
                            for (i, p) in PRINTERS.iter().enumerate() {
                                ui.selectable_value(&mut self.printer_idx, i, p.name);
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
                    ui.label("Тип конструкции:");
                    if ui.radio_value(&mut self.params.mode, BuildMode::ThreePartLightbox, "3 части: Чёрный корпус + Белый стакан + Крышка").changed() {
                        self.dirty = true;
                    }
                    if ui.radio_value(&mut self.params.mode, BuildMode::TwoPartBox, "2 части: Корпус с полкой + Крышка").changed() {
                        self.dirty = true;
                    }
                    if ui.radio_value(&mut self.params.mode, BuildMode::SolidExtrude, "Объёмный контур (без полости)").changed() {
                        self.dirty = true;
                    }

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Высота модели (мм):");
                        if ui.add(egui::DragValue::new(&mut self.target_height_mm).speed(1.0).range(20.0..=600.0)).changed() {
                            self.dirty = true;
                        }
                        if ui.button("Вписать в стол").clicked() {
                            self.fit_to_bed();
                        }
                    });

                    egui::Grid::new("dims_grid").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                        ui.label("Глубина корпуса (мм):");
                        if ui.add(egui::DragValue::new(&mut self.params.total_depth_mm).speed(0.5).range(5.0..=120.0)).changed() {
                            self.dirty = true;
                        }
                        ui.end_row();

                        if self.params.mode != BuildMode::SolidExtrude {
                            ui.label("Толщина внешней стенки (мм):");
                            if ui.add(egui::DragValue::new(&mut self.params.outer_wall_mm).speed(0.1).range(0.8..=6.0)).changed() {
                                self.dirty = true;
                            }
                            ui.end_row();

                            ui.label("Толщина задней стенки (мм):");
                            if ui.add(egui::DragValue::new(&mut self.params.back_thickness_mm).speed(0.1).range(0.8..=6.0)).changed() {
                                self.dirty = true;
                            }
                            ui.end_row();

                            if self.params.mode == BuildMode::ThreePartLightbox {
                                ui.label("Стенка белого стакана (мм):");
                                if ui.add(egui::DragValue::new(&mut self.params.liner_wall_mm).speed(0.1).range(0.6..=4.0)).changed() {
                                    self.dirty = true;
                                }
                                ui.end_row();
                            } else {
                                ui.label("Ширина полки под крышку (мм):");
                                if ui.add(egui::DragValue::new(&mut self.params.shelf_width_mm).speed(0.1).range(0.6..=4.0)).changed() {
                                    self.dirty = true;
                                }
                                ui.end_row();
                            }

                            ui.label("Толщина крышки (мм):");
                            if ui.add(egui::DragValue::new(&mut self.params.lid_thickness_mm).speed(0.1).range(0.4..=3.0)).changed() {
                                self.dirty = true;
                            }
                            ui.end_row();

                            ui.label("Зазор посадки (мм):");
                            if ui.add(egui::DragValue::new(&mut self.params.clearance_mm).speed(0.05).range(0.05..=1.0)).changed() {
                                self.dirty = true;
                            }
                            ui.end_row();

                            ui.label("Отверстие под провод (мм, 0=нет):");
                            if ui.add(egui::DragValue::new(&mut self.params.wire_hole_dia_mm).speed(0.5).range(0.0..=15.0)).changed() {
                                self.dirty = true;
                            }
                            ui.end_row();
                        }
                    });

                    ui.separator();

                    // 4. Export
                    ui.horizontal(|ui| {
                        ui.label("Имя файлов:");
                        ui.add(egui::TextEdit::singleline(&mut self.project_name).desired_width(140.0));
                    });
                    ui.horizontal(|ui| {
                        if ui.button("Папка сохранения...").clicked() {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                self.output_dir = dir;
                            }
                        }
                        ui.label(self.output_dir.file_name().and_then(|s| s.to_str()).unwrap_or("..."));
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.add_sized([166.0, 36.0], egui::Button::new("Сгенерировать STL")).clicked() {
                            self.export_stls();
                        }
                        if ui.add_sized([166.0, 36.0], egui::Button::new("Проект .3mf (слайсер)")).clicked() {
                            self.export_3mf();
                        }
                    });

                    if let Some(ref err) = self.error_msg {
                        ui.colored_label(egui::Color32::from_rgb(240, 80, 80), err);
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

            ui.horizontal(|ui| {
                ui.heading(format!(
                    "Габариты: {:.1} × {:.1} × {:.1} мм",
                    w_mm, h_mm, self.params.total_depth_mm
                ));
                ui.add_space(16.0);
                if self.preview_shapes.is_empty() {
                    ui.colored_label(egui::Color32::GRAY, "Нет контура");
                } else if fits {
                    ui.colored_label(egui::Color32::from_rgb(70, 210, 110), "Помещается на стол");
                } else {
                    ui.colored_label(egui::Color32::from_rgb(240, 80, 80), "Не помещается на стол!");
                }
            });

            let avail = ui.available_size();
            let (rect, _) = ui.allocate_exact_size(avail, egui::Sense::hover());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(26, 28, 34));

            let pad = 24.0;
            let scale = ((rect.width() - 2.0 * pad) / self.bed_x as f32)
                .min((rect.height() - 2.0 * pad) / self.bed_y as f32)
                .max(0.1);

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
                egui::Color32::from_rgb(240, 80, 80)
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
            egui::Window::new("Рекомендации по печати и сборке")
                .open(&mut open)
                .default_width(520.0)
                .resizable(true)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.heading("1. Зачем 3-слойная схема (Чёрный + Белый + Крышка)");
                        ui.label("• Чёрный (тёмный) корпус снаружи блокирует паразитный свет — контур буквы остаётся чётким.");
                        ui.label("• Белый внутренний стакан работает как отражатель (яркость выше в 1.5–2 раза) и его верхний край служит полкой под крышку.");
                        ui.label("• Крышка-рассеиватель ложится прямо на торец белого стакана и встаёт заподлицо.");
                        ui.add_space(6.0);

                        ui.heading("2. Рекомендуемые настройки печати");
                        ui.label("• Корпус и белый стакан: PETG (или PLA), 3 периметра, заполнение Gyroid / Cross Hatch 15%, без поддержек.");
                        ui.label("• Крышка-рассеиватель: белый PLA или PETG, 100% заполнение (4–5 сплошных слоёв, толщина 0.8–1.2 мм).");
                        ui.label("• Лайфхак: печатайте крышку лицевой стороной вниз на текстурированный PEI-стол — получится аккуратная матовая фактура без видимых линий.");
                        ui.label("• Если детали туго входят — увеличьте «Зазор посадки» до 0.30–0.35 мм.");
                        ui.add_space(6.0);

                        ui.heading("3. Светодиодная лента и пайка");
                        ui.label("• Лучше всего брать COB-ленту (320+ диодов/м) — она светит сплошной линией без точек.");
                        ui.label("• 5V (USB) — удобно для маленьких ночников до 1–1.5 м ленты; 12V — для крупных букв и вывесок (меньше просадка яркости).");
                        ui.label("• Клейте ленту по внутренним стенкам или на белое дно до установки стакана в чёрный корпус.");
                        ui.label("• Режьте строго по меткам, паяйте бескислотным флюсом (канифоль, ЛТИ-120), изолируйте термоусадкой.");
                        ui.add_space(10.0);
                        ui.separator();
                        ui.heading("Поддержать проект");
                        ui.label("Если программа помогла в печати и сборке светильников, вы можете поддержать разработку донатом:");
                        ui.horizontal(|ui| {
                            ui.hyperlink_to("Boosty / Донат", "https://boosty.to/garipov_aidar/donate");
                            ui.label("•");
                            ui.hyperlink_to("GitHub / Звезда", "https://github.com/garipov-ar/NeonSTLGen");
                        });
                    });
                });
            self.show_tips = open;
        }

        if self.show_donate_popup {
            let mut open = self.show_donate_popup;
            egui::Window::new("Поддержать проект NeonSTLGen")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.label("Программа полностью бесплатна.");
                        ui.label("Если она помогла сделать крутой светильник — можно поддержать автора!");
                        ui.add_space(8.0);
                        if let Some(ref tex) = self.donate_qr_tex {
                            ui.image((tex.id(), egui::vec2(160.0, 160.0)));
                            ui.add_space(6.0);
                        }
                        ui.hyperlink_to("Открыть Boosty (донат)", "https://boosty.to/garipov_aidar/donate");
                        ui.add_space(8.0);
                        if ui.checkbox(&mut self.dont_show_donate_again, "Больше не показывать при запуске").changed() {
                            save_donate_hide_flag(self.dont_show_donate_again);
                        }
                        ui.add_space(6.0);
                        if ui.add_sized([140.0, 28.0], egui::Button::new("Закрыть")).clicked() {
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

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([850.0, 560.0]),
        ..Default::default()
    };
    let title = format!(
        "NeonSTLGen v{} — Генератор светильников для 3D-печати",
        env!("CARGO_PKG_VERSION")
    );
    eframe::run_native(
        &title,
        options,
        Box::new(|cc| Ok(Box::new(NeonApp::new(cc)))),
    )
}
