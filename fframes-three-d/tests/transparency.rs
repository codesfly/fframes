//! Transparent materials on the CPU and, when available, the hardware renderer.
#![allow(clippy::unreadable_literal)]

use fframes_three_d::*;

fn renderers() -> impl Iterator<Item = Renderer> {
    let renderer = Renderer::new(128, 128).tone_mapping(ToneMapping::Linear);
    let gpu = renderer.uses_gpu();
    eprintln!("testing CPU, GPU available: {gpu}");
    std::iter::once(renderer.clone().cpu()).chain(gpu.then_some(renderer))
}

#[test]
fn fresnel_tints_the_rim_and_multiplies_existing_opacity() {
    let camera = Camera::orthographic(2.56).at(0.0, 0.0, 20.0);
    let mut scene = Scene::new();
    let sphere = scene.add(Node::mesh(
        Geometry::sphere(1.0, 96, 64),
        Material::unlit(0xff0000),
    ));
    let coating = Fresnel {
        base_opacity: 0.2,
        rim_opacity: 1.0,
        max_opacity: 0.7,
        power: 2.0,
        rim_color: Rgb::hex(0x0000ff),
        rim_mix: 1.0,
    };
    for renderer in renderers() {
        let mut scene = scene.clone();
        let plain = renderer.render_pixels(&scene, &camera);
        assert_eq!(plain.get(64, 64)[3], 255);
        scene[sphere].material_mut().unwrap().fresnel = Some(coating);
        let coated = renderer.render_pixels(&scene, &camera);
        let center = coated.get(64, 64);
        let rim = coated.get(112, 64);
        assert!(center[3].abs_diff(51) <= 2 && center[2] < 8, "{center:?}");
        assert!(rim[3].abs_diff(179) <= 3 && rim[2] > rim[0], "{rim:?}");
        scene[sphere].material_mut().unwrap().opacity = 0.5;
        let faded = renderer.render_pixels(&scene, &camera);
        assert!(faded.get(112, 64)[3].abs_diff(89) <= 2);
    }
}
