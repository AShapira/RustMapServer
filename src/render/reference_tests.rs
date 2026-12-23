//! Standard display regression scenes plus independent application comparisons.
//! Thresholds apply to this corpus, its chart editions and the existing fixed UI crop.
use super::{Canvas, Crs, Map, Palette};
use crate::chart::Catalog;
use crate::presentation::{Display, DisplaySettings, Text};
use serde::Deserialize;
use std::{env, fs, path::Path};
use tiny_skia::Pixmap;

#[derive(Deserialize)]
struct Scene {
    cell: String,
    bbox3857: [f64; 4],
    width: u32,
    height: u32,
}

fn agreement(reference: &Pixmap, actual: &Pixmap, scene: &str) -> f64 {
    assert_eq!(
        (reference.width(), reference.height()),
        (actual.width(), actual.height())
    );
    let width = actual.width() as usize;
    let end = if scene == "sectors" { 650 } else { width - 20 };
    let mut matches = 0;
    let mut total = 0;
    for y in 60..actual.height() as usize - 60 {
        for x in 20..end {
            let i = 4 * (y * width + x);
            total += 1;
            if (0..3).all(|c| reference.data()[i + c].abs_diff(actual.data()[i + c]) <= 12) {
                matches += 1;
            }
        }
    }
    matches as f64 * 100. / total as f64
}

#[test]
#[ignore = "requires recorded NOAA exchanges and the repository's OpenCPN and plugin reference images"]
fn recorded_noaa_reference_scenes() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let exchanges = env::var_os("ENC_REFERENCE_EXCHANGES").expect(
        "set ENC_REFERENCE_EXCHANGES to an ENC_ROOT containing the three recorded NOAA cells",
    );
    let captures = repo.join("tests/fixtures/portrayal");
    // Allow two percentage points for platform and rasterizer differences.
    for (name, opencpn_min, plugin_min) in [
        ("day", 76., 82.),
        ("detail", 82., 89.),
        ("dusk", 83., 89.),
        ("night", 84., 89.),
        ("sectors", 82., 92.),
        ("quality", 92., 96.),
        ("light", 87., 91.),
    ] {
        let scene_dir = captures.join(format!("reference-{name}"));
        let scene: Scene =
            serde_json::from_slice(&fs::read(scene_dir.join("scene.json")).unwrap()).unwrap();
        let palette = match name {
            "dusk" => Palette::Dusk,
            "night" => Palette::Night,
            _ => Palette::Day,
        };
        let mut map = Map {
            bbox: scene.bbox3857,
            width: scene.width,
            height: scene.height,
            crs: Crs::Mercator,
            palette,
            settings: Default::default(),
            background: Some([255; 3]),
        };
        let catalog =
            Catalog::open(&Path::new(&exchanges).join(scene.cell), 64 * 1024 * 1024).unwrap();
        let raster = |map: &Map| {
            let mut canvas = Canvas::new(map).unwrap();
            catalog
                .visit(map.geographic_bounds(), map.scale(), |cell| {
                    canvas.draw(map, cell)
                })
                .unwrap();
            canvas.finish(&[]).unwrap()
        };
        let standard = raster(&map);
        if let Some(output) = env::var_os("ENC_CAPTURE_DIR") {
            standard
                .save_png(Path::new(&output).join(format!("{name}.png")))
                .unwrap();
        } else {
            let reference =
                Pixmap::load_png(captures.join("standard").join(format!("{name}.png"))).unwrap();
            assert!(
                agreement(&reference, &standard, name) > 99.5,
                "Standard Display changed in {name}"
            );
        }
        // These independent reference images were recorded with all objects,
        // text and four depth bands. Set those values explicitly for comparison.
        map.settings = DisplaySettings {
            display: Display::All,
            text: Text::All,
            safety_contour: 5.,
            safety_depth: 5.,
            deep_contour: 10.,
            depth_shades: 4,
            ..Default::default()
        }
        .into();
        let candidate = raster(&map);
        if name == "sectors" {
            std::sync::Arc::make_mut(&mut map.settings).full_sectors = true;
            assert!(
                candidate.data() != raster(&map).data(),
                "extending sector lines had no effect"
            );
        }
        let opencpn = Pixmap::load_png(scene_dir.join("opencpn.png")).unwrap();
        let plugin = Pixmap::load_png(captures.join("after").join(format!("{name}.png"))).unwrap();
        let (a, b) = (
            agreement(&opencpn, &candidate, name),
            agreement(&plugin, &candidate, name),
        );
        eprintln!("{name}: {a:.3}% OpenCPN, {b:.3}% plugin");
        assert!(
            a >= opencpn_min && b >= plugin_min,
            "{name} fell below its recorded image regression threshold"
        );
    }
}
