//! Studio environment softbox blending and edge feathering on CPU and GPU.
#![allow(clippy::unreadable_literal)]

use fframes_three_d::*;

fn renderers(width: u32, height: u32) -> impl Iterator<Item = Renderer> {
    let renderer = Renderer::new(width, height).tone_mapping(ToneMapping::Linear);
    let gpu = renderer.uses_gpu();
    std::iter::once(renderer.clone().cpu()).chain(gpu.then_some(renderer))
}

#[test]
fn replace_softbox_replaces_backdrop_and_supports_negative_fill() {
    let backdrop = Rgb::linear(0.5, 0.5, 0.5);
    let studio_add = Environment::Studio(Studio {
        sky: backdrop,
        horizon: backdrop,
        ground: backdrop,
        softboxes: vec![SoftBox::new(
            Vec3::Y,
            60.0,
            60.0,
            Rgb::linear(0.8, 0.8, 0.8),
        )],
        intensity: 1.0,
        rotation: 0.0,
    });
    let studio_replace = Environment::Studio(Studio {
        sky: backdrop,
        horizon: backdrop,
        ground: backdrop,
        softboxes: vec![SoftBox::new(Vec3::Y, 60.0, 60.0, Rgb::linear(0.8, 0.8, 0.8)).replace()],
        intensity: 1.0,
        rotation: 0.0,
    });
    let studio_neg = Environment::Studio(Studio {
        sky: backdrop,
        horizon: backdrop,
        ground: backdrop,
        softboxes: vec![
            SoftBox::new(Vec3::Y, 90.0, 90.0, Rgb::linear(0.02, 0.02, 0.02))
                .replace()
                .softness_degrees(4.0),
        ],
        intensity: 1.0,
        rotation: 0.0,
    });

    // Additive sums panel + backdrop (~1.3); Replace keeps the panel value (~0.8).
    let rad_add = studio_add.radiance(Vec3::Y, 0.0).x;
    let rad_rep = studio_replace.radiance(Vec3::Y, 0.0).x;
    assert!(rad_add > 1.2, "rad_add={rad_add}");
    assert!((rad_rep - 0.8).abs() < 0.05, "rad_rep={rad_rep}");

    // Diffuse irradiance is strictly lower for Replace than Additive, and negative-fill
    // reduces irradiance below the uniform 0.5 backdrop without going negative.
    let irr_add = studio_add.irradiance(Vec3::Y).x;
    let irr_rep = studio_replace.irradiance(Vec3::Y).x;
    let irr_neg = studio_neg.irradiance(Vec3::Y).x;
    assert!(irr_rep < irr_add - 0.1, "add={irr_add} rep={irr_rep}");
    assert!(irr_neg > 0.0 && irr_neg < 0.35, "irr_neg={irr_neg}");

    // CPU and GPU agree on a matte sphere and a glossy mirror sphere in the negative-fill studio.
    let mut scene = Scene::new()
        .environment(studio_neg)
        .background(Background::Color(Rgb::BLACK));
    scene.add(Node::mesh(
        Geometry::sphere(0.8, 32, 24),
        Material::standard(Rgb::WHITE).roughness(1.0),
    ));
    scene.add(
        Node::mesh(
            Geometry::sphere(0.8, 32, 24),
            Material::metal(Rgb::WHITE, 0.08),
        )
        .at(1.8, 0.0, 0.0),
    );
    let camera = Camera::perspective(35.0)
        .at(0.9, 1.5, 4.5)
        .look_at(vec3(0.9, 0.0, 0.0));
    let mut cpu_px: Option<Vec<u8>> = None;
    for renderer in renderers(160, 96) {
        let px = renderer.render_pixels(&scene, &camera);
        if let Some(ref cpu) = cpu_px {
            let diff = px
                .rgba
                .iter()
                .zip(cpu)
                .map(|(a, b)| f64::from(a.abs_diff(*b)))
                .sum::<f64>()
                / px.rgba.len() as f64;
            assert!(diff < 1.5, "cpu vs gpu studio replace diff={diff:.3}");
        } else {
            cpu_px = Some(px.rgba);
        }
    }
}

#[test]
fn softbox_softness_feathers_edges_and_distinctly_caches_bake() {
    let make = |softness: f32| {
        let s = Studio {
            sky: Rgb::BLACK,
            horizon: Rgb::BLACK,
            ground: Rgb::BLACK,
            softboxes: vec![SoftBox::new(Vec3::Z, 20.0, 20.0, Rgb::WHITE).softness(softness)],
            intensity: 1.0,
            rotation: 0.0,
        };
        Environment::Studio(s)
    };
    let sharp = make(0.0);
    let soft = make(0.15);
    // Slightly outside the 10-degree half-angle edge (at 13 degrees): sharp is dark, soft glows.
    let dir = vec3(
        13.0_f32.to_radians().sin(),
        0.0,
        13.0_f32.to_radians().cos(),
    );
    assert!(sharp.radiance(dir, 0.0).x < 0.01);
    assert!(soft.radiance(dir, 0.0).x > 0.1);

    // Baked panoramas must not collide in the cache when only `softness` differs.
    let camera = Camera::perspective(60.0).at(0.0, 0.0, 0.0).look_at(Vec3::Z);
    let renderer = Renderer::new(64, 64)
        .cpu()
        .tone_mapping(ToneMapping::Linear);
    let a = renderer.render_pixels(
        &Scene::new()
            .environment(sharp)
            .background(Background::Environment { blur: 0.0 }),
        &camera,
    );
    let b = renderer.render_pixels(
        &Scene::new()
            .environment(soft)
            .background(Background::Environment { blur: 0.0 }),
        &camera,
    );
    assert_ne!(a.rgba, b.rgba);
}

#[test]
fn dark_card_occludes_the_projected_area_of_a_rectangle() {
    // Independently integrate cos(theta) dOmega over a plane at unit distance.
    let remaining = |width: f32, height: f32| {
        let studio = Environment::Studio(Studio {
            sky: Rgb::WHITE,
            horizon: Rgb::WHITE,
            ground: Rgb::WHITE,
            softboxes: vec![SoftBox::new(-Vec3::Y, width, height, Rgb::BLACK).replace()],
            intensity: 1.0,
            rotation: 0.0,
        });
        studio.irradiance(-Vec3::Y).x
    };
    for (width, height) in [(115.0_f32, 115.0_f32), (135.0, 40.0), (22.0, 76.0)] {
        let dx = (width.to_radians() * 0.5).tan() / 128.0;
        let dy = (height.to_radians() * 0.5).tan() / 128.0;
        let mut sum = 0.0_f64;
        for i in 0..128 {
            for j in 0..128 {
                let x = (i as f32 + 0.5) * dx;
                let y = (j as f32 + 0.5) * dy;
                sum += f64::from((1.0 + x * x + y * y).powi(-2));
            }
        }
        let expected = 1.0 - 4.0 * dx * dy * sum as f32 / std::f32::consts::PI;
        let actual = remaining(width, height);
        assert!(
            (actual - expected).abs() < 0.0001,
            "{width}x{height}: {actual} vs {expected}"
        );
    }
    assert!(remaining(180.0, 180.0).abs() < 1e-6);
    assert!((remaining(180.0, 60.0) - 0.5).abs() < 1e-6);
    assert!((remaining(0.0, 90.0) - 1.0).abs() < 1e-6);
}
