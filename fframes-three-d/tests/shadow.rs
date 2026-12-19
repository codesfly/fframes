//! A moving shadow box must not change the frame: shadow maps stay still in the world, so
//! shadow edges do not crawl when the box follows the camera.
#![allow(clippy::unreadable_literal)]

use fframes_three_d::*;

#[allow(dead_code)]
mod common;

/// The mean brightness of the blocks of 8 x 8 pixels, so that the rounding to 8 bits
/// averages out.
fn blocks(p: &Pixels) -> Vec<f64> {
    let (w, h) = (p.width as usize / 8, p.height as usize / 8);
    let mut out = vec![0.0; w * h];
    for y in 0..h * 8 {
        for x in 0..w * 8 {
            let i = (y * p.width as usize + x) * 4;
            let sum: f64 = p.rgba[i..i + 3].iter().map(|&v| f64::from(v)).sum();
            out[(y / 8) * w + x / 8] += sum / (3.0 * 64.0);
        }
    }
    out
}

/// The mean of `|a - b|`.
fn difference(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f64>() / a.len() as f64
}

/// A box on a floor in the sun, with the shadow bounds around the point `center`.
fn shadowed_box(center: Vec3) -> (Scene, Camera) {
    let mut scene = Scene::new().background(Background::Color(Rgb::hex(0x202020)));
    let grey = Material::standard(0x909090).roughness(0.8);
    scene.add(Node::mesh(Geometry::floor(20.0, 20.0), grey.clone()));
    scene.add(Node::mesh(Geometry::cuboid(1.0, 1.0, 1.0), grey).at(0.3, 0.5, 0.0));
    scene.add(Node::light(
        Light::directional(Rgb::WHITE, 3.0, vec3(-3.0, 2.5, 1.0)).with_shadow(Shadow {
            map_size: 256,
            bounds: Some(Aabb {
                min: center - vec3(6.0, 1.0, 6.0),
                max: center + vec3(6.0, 2.0, 6.0),
            }),
            ..Default::default()
        }),
    ));
    let camera = Camera::perspective(40.0)
        .at(3.0, 4.0, 5.0)
        .look_at(vec3(0.3, 0.0, 0.0));
    (scene, camera)
}

/// Moves the shadow box by a fraction of a texel, as a box that follows the camera does.
fn shadow_change(renderer: &Renderer) -> f64 {
    // the map is 256 texels over about 16 m: one texel is about 6 cm
    let (scene, camera) = shadowed_box(vec3(0.0, 0.0, 0.0));
    let a = renderer.render_pixels(&scene, &camera);
    let (scene, camera) = shadowed_box(vec3(0.013, 0.004, -0.009));
    let b = renderer.render_pixels(&scene, &camera);
    common::save("temporal_shadow", &a);
    // the shadow is in the frame
    let mut unshadowed = scene;
    for (id, _) in unshadowed.clone().nodes() {
        if let Object::Light(Light::Directional(light)) = &mut unshadowed[id].object {
            light.shadow = None;
        }
    }
    let unshadowed = renderer.render_pixels(&unshadowed, &camera);
    let shadow = difference(&blocks(&b), &blocks(&unshadowed));
    assert!(shadow > 1.0, "{shadow}");
    a.rgba
        .iter()
        .zip(&b.rgba)
        .map(|(a, b)| f64::from(a.abs_diff(*b)))
        .sum::<f64>()
        / a.rgba.len() as f64
}

