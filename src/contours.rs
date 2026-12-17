use crate::language::tr;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::FloatOverlay;
use i_overlay::mesh::outline::offset::OutlineOffset;
use i_overlay::mesh::style::{LineJoin, OutlineStyle};
use std::path::{Path, PathBuf};
use ttf_parser::{Face, OutlineBuilder};

pub type Pt = [f64; 2];
pub type Contour = Vec<Pt>;
pub type Shape = Vec<Contour>;
pub type Shapes = Vec<Shape>;

#[derive(Clone, Debug)]
pub struct FontEntry {
    pub name: String,
    pub path: PathBuf,
}

pub fn scan_windows_fonts() -> Vec<FontEntry> {
    let mut fonts = Vec::new();
    let mut seen_names = std::collections::HashSet::new();
    let font_dir = Path::new(r"C:\Windows\Fonts");
    if let Ok(entries) = std::fs::read_dir(font_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if ext != "ttf" && ext != "otf" {
                continue;
            }
            if let Ok(data) = std::fs::read(&path) {
                if let Ok(face) = Face::parse(&data, 0) {
                    let name = extract_font_name(&face).unwrap_or_else(|| {
                        path.file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Unknown")
                            .to_string()
                    });
                    if seen_names.insert(name.clone()) {
                        fonts.push(FontEntry { name, path });
                    }
                }
            }
        }
    }
    fonts.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    fonts
}

fn extract_font_name(face: &Face<'_>) -> Option<String> {
    // Prefer Full Name (id 4) or Family (id 1) in English/Unicode
    for name_id in [4, 1] {
        for record in face.names() {
            if record.name_id == name_id && record.is_unicode() {
                if let Some(s) = record.to_string() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    None
}

struct GlyphContourBuilder {
    contours: Vec<Contour>,
    current: Contour,
    cur_pt: Pt,
    scale: f64,
    offset_x: f64,
    offset_y: f64,
    tol: f64,
}

impl GlyphContourBuilder {
    fn map(&self, x: f32, y: f32) -> Pt {
        [x as f64 * self.scale + self.offset_x, y as f64 * self.scale + self.offset_y]
    }

    fn flush(&mut self) {
        if self.current.len() >= 3 {
            // Remove duplicate closing point if present
            if let (Some(first), Some(last)) = (self.current.first(), self.current.last()) {
                if (first[0] - last[0]).abs() < 1e-6 && (first[1] - last[1]).abs() < 1e-6 {
                    self.current.pop();
                }
            }
            if self.current.len() >= 3 {
                self.contours.push(std::mem::take(&mut self.current));
            }
        }
        self.current.clear();
    }
}

impl OutlineBuilder for GlyphContourBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.flush();
        let p = self.map(x, y);
        self.cur_pt = p;
        self.current.push(p);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.map(x, y);
        if (p[0] - self.cur_pt[0]).abs() > 1e-6 || (p[1] - self.cur_pt[1]).abs() > 1e-6 {
            self.current.push(p);
            self.cur_pt = p;
        }
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let p0 = self.cur_pt;
        let p1 = self.map(x1, y1);
        let p2 = self.map(x, y);
        flatten_quad(p0, p1, p2, self.tol, &mut self.current);
        self.cur_pt = p2;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let p0 = self.cur_pt;
        let p1 = self.map(x1, y1);
        let p2 = self.map(x2, y2);
        let p3 = self.map(x, y);
        flatten_cubic(p0, p1, p2, p3, self.tol, &mut self.current);
        self.cur_pt = p3;
    }

    fn close(&mut self) {
        self.flush();
    }
}

fn flatten_quad(p0: Pt, p1: Pt, p2: Pt, tol: f64, out: &mut Contour) {
    // Midpoint deviation estimate
    let mx = 0.5 * (p0[0] + p2[0]) - p1[0];
    let my = 0.5 * (p0[1] + p2[1]) - p1[1];
    let dist = (mx * mx + my * my).sqrt() * 0.5;
    let steps = ((dist / tol).sqrt().ceil() as usize).clamp(2, 32);
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let mt = 1.0 - t;
        let x = mt * mt * p0[0] + 2.0 * mt * t * p1[0] + t * t * p2[0];
        let y = mt * mt * p0[1] + 2.0 * mt * t * p1[1] + t * t * p2[1];
        out.push([x, y]);
    }
}

