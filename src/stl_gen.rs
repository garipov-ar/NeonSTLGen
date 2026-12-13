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
        .map_err(|e| format!("Ошибка триангуляции: {e:?}"))?;

    let mut tris = Vec::with_capacity(indices.len() / 3);
    for chunk in indices.chunks_exact(3) {
        let a = pts_flat[chunk[0]];
        let b = pts_flat[chunk[1]];
        let c = pts_flat[chunk[2]];
        // Ensure CCW in XY
        let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if cross > 1e-12 {
            tris.push([a, b, c]);
        } else if cross < -1e-12 {
            tris.push([a, c, b]);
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
        let outer_holed = subtract_shapes(outer, hole);
        let inner_holed = subtract_shapes(inner, hole);
        add_cap(&mut tris, &outer_holed, z_bot, false)?;
        add_cap(&mut tris, &inner_holed, z_floor, true)?;
        // Note: inner_holed contains the hole contour as a CW hole inside inner!
        // Wait: to keep zero T-junctions, we add walls for `hole` from z_bot to z_floor!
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

fn find_interior_point(shapes: &Shapes) -> Option<Pt> {
    // Pick a point on a horizontal scanline at 25% height from bottom of the first shape
    let shape = shapes.first()?;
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

pub fn generate_parts(base_shapes: &Shapes, params: &BuildParams) -> Result<Vec<GeneratedPart>, String> {
    if base_shapes.is_empty() {
        return Err("Нет геометрии для генерации".into());
    }

    match params.mode {
        BuildMode::SolidExtrude => {
            let tris = extrude_prism(base_shapes, 0.0, params.total_depth_mm)?;
            Ok(vec![GeneratedPart {
                suffix: "solid",
                label: "Объёмная модель",
                tris,
            }])
        }
        BuildMode::ThreePartLightbox => {
            let body_inner = offset_shapes(base_shapes, -params.outer_wall_mm);
            let liner_outer = offset_shapes(base_shapes, -(params.outer_wall_mm + params.clearance_mm));
            let liner_inner = offset_shapes(
                base_shapes,
                -(params.outer_wall_mm + params.clearance_mm + params.liner_wall_mm),
            );
            let lid_shape = liner_outer.clone();

            let hole_clip = if params.wire_hole_dia_mm > 0.5 {
                let ref_shapes = if !liner_inner.is_empty() { &liner_inner } else { &body_inner };
                find_interior_point(ref_shapes)
                    .map(|pt| make_circle_shape(pt, params.wire_hole_dia_mm * 0.5, 24))
            } else {
                None
            };

            let body_tris = build_hollow_tray(
                base_shapes,
                &body_inner,
                0.0,
                params.back_thickness_mm,
                params.total_depth_mm,
                hole_clip.as_ref(),
            )?;

            let liner_height = (params.total_depth_mm - params.lid_thickness_mm).max(params.liner_floor_mm + 1.0);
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
                label: "Корпус (чёрный)",
                tris: body_tris,
            }];
            if !liner_tris.is_empty() {
                parts.push(GeneratedPart {
                    suffix: "liner_white",
                    label: "Стакан-отражатель (белый)",
                    tris: liner_tris,
                });
            }
            if !lid_tris.is_empty() {
                parts.push(GeneratedPart {
                    suffix: "lid_diffuser",
                    label: "Крышка-рассеиватель",
                    tris: lid_tris,
                });
            }
            Ok(parts)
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

            let hole_clip = if params.wire_hole_dia_mm > 0.5 {
                find_interior_point(&inner)
                    .map(|pt| make_circle_shape(pt, params.wire_hole_dia_mm * 0.5, 24))
            } else {
                None
            };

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
                label: "Корпус с полкой",
                tris: body_tris,
            }];
            if !lid_shape.is_empty() {
                parts.push(GeneratedPart {
                    suffix: "lid",
                    label: "Крышка-рассеиватель",
                    tris: extrude_prism(&lid_shape, 0.0, params.lid_thickness_mm)?,
                });
            }
            Ok(parts)
        }
    }
}

pub fn write_stl(path: &Path, tris: &[Tri]) -> Result<(), String> {
    let mut f = std::fs::File::create(path).map_err(|e| format!("Не удалось создать файл {}: {e}", path.display()))?;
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

pub fn write_3mf(path: &Path, parts: &[GeneratedPart], bed_x: f64, bed_y: f64) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("Не удалось создать {}: {e}", path.display()))?;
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

    let mut part_widths = Vec::with_capacity(parts.len());
    for (idx, part) in parts.iter().enumerate() {
        let obj_id = idx + 1;
        let mut vert_map: HashMap<(i64, i64, i64), usize> = HashMap::new();
        let mut verts: Vec<DVec3> = Vec::new();
        let mut tri_indices: Vec<[usize; 3]> = Vec::with_capacity(part.tris.len());
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;

        for [a, b, c] in &part.tris {
            let mut idxs = [0usize; 3];
            for (k, &v) in [a, b, c].iter().enumerate() {
                min_x = min_x.min(v.x);
                max_x = max_x.max(v.x);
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
        part_widths.push((max_x - min_x).max(10.0));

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
    let gap = 12.0;
    let total_w: f64 = part_widths.iter().sum::<f64>() + gap * (parts.len().saturating_sub(1) as f64);
    let mut cur_x = 0.5 * bed_x - 0.5 * total_w;
    let cy = 0.5 * bed_y;
    for (idx, w) in part_widths.iter().enumerate() {
        let obj_id = idx + 1;
        let cx = cur_x + 0.5 * w;
        model_xml.push_str(&format!(
            "    <item objectid=\"{obj_id}\" transform=\"1 0 0 0 1 0 0 0 1 {cx:.3} {cy:.3} 0\"/>\n"
        ));
        cur_x += w + gap;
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
    fn test_watertight_letter_with_hole() {
        let font_bytes = std::fs::read(r"C:\Windows\Fonts\arial.ttf").expect("arial.ttf");
        let shapes = text_to_shapes(&font_bytes, "AO", 140.0, 4.0, 0.0).expect("text_to_shapes");

        for mode in [BuildMode::ThreePartLightbox, BuildMode::TwoPartBox, BuildMode::SolidExtrude] {
            let mut params = BuildParams::default();
            params.mode = mode;
            let parts = generate_parts(&shapes, &params).expect("generate_parts");
            assert!(!parts.is_empty());
            for part in &parts {
                let bad = verify_watertight(&part.tris);
                assert_eq!(bad, 0, "Part {} in mode {:?} had {} bad edges", part.suffix, mode, bad);
            }
            if mode == BuildMode::ThreePartLightbox {
                let tmp = std::env::temp_dir().join("test_neon_export.3mf");
                write_3mf(&tmp, &parts, 220.0, 220.0).expect("write_3mf");
                assert!(tmp.exists());
                let _ = std::fs::remove_file(tmp);
            }
        }
    }
}