#[test]
fn shadow_map_stays_still_when_its_box_moves() {
    let change = shadow_change(&Renderer::new(320, 180).cpu());
    eprintln!("cpu: a box moved by a fraction of a texel changes the frame by {change:.4} / 255");
    assert!(change == 0.0, "{change}");
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_shadow_map_stays_still_when_its_box_moves() {
    let renderer = Renderer::new(320, 180);
    if !renderer.uses_gpu() {
        eprintln!("no GPU, skipped");
        return;
    }
    let change = shadow_change(&renderer);
    eprintln!("gpu: a box moved by a fraction of a texel changes the frame by {change:.4} / 255");
    assert!(change == 0.0, "{change}");
}

fn all_renderers(width: u32, height: u32) -> impl Iterator<Item = Renderer> {
    let renderer = Renderer::new(width, height);
    let gpu = renderer.uses_gpu();
    std::iter::once(renderer.clone().cpu()).chain(gpu.then_some(renderer))
}

/// With `bounds: None`, a floating caster far above a large tilted receiver must still cast
/// its shadow without expanding the XY frustum to the whole receiver.
#[test]
fn auto_shadow_bounds_reaches_distant_receiver_and_keeps_xy_tight() {
    let mut scene = Scene::new();
    // Large tilted floor well below the floating casters (like a product shadow catcher).
    scene.add(
        Node::mesh(Geometry::plane(200.0, 200.0), Material::shadow_catcher(1.0))
            .rotate_x(-std::f32::consts::FRAC_PI_2 + 0.18)
            .at(0.0, -8.0, 0.0)
            .shadows(false, true),
    );
    // Floating cube whose shadow hits the floor around (-1.75, -8.0 + ..., -2.6) along (-1,-4,-1.5).
    scene.add(
        Node::mesh(Geometry::cuboid(1.0, 1.0, 1.0), Material::unlit(Rgb::WHITE)).at(0.0, 0.0, 0.0),
    );
    // Second caster displaced along the light's far slope.
    scene.add(
        Node::mesh(
            Geometry::cuboid(0.25, 0.25, 0.25),
            Material::unlit(Rgb::WHITE),
        )
        .at(-2.0, 0.5, 0.0),
    );
    scene.add(Node::light(
        Light::directional(Rgb::WHITE, 2.0, vec3(1.0, 4.0, 1.5)).with_shadow(Shadow {
            map_size: 256,
            softness: 0.0,
            bounds: None,
            ..Default::default()
        }),
    ));
    // Look down at the floor region where the shadows fall, with the floating casters above frame.
    let camera = Camera::orthographic(10.0)
        .at(-2.5, -2.0, -2.5)
        .look_at(vec3(-2.5, -8.0, -2.5));

    let mut cpu_px: Option<Vec<u8>> = None;
    for renderer in all_renderers(256, 256) {
        let px = renderer.render_pixels(&scene, &camera);
        let dark_pixels = (0..256 * 256).filter(|&i| px.rgba[i * 4 + 3] > 200).count();
        let left_dark = (0..256)
            .flat_map(|y| (0..115).map(move |x| (x, y)))
            .filter(|&(x, y)| px.rgba[(y * 256 + x) * 4 + 3] > 200)
            .count();
        assert!(
            dark_pixels > 500 && left_dark > 10,
            "gpu={} dark_pixels={dark_pixels} left_dark={left_dark}",
            renderer.uses_gpu()
        );
        if let Some(ref cpu) = cpu_px {
            let diff = px
                .rgba
                .iter()
                .zip(cpu)
                .map(|(a, b)| f64::from(a.abs_diff(*b)))
                .sum::<f64>()
                / px.rgba.len() as f64;
            assert!(diff < 1.5, "cpu vs gpu diff={diff:.3}");
        } else {
            cpu_px = Some(px.rgba);
        }
    }
}

/// `softness_world` keeps the penumbra width stable even when the fitted shadow bounds scale
/// by 4x, and stays consistent between CPU and GPU for a thin caster.
#[test]
fn world_softness_matches_across_bounds_and_backends() {
    let make_scene = |half: f32| {
        let mut scene = Scene::new();
        scene.add(
            Node::mesh(Geometry::floor(20.0, 20.0), Material::shadow_catcher(1.0))
                .shadows(false, true),
        );
        scene.add(
            Node::mesh(
                Geometry::cuboid(0.25, 0.25, 4.0),
                Material::unlit(Rgb::WHITE),
            )
            .at(0.0, 1.0, 0.0),
        );
        scene.add(Node::light(
            Light::directional(Rgb::WHITE, 2.0, Vec3::Y).with_shadow(Shadow {
                map_size: 256,
                softness_world: Some(0.35),
                bounds: Some(Aabb {
                    min: vec3(-half, -1.0, -half),
                    max: vec3(half, 2.0, half),
                }),
                ..Default::default()
            }),
        ));
        scene
    };
    let camera = Camera::orthographic(4.0)
        .at(0.0, 0.5, 0.0)
        .look_at(Vec3::ZERO);
    let tight = make_scene(2.5);
    let wide = make_scene(10.0);

    let mut cpu_tight: Option<Vec<u8>> = None;
    for renderer in all_renderers(256, 64) {
        let a = renderer.render_pixels(&tight, &camera);
        let b = renderer.render_pixels(&wide, &camera);
        let mid_diff = a
            .rgba
            .iter()
            .zip(&b.rgba)
            .map(|(x, y)| f64::from(x.abs_diff(*y)))
            .sum::<f64>()
            / a.rgba.len() as f64;
        // Center of the thin bar's shadow must still be visible (not skipped by CPU early-out).
        let center_a = a.get(128, 32)[3];
        assert!(
            center_a > 40,
            "gpu={} center_a={center_a}",
            renderer.uses_gpu()
        );
        assert!(
            mid_diff < 12.0,
            "gpu={} tight vs wide softness_world diff={mid_diff:.2}",
            renderer.uses_gpu()
        );
        if let Some(ref cpu) = cpu_tight {
            let parity = a
                .rgba
                .iter()
                .zip(cpu)
                .map(|(x, y)| f64::from(x.abs_diff(*y)))
                .sum::<f64>()
                / a.rgba.len() as f64;
            assert!(parity < 2.0, "cpu vs gpu world softness diff={parity:.3}");
        } else {
            cpu_tight = Some(a.rgba);
        }
    }
}