fn flatten_cubic(p0: Pt, p1: Pt, p2: Pt, p3: Pt, tol: f64, out: &mut Contour) {
    let d1 = point_line_dist(p1, p0, p3);
    let d2 = point_line_dist(p2, p0, p3);
    let dist = d1.max(d2);
    let steps = ((dist / tol).sqrt().ceil() as usize).clamp(2, 48);
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let mt = 1.0 - t;
        let x = mt * mt * mt * p0[0]
            + 3.0 * mt * mt * t * p1[0]
            + 3.0 * mt * t * t * p2[0]
            + t * t * t * p3[0];
        let y = mt * mt * mt * p0[1]
            + 3.0 * mt * mt * t * p1[1]
            + 3.0 * mt * t * t * p2[1]
            + t * t * t * p3[1];
        out.push([x, y]);
    }
}

fn point_line_dist(p: Pt, a: Pt, b: Pt) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-9 {
        return ((p[0] - a[0]).powi(2) + (p[1] - a[1]).powi(2)).sqrt();
    }
    ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / len
}

pub fn text_to_shapes(
    font_bytes: &[u8],
    text: &str,
    target_height_mm: f64,
    letter_spacing_mm: f64,
    connect_bar_mm: f64,
) -> Result<Shapes, String> {
    let face = Face::parse(font_bytes, 0).map_err(|e| localized_format!("Cannot read font: {e}", "Ошибка чтения шрифта: {e}"))?;
    let units_per_em = face.units_per_em() as f64;
    if units_per_em <= 0.0 {
        return Err(tr("Invalid font (units_per_em <= 0)", "Некорректный шрифт (units_per_em <= 0)").into());
    }
    // Initial scale: 1 em = 100 mm, then we normalize to exact target_height_mm
    let scale = 100.0 / units_per_em;
    let line_height = (face.ascender() - face.descender() + face.line_gap()) as f64 * scale * 1.15;

    let mut all_contours: Vec<Contour> = Vec::new();
    let mut cursor_y = 0.0;

    for line in text.lines() {
        let mut cursor_x = 0.0;
        for ch in line.chars() {
            if let Some(gid) = face.glyph_index(ch) {
                let mut builder = GlyphContourBuilder {
                    contours: Vec::new(),
                    current: Vec::new(),
                    cur_pt: [0.0, 0.0],
                    scale,
                    offset_x: cursor_x,
                    offset_y: cursor_y,
                    tol: 0.08,
                };
                face.outline_glyph(gid, &mut builder);
                builder.flush();
                all_contours.extend(builder.contours);

                let adv = face.glyph_hor_advance(gid).unwrap_or((units_per_em * 0.5) as u16) as f64 * scale;
                cursor_x += adv + letter_spacing_mm * (100.0 / target_height_mm.max(10.0));
            }
        }
        cursor_y -= line_height;
    }

    if all_contours.is_empty() {
        return Err(tr("No outlines found. Check the text and font.", "Нет контуров для генерации (проверьте текст и шрифт)").into());
    }

    let mut shapes = FloatOverlay::with_subj(&all_contours).overlay(OverlayRule::Union, FillRule::NonZero);
    shapes = normalize_and_scale(&shapes, target_height_mm)?;

    if connect_bar_mm > 0.1 {
        if let Some((min_p, max_p)) = bounding_box(&shapes) {
            let bar = vec![vec![
                [min_p[0], min_p[1]],
                [max_p[0], min_p[1]],
                [max_p[0], min_p[1] + connect_bar_mm],
                [min_p[0], min_p[1] + connect_bar_mm],
            ]];
            shapes = FloatOverlay::with_subj_and_clip(&shapes, &bar)
                .overlay(OverlayRule::Union, FillRule::NonZero);
        }
    }

    Ok(shapes)
}

pub fn svg_to_shapes(svg_bytes: &[u8], target_height_mm: f64) -> Result<Shapes, String> {
    let opt = usvg::Options::default();
    let tree = usvg::Tree::from_data(svg_bytes, &opt).map_err(|e| localized_format!("Cannot read SVG: {e}", "Ошибка чтения SVG: {e}"))?;

    let mut all_contours: Vec<Contour> = Vec::new();
    collect_usvg_group(tree.root(), &mut all_contours);

    if all_contours.is_empty() {
        return Err(tr("No vector paths found in the SVG. Convert text to paths first.", "В SVG не найдено векторных контуров (если там текст, переведите его в кривые)").into());
    }

    let shapes = FloatOverlay::with_subj(&all_contours).overlay(OverlayRule::Union, FillRule::EvenOdd);
    normalize_and_scale(&shapes, target_height_mm)
}

