use crate::language::tr;
use crate::contours::{offset_shapes, subtract_shapes, Pt, Shape, Shapes};
use glam::DVec3;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BuildMode {
    ThreePartLightbox,
    TwoPartBox,
    SolidExtrude,
}

#[derive(Clone, Debug)]
pub struct BuildParams {
    pub mode: BuildMode,
    pub total_depth_mm: f64,
    pub back_thickness_mm: f64,
    pub outer_wall_mm: f64,
    pub liner_wall_mm: f64,
    pub liner_floor_mm: f64,
    pub lid_thickness_mm: f64,
    pub clearance_mm: f64,
    pub shelf_width_mm: f64,
    pub wire_hole_dia_mm: f64,
}

impl Default for BuildParams {
    fn default() -> Self {
        Self {
            mode: BuildMode::ThreePartLightbox,
            total_depth_mm: 28.0,
            back_thickness_mm: 2.0,
            outer_wall_mm: 2.0,
            liner_wall_mm: 1.0,
            liner_floor_mm: 1.0,
            lid_thickness_mm: 1.0,
            clearance_mm: 0.25,
            shelf_width_mm: 1.2,
            wire_hole_dia_mm: 5.0,
        }
    }
}

pub type Tri = [DVec3; 3];

pub struct GeneratedPart {
    pub suffix: &'static str,
    pub label: &'static str,
    pub tris: Vec<Tri>,
}

