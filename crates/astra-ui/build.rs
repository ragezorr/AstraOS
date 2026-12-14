use std::{env, fs, path::Path};

use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Node, Options, Tree},
};

const MIN_ICON_DIM: u32 = 16;
const MAX_ICON_DIM: u32 = 28;

fn main() {
    let out = env::var_os("OUT_DIR").expect("Cargo supplies OUT_DIR");
    let out = Path::new(&out);
    compile_status_icons(out);
    compile_cursors(out);
}

fn compile_status_icons(out: &Path) {
    let assets = Path::new("assets/status-icons");
    println!("cargo:rerun-if-changed={}", assets.display());

    for entry in fs::read_dir(assets).expect("read status icon assets") {
        let path = entry.expect("read status icon entry").path();
        if path.extension().is_none_or(|ext| ext != "svg") {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());

        let svg = fs::read(&path).expect("read status icon SVG");
        let tree = Tree::from_data(&svg, &Options::default())
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let width_f = tree.size().width();
        let height_f = tree.size().height();
        assert_eq!(
            width_f.fract(),
            0.0,
            "{}: non-integer width",
            path.display()
        );
        assert_eq!(
            height_f.fract(),
            0.0,
            "{}: non-integer height",
            path.display()
        );
        let width = width_f as u32;
        let height = height_f as u32;
        assert!(
            (MIN_ICON_DIM..=MAX_ICON_DIM).contains(&width)
                && (MIN_ICON_DIM..=MAX_ICON_DIM).contains(&height),
            "{}: dimensions {width}x{height} out of range",
            path.display()
        );
        let name = path.file_stem().unwrap().to_str().unwrap();
        match name {
            "battery" => {
                for layer in ["shell", "charge"] {
                    let node = tree
                        .node_by_id(layer)
                        .unwrap_or_else(|| panic!("{}: missing {layer} layer", path.display()));
                    compile_mask(
                        &tree,
                        width,
                        height,
                        Some(node),
                        &out.join(format!("{name}-{layer}.mask")),
                    );
                }
            }
            "battery-charging" => {
                for layer in ["shell", "charge", "bolt"] {
                    let node = tree
                        .node_by_id(layer)
                        .unwrap_or_else(|| panic!("{}: missing {layer} layer", path.display()));
                    compile_mask(
                        &tree,
                        width,
                        height,
                        Some(node),
                        &out.join(format!("{name}-{layer}.mask")),
                    );
                }
            }
            _ => {
                compile_mask(
                    &tree,
                    width,
                    height,
                    None,
                    &out.join(format!("{name}.mask")),
                );
            }
        }
    }
}

fn compile_cursors(out: &Path) {
    let cursors = Path::new("assets/cursors");
    println!("cargo:rerun-if-changed={}", cursors.display());

    for entry in fs::read_dir(cursors).expect("read cursor assets") {
        let path = entry.expect("read cursor entry").path();
        if path.extension().is_none_or(|ext| ext != "svg") {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());

        let svg = fs::read(&path).expect("read cursor SVG");
        let tree = Tree::from_data(&svg, &Options::default())
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let width = tree.size().width() as u32;
        let height = tree.size().height() as u32;
        assert_eq!(
            (width, height),
            (32, 32),
            "{}: cursor SVG must be 32x32, got {width}x{height}",
            path.display()
        );

        let mut argb = Vec::with_capacity((32 * 32 + 64 * 64) * 4);
        for scale in [1u32, 2u32] {
            let px_w = width * scale;
            let px_h = height * scale;
            let mut image = Pixmap::new(px_w, px_h).unwrap();
            let transform = Transform::from_scale(scale as f32, scale as f32);
            resvg::render(&tree, transform, &mut image.as_mut());
            // tiny-skia stores premultiplied RGBA; convert to premultiplied little-endian ARGB8888 ([B, G, R, A]).
            for px in image.data().as_chunks::<4>().0 {
                argb.push(px[2]);
                argb.push(px[1]);
                argb.push(px[0]);
                argb.push(px[3]);
            }
        }
        let name = path.file_stem().unwrap().to_str().unwrap();
        fs::write(out.join(format!("cursor-{name}.argb")), argb).expect("write cursor argb");
    }
}

fn compile_mask(tree: &Tree, icon_w: u32, icon_h: u32, layer: Option<&Node>, output: &Path) {
    // Header: [width: u16][height: u16][fill_x: f32][fill_width: f32]
    let bounds = layer.and_then(Node::abs_layer_bounding_box);
    let x = bounds.map_or(0.0, |bounds| bounds.x());
    let width = bounds.map_or(icon_w as f32, |bounds| bounds.width());
    let mut mask = Vec::new();
    mask.extend_from_slice(&(icon_w as u16).to_le_bytes());
    mask.extend_from_slice(&(icon_h as u16).to_le_bytes());
    mask.extend_from_slice(&x.to_le_bytes());
    mask.extend_from_slice(&width.to_le_bytes());
    for scale in 1..=4 {
        let px_w = icon_w * scale;
        let px_h = icon_h * scale;
        let mut image = Pixmap::new(px_w, px_h).unwrap();
        let transform = Transform::from_scale(scale as f32, scale as f32);
        if let Some(node) = layer {
            let bounds = bounds.unwrap();
            // render_node normally crops to its node. Keep the SVG viewBox origin.
            let transform = transform.pre_translate(bounds.x(), bounds.y());
            resvg::render_node(node, transform, &mut image.as_mut()).unwrap();
        } else {
            resvg::render(tree, transform, &mut image.as_mut());
        }
        mask.extend(image.pixels().iter().map(|pixel| pixel.alpha()));
    }
    fs::write(output, mask).expect("write status icon mask");
}