fn collect_usvg_group(group: &usvg::Group, out: &mut Vec<Contour>) {
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => collect_usvg_group(g, out),
            usvg::Node::Path(p) => {
                if !p.is_visible() {
                    continue;
                }
                let path_tf = p.abs_transform();
                let mut cur: Contour = Vec::new();
                let mut cur_pt: Pt = [0.0, 0.0];
                let tol = 0.2;

                let map_pt = |pt: usvg::tiny_skia_path::Point| -> Pt {
                    let mut p = pt;
                    path_tf.map_point(&mut p);
                    // Flip Y so +Y is up in 3D
                    [p.x as f64, -(p.y as f64)]
                };

                for seg in p.data().segments() {
                    use usvg::tiny_skia_path::PathSegment;
                    match seg {
                        PathSegment::MoveTo(pt) => {
                            if cur.len() >= 3 {
                                out.push(std::mem::take(&mut cur));
                            }
                            cur.clear();
                            let m = map_pt(pt);
                            cur_pt = m;
                            cur.push(m);
                        }
                        PathSegment::LineTo(pt) => {
                            let m = map_pt(pt);
                            if (m[0] - cur_pt[0]).abs() > 1e-6 || (m[1] - cur_pt[1]).abs() > 1e-6 {
                                cur.push(m);
                                cur_pt = m;
                            }
                        }
                        PathSegment::QuadTo(p1, p2) => {
                            let m1 = map_pt(p1);
                            let m2 = map_pt(p2);
                            flatten_quad(cur_pt, m1, m2, tol, &mut cur);
                            cur_pt = m2;
                        }
                        PathSegment::CubicTo(p1, p2, p3) => {
                            let m1 = map_pt(p1);
                            let m2 = map_pt(p2);
                            let m3 = map_pt(p3);
                            flatten_cubic(cur_pt, m1, m2, m3, tol, &mut cur);
                            cur_pt = m3;
                        }
                        PathSegment::Close => {
                            if cur.len() >= 3 {
                                out.push(std::mem::take(&mut cur));
                            }
                            cur.clear();
                        }
                    }
                }
                if cur.len() >= 3 {
                    out.push(cur);
                }
            }
            _ => {}
        }
    }
}

pub fn bounding_box(shapes: &Shapes) -> Option<(Pt, Pt)> {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut any = false;
    for shape in shapes {
        for contour in shape {
            for &[x, y] in contour {
                any = true;
                if x < min_x { min_x = x; }
                if y < min_y { min_y = y; }
                if x > max_x { max_x = x; }
                if y > max_y { max_y = y; }
            }
        }
    }
    if any { Some(([min_x, min_y], [max_x, max_y])) } else { None }
}

pub fn normalize_and_scale(shapes: &Shapes, target_height_mm: f64) -> Result<Shapes, String> {
    let (min_p, max_p) = bounding_box(shapes).ok_or(tr("Empty geometry", "Пустая геометрия"))?;
    let h = max_p[1] - min_p[1];
    if h <= 1e-6 {
        return Err(tr("Outline height is zero", "Нулевая высота контура").into());
    }
    let s = target_height_mm / h;
    let cx = 0.5 * (min_p[0] + max_p[0]);
    let cy = 0.5 * (min_p[1] + max_p[1]);

    let scaled = shapes
        .iter()
        .map(|shape| {
            shape
                .iter()
                .map(|c| {
                    c.iter()
                        .map(|&[x, y]| [(x - cx) * s, (y - cy) * s])
                        .collect()
                })
                .collect()
        })
        .collect();
    Ok(scaled)
}

pub fn offset_shapes(shapes: &Shapes, delta: f64) -> Shapes {
    if delta.abs() < 1e-6 {
        return shapes.clone();
    }
    let style = OutlineStyle::new(delta).line_join(LineJoin::Miter(2.0));
    let mut out = shapes.outline(&style);
    // Remove micro-segments (< 0.005 mm) so boolean rim and walls share identical vertices
    for shape in &mut out {
        for contour in shape.iter_mut() {
            let mut cleaned: Vec<Pt> = Vec::with_capacity(contour.len());
            for &p in contour.iter() {
                if let Some(&prev) = cleaned.last() {
                    if (p[0] - prev[0]).hypot(p[1] - prev[1]) < 0.005 {
                        continue;
                    }
                }
                cleaned.push(p);
            }
            if cleaned.len() >= 2 {
                let first = cleaned[0];
                let last = *cleaned.last().unwrap();
                if (first[0] - last[0]).hypot(first[1] - last[1]) < 0.005 {
                    cleaned.pop();
                }
            }
            *contour = cleaned;
        }
        shape.retain(|c| c.len() >= 3);
    }
    out.retain(|s| !s.is_empty());
    clean_collinear(out)
}