fn triangulate_shape(shape: &Shape) -> Result<Vec<[Pt; 3]>, String> {
    if shape.is_empty() || shape[0].len() < 3 {
        return Ok(Vec::new());
    }
    let mut coords = Vec::new();
    let mut holes = Vec::new();
    let mut pts_flat = Vec::new();

    for (idx, contour) in shape.iter().enumerate() {
        if contour.len() < 3 {
            continue;
        }
        if idx > 0 {
            holes.push(pts_flat.len());
        }
        for &p in contour {
            coords.push(p[0]);
            coords.push(p[1]);
            pts_flat.push(p);
        }
    }

    if pts_flat.len() < 3 {
        return Ok(Vec::new());
    }

    let indices = earcutr::earcut(&coords, &holes, 2)
        .map_err(|e| localized_format!("Triangulation failed: {e:?}", "Ошибка триангуляции: {e:?}"))?;

    let mut tris = Vec::with_capacity(indices.len() / 3);
    for chunk in indices.chunks_exact(3) {
        let a = pts_flat[chunk[0]];
        let b = pts_flat[chunk[1]];
        let c = pts_flat[chunk[2]];
        // Ensure CCW in XY without dropping any earcutr triangle (preserves watertightness)
        let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if cross >= 0.0 {
            tris.push([a, b, c]);
        } else {
            tris.push([a, c, b]);
        }
    }

    // If earcutr's eliminate_holes/filter_points skipped collinear vertices on a boundary edge,
    // split the corresponding cap triangle so cap edges match wall edges 1:1.
    if shape.len() > 1 {
        let mut wall_edges = std::collections::HashSet::new();
        for contour in shape {
            let n = contour.len();
            for i in 0..n {
                let p0 = contour[i];
                let p1 = contour[(i + 1) % n];
                wall_edges.insert((
                    (p0[0] * 1000.0).round() as i64,
                    (p0[1] * 1000.0).round() as i64,
                    (p1[0] * 1000.0).round() as i64,
                    (p1[1] * 1000.0).round() as i64,
                ));
            }
        }
        let mut changed = true;
        while changed {
            changed = false;
            let mut half_edges: HashMap<(i64, i64, i64, i64), usize> = HashMap::new();
            for [a, b, c] in &tris {
                for (p0, p1) in [(a, b), (b, c), (c, a)] {
                    *half_edges
                        .entry((
                            (p0[0] * 1000.0).round() as i64,
                            (p0[1] * 1000.0).round() as i64,
                            (p1[0] * 1000.0).round() as i64,
                            (p1[1] * 1000.0).round() as i64,
                        ))
                        .or_insert(0) += 1;
                }
            }
            'tri_loop: for ti in 0..tris.len() {
                let tri = tris[ti];
                for (ei, (p0, p1, opp)) in [
                    (0, (tri[0], tri[1], tri[2])),
                    (1, (tri[1], tri[2], tri[0])),
                    (2, (tri[2], tri[0], tri[1])),
                ] {
                    let k = (
                        (p0[0] * 1000.0).round() as i64,
                        (p0[1] * 1000.0).round() as i64,
                        (p1[0] * 1000.0).round() as i64,
                        (p1[1] * 1000.0).round() as i64,
                    );
                    let rev = (k.2, k.3, k.0, k.1);
                    if half_edges.get(&rev).copied().unwrap_or(0) == 0 && !wall_edges.contains(&k) {
                        // Find a vertex in pts_flat strictly on segment p0 -> p1
                        let dx = p1[0] - p0[0];
                        let dy = p1[1] - p0[1];
                        let len2 = dx * dx + dy * dy;
                        if len2 > 1e-8 {
                            for &m in &pts_flat {
                                let t = ((m[0] - p0[0]) * dx + (m[1] - p0[1]) * dy) / len2;
                                if t > 1e-4 && t < 1.0 - 1e-4 {
                                    let cross = (m[0] - p0[0]) * dy - (m[1] - p0[1]) * dx;
                                    if cross.abs() / len2.sqrt() < 1e-3 {
                                        let _ = ei;
                                        tris[ti] = [p0, m, opp];
                                        tris.push([m, p1, opp]);
                                        changed = true;
                                        break 'tri_loop;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(tris)
}

fn add_cap(tris: &mut Vec<Tri>, shapes: &Shapes, z: f64, up: bool) -> Result<(), String> {
    for shape in shapes {
        for [a, b, c] in triangulate_shape(shape)? {
            let va = DVec3::new(a[0], a[1], z);
            let vb = DVec3::new(b[0], b[1], z);
            let vc = DVec3::new(c[0], c[1], z);
            if up {
                tris.push([va, vb, vc]);
            } else {
                tris.push([va, vc, vb]);
            }
        }
    }
    Ok(())
}

fn add_walls(tris: &mut Vec<Tri>, shapes: &Shapes, z0: f64, z1: f64, outward: bool) {
    for shape in shapes {
        for contour in shape {
            let n = contour.len();
            if n < 3 {
                continue;
            }
            for i in 0..n {
                let p0 = contour[i];
                let p1 = contour[(i + 1) % n];
                let a0 = DVec3::new(p0[0], p0[1], z0);
                let b0 = DVec3::new(p1[0], p1[1], z0);
                let a1 = DVec3::new(p0[0], p0[1], z1);
                let b1 = DVec3::new(p1[0], p1[1], z1);
                if outward {
                    tris.push([a0, b0, b1]);
                    tris.push([a0, b1, a1]);
                } else {
                    tris.push([a0, a1, b1]);
                    tris.push([a0, b1, b0]);
                }
            }
        }
    }
}

fn extrude_prism(shapes: &Shapes, z0: f64, z1: f64) -> Result<Vec<Tri>, String> {
    let mut tris = Vec::new();
    add_cap(&mut tris, shapes, z0, false)?;
    add_cap(&mut tris, shapes, z1, true)?;
    add_walls(&mut tris, shapes, z0, z1, true);
    Ok(tris)
}

fn point_in_shape(pt: Pt, shape: &Shape) -> bool {
    let mut inside = false;
    for contour in shape {
        let n = contour.len();
        for i in 0..n {
            let a = contour[i];
            let b = contour[(i + 1) % n];
            if (a[1] > pt[1]) != (b[1] > pt[1]) {
                let x_int = a[0] + (pt[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
                if pt[0] < x_int {
                    inside = !inside;
                }
            }
        }
    }
    inside
}

fn inject_hole(shapes: &Shapes, hole_ccw: &[Pt]) -> Shapes {
    if hole_ccw.len() < 3 {
        return shapes.clone();
    }
    let cx = hole_ccw.iter().map(|p| p[0]).sum::<f64>() / hole_ccw.len() as f64;
    let cy = hole_ccw.iter().map(|p| p[1]).sum::<f64>() / hole_ccw.len() as f64;
    let mut out = shapes.clone();
    let mut hole_cw = hole_ccw.to_vec();
    hole_cw.reverse();
    for shape in &mut out {
        if point_in_shape([cx, cy], shape) {
            shape.push(hole_cw);
            break;
        }
    }
    out
}

fn build_hollow_tray(
    outer: &Shapes,
    inner: &Shapes,
    z_bot: f64,
    z_floor: f64,
    z_top: f64,
    hole_clip: Option<&Shapes>,
) -> Result<Vec<Tri>, String> {
    if inner.is_empty() {
        return extrude_prism(outer, z_bot, z_top);
    }

    let mut tris = Vec::new();
    let rim = subtract_shapes(outer, inner);

    if let Some(hole) = hole_clip {
        let hole_ccw = &hole[0][0];
        let outer_holed = inject_hole(outer, hole_ccw);
        let inner_holed = inject_hole(inner, hole_ccw);
        add_cap(&mut tris, &outer_holed, z_bot, false)?;
        add_cap(&mut tris, &inner_holed, z_floor, true)?;
        add_walls(&mut tris, hole, z_bot, z_floor, false);
    } else {
        add_cap(&mut tris, outer, z_bot, false)?;
        add_cap(&mut tris, inner, z_floor, true)?;
    }

    add_cap(&mut tris, &rim, z_top, true)?;
    add_walls(&mut tris, outer, z_bot, z_top, true);
    add_walls(&mut tris, inner, z_floor, z_top, false);
    Ok(tris)
}

fn make_circle_shape(center: Pt, radius: f64, segments: usize) -> Shapes {
    let mut c = Vec::with_capacity(segments);
    for i in 0..segments {
        let ang = 2.0 * std::f64::consts::PI * (i as f64) / (segments as f64);
        c.push([center[0] + radius * ang.cos(), center[1] + radius * ang.sin()]);
    }
    vec![vec![c]]
}

fn wire_hole(inner: &Shapes, diameter: f64) -> Option<Shapes> {
    if diameter <= 0.5 || inner.is_empty() {
        return None;
    }
    // A valid center must leave the entire bore inside the cavity.
    let radius = diameter * 0.5;
    let centers = offset_shapes(inner, -radius - 0.05);
    centers.iter().find_map(interior_point).map(|p| make_circle_shape(p, radius, 24))
}

fn interior_point(shape: &Shape) -> Option<Pt> {
    // Pick a point on a horizontal scanline at 35% height

    let outer = shape.first()?;
    if outer.len() < 3 {
        return None;
    }
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &[_, y] in outer {
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let y = min_y + 0.35 * (max_y - min_y);
    let mut xs = Vec::new();
    for contour in shape {
        let n = contour.len();
        for i in 0..n {
            let a = contour[i];
            let b = contour[(i + 1) % n];
            if (a[1] <= y && b[1] > y) || (b[1] <= y && a[1] > y) {
                let t = (y - a[1]) / (b[1] - a[1]);
                xs.push(a[0] + t * (b[0] - a[0]));
            }
        }
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut best_len = 0.0;
    let mut best_x = None;
    for pair in xs.chunks_exact(2) {
        let len = pair[1] - pair[0];
        if len > best_len {
            best_len = len;
            best_x = Some(0.5 * (pair[0] + pair[1]));
        }
    }
    best_x.map(|x| [x, y])
}

pub struct Generation {
    pub parts: Vec<GeneratedPart>,
    pub hole_omitted: bool,
}

pub fn generate_parts(base_shapes: &Shapes, params: &BuildParams) -> Result<Generation, String> {
    if base_shapes.is_empty() {
        return Err(tr("No geometry to generate", "Нет геометрии для генерации").into());
    }

    match params.mode {
        BuildMode::SolidExtrude => {
            let tris = extrude_prism(base_shapes, 0.0, params.total_depth_mm)?;
            Ok(Generation { hole_omitted: false, parts: vec![GeneratedPart {
                suffix: "solid",
                label: tr("Solid model", "Объёмная модель"),
                tris,
            }] })
        }
        BuildMode::ThreePartLightbox => {
            let body_inner = offset_shapes(base_shapes, -params.outer_wall_mm);
            let liner_outer = offset_shapes(base_shapes, -(params.outer_wall_mm + params.clearance_mm));
            let liner_inner = offset_shapes(
                base_shapes,
                -(params.outer_wall_mm + params.clearance_mm + params.liner_wall_mm),
            );
            let lid_shape = liner_outer.clone();

            let hole_clip = wire_hole(&liner_inner, params.wire_hole_dia_mm);

            let body_tris = build_hollow_tray(
                base_shapes,
                &body_inner,
                0.0,
                params.back_thickness_mm,
                params.total_depth_mm,
                hole_clip.as_ref(),
            )?;

            let liner_height = (params.total_depth_mm - params.back_thickness_mm - params.lid_thickness_mm)
                .max(params.liner_floor_mm + 1.0);
            let liner_tris = if !liner_outer.is_empty() {
                build_hollow_tray(
                    &liner_outer,
                    &liner_inner,
                    0.0,
                    params.liner_floor_mm,
                    liner_height,
                    hole_clip.as_ref(),
                )?
            } else {
                Vec::new()
            };

            let lid_tris = if !lid_shape.is_empty() {
                extrude_prism(&lid_shape, 0.0, params.lid_thickness_mm)?
            } else {
                Vec::new()
            };

            let mut parts = vec![GeneratedPart {
                suffix: "body_black",
                label: tr("Shell (black)", "Корпус (чёрный)"),
                tris: body_tris,
            }];
            if !liner_tris.is_empty() {
                parts.push(GeneratedPart {
                    suffix: "liner_white",
                    label: tr("Reflector insert (white)", "Стакан-отражатель (белый)"),
                    tris: liner_tris,
                });
            }
            if !lid_tris.is_empty() {
                parts.push(GeneratedPart {
                    suffix: "lid_diffuser",
                    label: tr("Diffuser lid", "Крышка-рассеиватель"),
                    tris: lid_tris,
                });
            }
            Ok(Generation {
                parts,
                hole_omitted: params.wire_hole_dia_mm > 0.5 && hole_clip.is_none(),
            })
        }
        BuildMode::TwoPartBox => {
            // Simple 2-part box: body with built-in shelf + lid
            // We build outer -> lid_cut (for top) and outer -> inner (below shelf)
            // To avoid T-junctions cleanly, we stack z_bot..z_floor (solid), z_floor..z_shelf (inner), z_shelf..z_top (lid_cut)
            // using exact boundary-matched rings? Even simpler: extrude base_shapes - inner?
            // Wait: outer_wall_mm at top, shelf_width_mm below!
            let lid_cut = offset_shapes(base_shapes, -params.outer_wall_mm);
            let inner = offset_shapes(base_shapes, -(params.outer_wall_mm + params.shelf_width_mm));
            let lid_shape = offset_shapes(base_shapes, -(params.outer_wall_mm + params.clearance_mm));

            let hole_clip = wire_hole(&inner, params.wire_hole_dia_mm);

            let z_shelf = (params.total_depth_mm - params.lid_thickness_mm).max(params.back_thickness_mm + 1.0);
            let mut body_tris = Vec::new();

            if inner.is_empty() || lid_cut.is_empty() {
                body_tris = extrude_prism(base_shapes, 0.0, params.total_depth_mm)?;
            } else {
                if let Some(ref hole) = hole_clip {
                    let outer_h = subtract_shapes(base_shapes, hole);
                    let inner_h = subtract_shapes(&inner, hole);
                    add_cap(&mut body_tris, &outer_h, 0.0, false)?;
                    add_cap(&mut body_tris, &inner_h, params.back_thickness_mm, true)?;
                    add_walls(&mut body_tris, hole, 0.0, params.back_thickness_mm, false);
                } else {
                    add_cap(&mut body_tris, base_shapes, 0.0, false)?;
                    add_cap(&mut body_tris, &inner, params.back_thickness_mm, true)?;
                }
                let shelf_ring = subtract_shapes(&lid_cut, &inner);
                let top_rim = subtract_shapes(base_shapes, &lid_cut);
                add_cap(&mut body_tris, &shelf_ring, z_shelf, true)?;
                add_cap(&mut body_tris, &top_rim, params.total_depth_mm, true)?;
                add_walls(&mut body_tris, base_shapes, 0.0, params.total_depth_mm, true);
                add_walls(&mut body_tris, &inner, params.back_thickness_mm, z_shelf, false);
                add_walls(&mut body_tris, &lid_cut, z_shelf, params.total_depth_mm, false);
            }

            let mut parts = vec![GeneratedPart {
                suffix: "body",
                label: tr("Shell with ledge", "Корпус с полкой"),
                tris: body_tris,
            }];
            if !lid_shape.is_empty() {
                parts.push(GeneratedPart {
                    suffix: "lid",
                    label: tr("Diffuser lid", "Крышка-рассеиватель"),
                    tris: extrude_prism(&lid_shape, 0.0, params.lid_thickness_mm)?,
                });
            }
            Ok(Generation {
                parts,
                hole_omitted: params.wire_hole_dia_mm > 0.5 && hole_clip.is_none(),
            })
        }
    }
}

pub fn write_stl(path: &Path, tris: &[Tri]) -> Result<(), String> {
    let mut f = std::fs::File::create(path).map_err(|e| localized_format!("Could not create file {}: {e}", "Не удалось создать файл {}: {e}", path.display()))?;
    let mut header = [0u8; 80];
    let title = b"Generated by NeonSTLGen";
    header[..title.len()].copy_from_slice(title);
    f.write_all(&header).map_err(|e| e.to_string())?;
    f.write_all(&(tris.len() as u32).to_le_bytes()).map_err(|e| e.to_string())?;

    for [a, b, c] in tris {
        let n = (*b - *a).cross(*c - *a).normalize_or_zero();
        for v in [n, *a, *b, *c] {
            f.write_all(&(v.x as f32).to_le_bytes()).map_err(|e| e.to_string())?;
            f.write_all(&(v.y as f32).to_le_bytes()).map_err(|e| e.to_string())?;
            f.write_all(&(v.z as f32).to_le_bytes()).map_err(|e| e.to_string())?;
        }
        f.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn verify_watertight(tris: &[Tri]) -> usize {
    let q = |v: DVec3| -> (i64, i64, i64) {
        ((v.x * 1000.0).round() as i64, (v.y * 1000.0).round() as i64, (v.z * 1000.0).round() as i64)
    };
    let mut edges: HashMap<((i64, i64, i64), (i64, i64, i64)), usize> = HashMap::new();
    for [a, b, c] in tris {
        let va = q(*a);
        let vb = q(*b);
        let vc = q(*c);
        *edges.entry((va, vb)).or_insert(0) += 1;
        *edges.entry((vb, vc)).or_insert(0) += 1;
        *edges.entry((vc, va)).or_insert(0) += 1;
    }
    edges
        .iter()
        .filter(|(&(u, v), &cnt)| edges.get(&(v, u)).copied().unwrap_or(0) != cnt)
        .count()
}

// Work in units of the serialized vertex precision (0.0001 mm).
const UNITS: f64 = 10_000.0;
pub const GAP_MM: f64 = 12.0;
const GAP: f64 = GAP_MM * UNITS;

fn layout_3mf(parts: &[GeneratedPart], bed_x: f64, bed_y: f64) -> Result<Vec<[f64; 2]>, String> {
    let bed = [(bed_x * UNITS).floor(), (bed_y * UNITS).floor()];
    let mut bounds = Vec::new();
    for part in parts {
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for v in part.tris.iter().flatten() {
            for axis in 0..2 {
                let coord = (v[axis] * UNITS).round_ties_even();
                min[axis] = min[axis].min(coord);
                max[axis] = max[axis].max(coord);
            }
        }
        let size = [max[0] - min[0], max[1] - min[1]];
        if size.iter().any(|&d| !d.is_finite() || d <= 0.0) {
            return Err(localized_format!("Invalid dimensions for part {}", "Некорректные габариты детали {}", part.label));
        }
        bounds.push((min, size));
    }

    // With at most three parts, cyclic orderings cover every choice of pair.
    // Swap the packing axes to try columns without rotating the meshes.
    let n = parts.len();
    for a in 0..2 {
        let b = 1 - a;
        for start in 0..n {
            let order: Vec<_> = (0..n).map(|i| (start + i) % n).collect();
            for columns in (1..=n).rev() {
                let mut offsets = vec![[0.0; 2]; n];
                let mut y = 0.0;
                let mut fits = true;
                for row in order.chunks(columns) {
                    let width = row.iter().map(|&i| bounds[i].1[a]).sum::<f64>()
                        + GAP * (row.len() - 1) as f64;
                    let height = row.iter().map(|&i| bounds[i].1[b]).fold(0.0, f64::max);
                    if width > bed[a] || y + height > bed[b] {
                        fits = false;
                        break;
                    }
                    let mut x = ((bed[a] - width) / 2.0).floor();
                    for &i in row {
                        let (min, size) = bounds[i];
                        offsets[i][a] = x - min[a];
                        offsets[i][b] = y + ((height - size[b]) / 2.0).floor() - min[b];
                        x += size[a] + GAP;
                    }
                    y += height + GAP;
                }
                if fits {
                    let margin = ((bed[b] - (y - GAP)) / 2.0).floor();
                    for offset in &mut offsets {
                        offset[b] += margin;
                        offset[a] /= UNITS;
                        offset[b] /= UNITS;
                    }
                    return Ok(offsets);
                }
            }
        }
    }
    Err(localized_format!("The 3MF set does not fit the {bed_x} × {bed_y} mm bed with 12 mm gaps. Reduce the outline height or export separate STLs.", "Комплект 3MF не помещается на стол {bed_x} × {bed_y} мм с интервалом 12 мм. Уменьшите высоту контура или экспортируйте детали отдельно в STL."))
}

pub fn write_3mf(path: &Path, parts: &[GeneratedPart], bed_x: f64, bed_y: f64) -> Result<(), String> {
    let offsets = layout_3mf(parts, bed_x, bed_y)?;
    for part in parts {
        if verify_watertight(&part.tris) != 0 {
            return Err(localized_format!(
                "Open mesh in {}. Adjust the wall thickness or outline height.",
                "Незамкнутая сетка детали {}. Измените толщину стенок или высоту контура.",
                part.label
            ));
        }
    }
    let file = std::fs::File::create(path).map_err(|e| localized_format!("Could not create {}: {e}", "Не удалось создать {}: {e}", path.display()))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    // 1. [Content_Types].xml
    zip.start_file("[Content_Types].xml", opts).map_err(|e| e.to_string())?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/>
  <Default Extension="config" ContentType="text/plain"/>
</Types>
"#,
    )
    .map_err(|e| e.to_string())?;

    // 2. _rels/.rels
    zip.start_file("_rels/.rels", opts).map_err(|e| e.to_string())?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
</Relationships>
"#,
    )
    .map_err(|e| e.to_string())?;

    // 3. 3D/3dmodel.model
    let mut model_xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
  <resources>
"#,
    );

    for (idx, part) in parts.iter().enumerate() {
        let obj_id = idx + 1;
        let mut vert_map: HashMap<(i64, i64, i64), usize> = HashMap::new();
        let mut verts: Vec<DVec3> = Vec::new();
        let mut tri_indices: Vec<[usize; 3]> = Vec::with_capacity(part.tris.len());

        for [a, b, c] in &part.tris {
            let mut idxs = [0usize; 3];
            for (k, &v) in [a, b, c].iter().enumerate() {
                let key = (
                    (v.x * 1000.0).round() as i64,
                    (v.y * 1000.0).round() as i64,
                    (v.z * 1000.0).round() as i64,
                );
                let vi = *vert_map.entry(key).or_insert_with(|| {
                    let i = verts.len();
                    verts.push(*v);
                    i
                });
                idxs[k] = vi;
            }
            tri_indices.push(idxs);
        }

        model_xml.push_str(&format!("    <object id=\"{obj_id}\" type=\"model\" name=\"{}\">\n      <mesh>\n        <vertices>\n", part.suffix));
        for v in &verts {
            model_xml.push_str(&format!("          <vertex x=\"{:.4}\" y=\"{:.4}\" z=\"{:.4}\"/>\n", v.x, v.y, v.z));
        }
        model_xml.push_str("        </vertices>\n        <triangles>\n");
        for [i0, i1, i2] in &tri_indices {
            model_xml.push_str(&format!("          <triangle v1=\"{i0}\" v2=\"{i1}\" v3=\"{i2}\"/>\n"));
        }
        model_xml.push_str("        </triangles>\n      </mesh>\n    </object>\n");
    }

    model_xml.push_str("  </resources>\n  <build>\n");
    for (idx, [cx, cy]) in offsets.iter().enumerate() {
        let obj_id = idx + 1;
        model_xml.push_str(&format!(
            "    <item objectid=\"{obj_id}\" transform=\"1 0 0 0 1 0 0 0 1 {cx:.4} {cy:.4} 0\"/>\n"
        ));
    }
    model_xml.push_str("  </build>\n</model>\n");

    zip.start_file("3D/3dmodel.model", opts).map_err(|e| e.to_string())?;
    zip.write_all(model_xml.as_bytes()).map_err(|e| e.to_string())?;

    // 4. Metadata/model_settings.config (OrcaSlicer / Anycubic Slicer Next per-object settings)
    let mut cfg = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n");
    for (idx, part) in parts.iter().enumerate() {
        let obj_id = idx + 1;
        let is_lid = part.suffix.contains("lid");
        cfg.push_str(&format!("  <object id=\"{obj_id}\">\n"));
        cfg.push_str(&format!("    <metadata key=\"name\" value=\"{} ({})\"/>\n", part.suffix, part.label));
        cfg.push_str("    <metadata key=\"enable_support\" value=\"0\"/>\n");
        if is_lid {
            cfg.push_str("    <metadata key=\"wall_loops\" value=\"2\"/>\n");
            cfg.push_str("    <metadata key=\"top_shell_layers\" value=\"5\"/>\n");
            cfg.push_str("    <metadata key=\"bottom_shell_layers\" value=\"5\"/>\n");
            cfg.push_str("    <metadata key=\"sparse_infill_density\" value=\"100%\"/>\n");
        } else {
            cfg.push_str("    <metadata key=\"wall_loops\" value=\"3\"/>\n");
            cfg.push_str("    <metadata key=\"sparse_infill_density\" value=\"15%\"/>\n");
            cfg.push_str("    <metadata key=\"sparse_infill_pattern\" value=\"gyroid\"/>\n");
        }
        cfg.push_str("  </object>\n");
    }
    cfg.push_str("</config>\n");

    zip.start_file("Metadata/model_settings.config", opts).map_err(|e| e.to_string())?;
    zip.write_all(cfg.as_bytes()).map_err(|e| e.to_string())?;

    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contours::text_to_shapes;

    #[test]
    fn layout_fits_exact_grid_and_single_part() {
        let parts: Vec<_> = (0..3).map(|_| GeneratedPart {
            suffix: "square", label: "square",
            tris: vec![[DVec3::ZERO, DVec3::X * 104.0, DVec3::Y * 104.0]],
        }).collect();
        assert_eq!(layout_3mf(&parts, 220.0, 220.0).unwrap(),
                   [[0.0, 0.0], [116.0, 0.0], [58.0, 116.0]]);
        assert!(layout_3mf(&parts, 219.99, 220.0).is_err());
        assert_eq!(layout_3mf(&parts[..1], 104.0, 104.0).unwrap(), [[0.0, 0.0]]);
        assert!(layout_3mf(&parts[..1], 104.0, 103.99).is_err());
    }

    #[test]
    fn export_checks_actual_3mf_coordinates() {
        use std::io::Read;
        let path = std::env::temp_dir().join(format!("neon-layout-{}.3mf", std::process::id()));
        let parts: Vec<_> = (0..3).map(|i| {
            let origin = DVec3::new(i as f64 * 8.0, -40.0, 0.0);
            GeneratedPart {
                suffix: "test", label: "test",
                tris: {
                    let a = origin + DVec3::X * 180.0;
                    let b = origin + DVec3::Y * 60.0;
                    let c = origin + DVec3::Z;
                    vec![[origin,b,a], [origin,a,c], [origin,c,b], [a,b,c]]
                },
            }
        }).collect();
        write_3mf(&path, &parts, 220.0, 220.0).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let mut xml = String::new();
        archive.by_name("3D/3dmodel.model").unwrap().read_to_string(&mut xml).unwrap();
        let mut intervals = Vec::new();
        for (i, item) in xml.lines().filter(|l| l.contains("<item ")).enumerate() {
            let transform = item.split('"').nth(3).unwrap();
            let t: Vec<f64> = transform.split_whitespace().map(|v| v.parse().unwrap()).collect();
            let x = t[9] + i as f64 * 8.0;
            let y = t[10] - 40.0;
            assert!(x >= 0.0 && x + 180.0 <= 220.0, "x={x}");
            assert!(y >= 0.0 && y + 60.0 <= 220.0, "y={y}");
            intervals.push(y);
        }
        assert_eq!(intervals.len(), 3);
        intervals.sort_by(f64::total_cmp);
        assert!(intervals.windows(2).all(|w| w[1] - w[0] >= 72.0));
        assert!(write_3mf(&path, &parts, 220.0, 170.0).is_err());
        let mut broken = parts;
        broken[0].tris.pop();
        assert!(write_3mf(&path, &broken, 220.0, 220.0).is_err());
        assert_eq!(bytes, std::fs::read(&path).unwrap());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn test_watertight_letter_with_hole() {
        let font_bytes = std::fs::read(r"C:\Windows\Fonts\arial.ttf").expect("arial.ttf");
        let shapes = text_to_shapes(&font_bytes, "AO", 140.0, 4.0, 0.0).expect("text_to_shapes");

        for mode in [BuildMode::ThreePartLightbox, BuildMode::TwoPartBox, BuildMode::SolidExtrude] {
            let mut params = BuildParams::default();
            params.mode = mode;
            let result = generate_parts(&shapes, &params).expect("generate_parts");
            assert!(!result.hole_omitted);
            let parts = result.parts;
            assert!(!parts.is_empty());
            for part in &parts {
                let bad = verify_watertight(&part.tris);
                assert_eq!(bad, 0, "Part {} in mode {:?} had {} bad edges", part.suffix, mode, bad);
            }
            if mode == BuildMode::ThreePartLightbox {
                // Verify liner + back_thickness + lid_thickness == total_depth_mm
                let liner = parts.iter().find(|p| p.suffix == "liner_white").expect("liner");
                let max_z = liner.tris.iter().flatten().map(|v| v.z).fold(0.0_f64, f64::max);
                assert!(
                    (max_z + params.back_thickness_mm + params.lid_thickness_mm - params.total_depth_mm).abs() < 1e-4,
                    "Liner height {} + back {} + lid {} != total {}",
                    max_z, params.back_thickness_mm, params.lid_thickness_mm, params.total_depth_mm
                );

                let tmp = std::env::temp_dir().join("test_neon_export.3mf");
                assert!(write_3mf(&tmp, &parts, 220.0, 220.0).is_err());
                write_3mf(&tmp, &parts, 500.0, 500.0).expect("write_3mf");
                assert!(tmp.exists());
                let _ = std::fs::remove_file(tmp);
            }
        }
    }

    #[test]
    fn test_auto_split_high_one_dovetail() {
        let font_bytes = std::fs::read(r"C:\Windows\Fonts\arial.ttf").expect("arial.ttf");
        let raw = text_to_shapes(&font_bytes, "HIGH ONE", 120.0, 4.0, 0.0).expect("text_to_shapes");
        let sections = crate::contours::split_shapes_with_dovetail(&raw, 220.0, 12.0, 0.25);
        assert!(sections.len() >= 2, "Expected >=2 sections for HIGH ONE on 220mm bed");
        for (idx, sec) in sections.iter().enumerate() {
            let (min_p, max_p) = crate::contours::bounding_box(sec).expect("bbox");
            assert!(max_p[0] - min_p[0] <= 220.0, "Section {} wider than 220mm", idx);
            let res = generate_parts(sec, &BuildParams::default()).expect("generate_parts");
            for part in &res.parts {
                assert_eq!(verify_watertight(&part.tris), 0, "Bad edges in section {} {}", idx, part.suffix);
            }
        }
    }
}