pub fn font_preview_contours(path: &Path) -> Vec<Vec<[f32; 2]>> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let Ok(face) = Face::parse(&bytes, 0) else {
        return Vec::new();
    };
    let upem = face.units_per_em() as f64;
    if upem <= 0.0 {
        return Vec::new();
    }
    let scale = 1.0 / upem;
    let sample = if face.glyph_index('А').is_some() { "Abc АБВ" } else { "Abc 123" };
    let mut contours = Vec::new();
    let mut cursor_x = 0.0;
    for ch in sample.chars() {
        if let Some(gid) = face.glyph_index(ch) {
            let mut builder = GlyphContourBuilder {
                contours: Vec::new(),
                current: Vec::new(),
                cur_pt: [0.0, 0.0],
                scale,
                offset_x: cursor_x,
                offset_y: 0.0,
                tol: 0.02,
            };
            face.outline_glyph(gid, &mut builder);
            builder.flush();
            contours.extend(builder.contours);
            let adv = face.glyph_hor_advance(gid).unwrap_or((upem * 0.5) as u16) as f64 * scale;
            cursor_x += adv;
        }
    }
    if contours.is_empty() {
        return Vec::new();
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for c in &contours {
        for &[x, y] in c {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }
    let w = (max_x - min_x).max(1e-4);
    let h = (max_y - min_y).max(1e-4);
    contours
        .into_iter()
        .map(|c| {
            c.into_iter()
                .map(|[x, y]| [((x - min_x) / w) as f32, (1.0 - (y - min_y) / h) as f32])
                .collect()
        })
        .collect()
}

pub fn subtract_shapes(subj: &Shapes, clip: &Shapes) -> Shapes {
    FloatOverlay::with_subj_and_clip(subj, clip)
        .overlay(OverlayRule::Difference, FillRule::NonZero)
}

pub fn union_shapes(subj: &Shapes, clip: &Shapes) -> Shapes {
    let mut all = subj.clone();
    all.extend(clip.iter().cloned());
    FloatOverlay::with_subj(&all)
        .overlay(OverlayRule::Union, FillRule::NonZero)
}

pub fn intersect_shapes(subj: &Shapes, clip: &Shapes) -> Shapes {
    FloatOverlay::with_subj_and_clip(subj, clip)
        .overlay(OverlayRule::Intersect, FillRule::NonZero)
}

pub fn clean_collinear(mut shapes: Shapes) -> Shapes {
    for shape in &mut shapes {
        for contour in shape.iter_mut() {
            let mut changed = true;
            while changed && contour.len() >= 3 {
                changed = false;
                let n = contour.len();
                let mut next_c = Vec::with_capacity(n);
                for i in 0..n {
                    let prev = contour[(i + n - 1) % n];
                    let curr = contour[i];
                    let next = contour[(i + 1) % n];
                    let dx1 = curr[0] - prev[0];
                    let dy1 = curr[1] - prev[1];
                    let dx2 = next[0] - curr[0];
                    let dy2 = next[1] - curr[1];
                    let l1 = dx1.hypot(dy1);
                    let l2 = dx2.hypot(dy2);
                    if l1 < 0.02 || l2 < 0.02 {
                        changed = true;
                        continue;
                    }
                    let sin_ang = (dx1 * dy2 - dy1 * dx2).abs() / (l1 * l2);
                    if sin_ang < 1e-3 && (dx1 * dx2 + dy1 * dy2) > 0.0 {
                        changed = true;
                        continue;
                    }
                    next_c.push(curr);
                }
                *contour = next_c;
            }
        }
        shape.retain(|c| c.len() >= 3);
    }
    shapes.retain(|s| !s.is_empty());
    shapes
}

pub fn translate_to_origin(shapes: &Shapes) -> Shapes {
    let Some((min_p, max_p)) = bounding_box(shapes) else {
        return shapes.clone();
    };
    let cx = 0.5 * (min_p[0] + max_p[0]);
    let cy = 0.5 * (min_p[1] + max_p[1]);
    shapes
        .iter()
        .map(|s| s.iter().map(|c| c.iter().map(|&[x, y]| [x - cx, y - cy]).collect()).collect())
        .collect()
}

/// Split `base_shapes` (without connecting bar) into bed-sized sections with a bottom connecting bar
/// and male/female dovetail joints at each split boundary.
pub fn split_shapes_with_dovetail(
    base_shapes: &Shapes,
    max_width_mm: f64,
    bar_height_mm: f64,
    clearance_mm: f64,
) -> Vec<Shapes> {
    let Some((overall_min, overall_max)) = bounding_box(base_shapes) else {
        return Vec::new();
    };
    let bar_h = bar_height_mm.max(14.0);
    let total_w = overall_max[0] - overall_min[0];
    let safe_max = (max_width_mm - 14.0).max(30.0);

    if total_w <= max_width_mm {
        let bar = vec![vec![vec![
            [overall_min[0], overall_min[1] - 0.5],
            [overall_max[0], overall_min[1] - 0.5],
            [overall_max[0], overall_min[1] + bar_h - 0.5],
            [overall_min[0], overall_min[1] + bar_h - 0.5],
        ]]];
        return vec![translate_to_origin(&union_shapes(base_shapes, &bar))];
    }

    // Collect X-intervals of individual shapes
    let mut intervals: Vec<(f64, f64)> = base_shapes
        .iter()
        .filter_map(|s| {
            let mut min_x = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            for c in s {
                for &[x, _] in c {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                }
            }
            if min_x.is_finite() { Some((min_x, max_x)) } else { None }
        })
        .collect();
    intervals.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());

    let mut cut_xs: Vec<f64> = Vec::new();
    let mut grp_min = intervals[0].0;
    let mut grp_max = intervals[0].1;

    for &(sx0, sx1) in intervals.iter().skip(1) {
        let new_max = grp_max.max(sx1);
        if new_max - grp_min > safe_max {
            // Cut in the gap between grp_max and sx0 (or at grp_max if overlapping)
            let cut = if sx0 > grp_max { 0.5 * (grp_max + sx0) } else { grp_max };
            cut_xs.push(cut);
            grp_min = cut;
            grp_max = sx1;
        } else {
            grp_max = new_max;
        }
    }

    // Build section X-ranges
    let mut bounds = Vec::with_capacity(cut_xs.len() + 2);
    bounds.push(overall_min[0] - 1.0);
    bounds.extend(cut_xs.iter().copied());
    bounds.push(overall_max[0] + 1.0);

    let dovetail_depth = (bar_h * 0.42).clamp(4.0, 6.0);
    let neck_h = (bar_h * 0.16).clamp(1.8, 2.5);
    let head_h = (bar_h * 0.26).clamp(2.8, 3.8);
    let bar_y0 = overall_min[1] - 0.5;
    let bar_y1 = bar_y0 + bar_h;
    let cy = 0.5 * (bar_y0 + bar_y1);
    let y_lo = overall_min[1] - 2.0;
    let y_hi = overall_max[1] + 2.0;

    let mut sections = Vec::new();
    let n_sec = bounds.len() - 1;
    for k in 0..n_sec {
        let xl = bounds[k];
        let xr = bounds[k + 1];
        let strip = vec![vec![vec![[xl, y_lo], [xr, y_lo], [xr, y_hi], [xl, y_hi]]]];
        let mut sec = intersect_shapes(base_shapes, &strip);

        let bar_xl = if k == 0 { overall_min[0] } else { xl };
        let bar_xr = if k + 1 == n_sec { overall_max[0] } else { xr };
        let bar = vec![vec![vec![
            [bar_xl, bar_y0],
            [bar_xr, bar_y0],
            [bar_xr, bar_y1],
            [bar_xl, bar_y1],
        ]]];
        sec = union_shapes(&sec, &bar);

        // Male dovetail on right edge
        if k + 1 < n_sec {
            let male = vec![vec![vec![
                [bar_xr - 0.5, cy - neck_h],
                [bar_xr + dovetail_depth, cy - head_h],
                [bar_xr + dovetail_depth, cy + head_h],
                [bar_xr - 0.5, cy + neck_h],
            ]]];
            sec = union_shapes(&sec, &male);
        }

        // Female dovetail pocket on left edge
        if k > 0 {
            let c = clearance_mm.max(0.1);
            let female = vec![vec![vec![
                [bar_xl - 0.5, cy - (neck_h + c)],
                [bar_xl + dovetail_depth + c, cy - (head_h + c)],
                [bar_xl + dovetail_depth + c, cy + (head_h + c)],
                [bar_xl - 0.5, cy + (neck_h + c)],
            ]]];
            sec = subtract_shapes(&sec, &female);
        }

        if !sec.is_empty() {
            sections.push(clean_collinear(translate_to_origin(&sec)));
        }
    }

    sections
}
