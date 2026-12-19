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

#[test]
fn blended_meshes_sort_by_order_then_depth_behind_opaque_geometry() {
    let camera = Camera::orthographic(4.0).at(0.0, 0.0, 5.0);
    let mut scene = Scene::new();
    scene.add(
        Node::mesh(
            Geometry::plane(3.0, 3.0),
            Material::unlit(0x0000ff).opacity(0.5).render_order(-1),
        )
        .at(0.0, 0.0, 1.0),
    );
    let far = scene.add(Node::mesh(
        Geometry::plane(3.0, 3.0),
        Material::unlit(0xff0000).opacity(0.5).render_order(-1),
    ));
    scene.add(
        Node::mesh(
            Geometry::plane(0.5, 0.5),
            Material::unlit(0x00ff00).render_order(10),
        )
        .at(0.0, 0.0, 2.0),
    );
    for renderer in renderers() {
        let mut scene = scene.clone();
        let normal = renderer.render_pixels(&scene, &camera);
        let [r, _, b, _] = normal.get(90, 64);
        assert!(b > r);
        scene[far].material_mut().unwrap().render_order = 1;
        let ordered = renderer.render_pixels(&scene, &camera);
        let [r, _, b, _] = ordered.get(90, 64);
        assert!(r > b);
        assert_eq!(ordered.get(64, 64), [0, 255, 0, 255]);
    }
}

#[test]
fn blended_shadows_require_both_material_and_mesh_opt_in() {
    let camera = Camera::orthographic(4.0).at(0.0, 0.0, 5.0);
    let mut scene = Scene::new();
    scene.add(Node::light(
        Light::directional(Rgb::WHITE, 1.0, vec3(1.0, 0.0, 1.0)).with_shadow(Shadow {
            map_size: 256,
            // Include the receiver as well as the caster in the light's depth range.
            bounds: Some(Aabb {
                min: Vec3::splat(-2.0),
                max: Vec3::splat(2.0),
            }),
            ..Default::default()
        }),
    ));
    scene.add(
        Node::mesh(Geometry::plane(4.0, 4.0), Material::shadow_catcher(1.0)).shadows(false, true),
    );
    // The light projects the cube onto the center of the receiver. The camera sees it on the right.
    let id = scene.add(
        Node::mesh(
            Geometry::cuboid(0.6, 0.6, 0.6),
            Material::unlit(Rgb::WHITE).opacity(0.6),
        )
        .at(1.0, 0.0, 1.0),
    );
    for renderer in renderers() {
        let mut scene = scene.clone();
        let shadow = |s: &Scene| renderer.render_pixels(s, &camera).get(64, 64)[3];
        assert_eq!(shadow(&scene), 0);
        scene[id].material_mut().unwrap().blended_shadow = true;
        assert!(shadow(&scene) > 240);
        scene[id].mesh_mut().unwrap().cast_shadow = false;
        assert_eq!(shadow(&scene), 0);
    }
}

#[test]
fn blended_depth_write_occludes_later_meshes_behind_it() {
    let camera = Camera::orthographic(4.0).at(0.0, 0.0, 5.0);
    let mut scene = Scene::new();
    let near = scene.add(
        Node::mesh(
            Geometry::plane(3.0, 3.0),
            Material::unlit(0x0000ff).opacity(0.5),
        )
        .at(0.0, 0.0, 1.0),
    );
    scene.add(Node::mesh(
        Geometry::plane(3.0, 3.0),
        Material::unlit(0xff0000).opacity(0.5).render_order(1),
    ));
    for renderer in renderers() {
        let mut scene = scene.clone();
        let pixel = |s: &Scene| renderer.render_pixels(s, &camera).get(90, 64);
        assert!(pixel(&scene)[0] > 100);
        scene[near].material_mut().unwrap().depth_write = true;
        let [red, _, blue, alpha] = pixel(&scene);
        assert!(
            red == 0 && blue > 250 && alpha.abs_diff(128) <= 1,
            "gpu={} rgba={red},0,{blue},{alpha}",
            renderer.uses_gpu()
        );
    }
}

#[test]
fn tone_mapped_srgb_preserves_interior_saturation_and_matches_opaque() {
    let camera = Camera::orthographic(4.0).at(0.0, 0.0, 5.0);
    let mut scene = Scene::new().background(Background::Color(Rgb::hex(0x304050)));
    // Opaque vermilion panel covering the center.
    scene.add(Node::mesh(
        Geometry::plane(2.0, 2.0),
        Material::unlit(0xb8280c),
    ));
    // Bright HDR white highlight layer (like clearcoat glass) covering only the right half.
    scene.add(
        Node::mesh(
            Geometry::plane(1.0, 2.0),
            Material::unlit(Rgb::WHITE * 4.0).opacity(0.3),
        )
        .at(0.5, 0.0, 1.0),
    );
    // Faint transparent glass over background on the far right (no opaque surface behind).
    scene.add(
        Node::mesh(
            Geometry::plane(0.5, 2.0),
            Material::unlit(Rgb::hex(0xeee8dd)).opacity(0.25),
        )
        .at(1.5, 0.0, 1.0),
    );

    let mut cpu_srgb: Option<Vec<u8>> = None;
    for base in renderers() {
        let hdr = base
            .clone()
            .tone_mapping(ToneMapping::Aces)
            .exposure(1.1)
            .blend_space(BlendSpace::HdrLinear)
            .render_pixels(&scene, &camera);
        let srgb = base
            .tone_mapping(ToneMapping::Aces)
            .exposure(1.1)
            .blend_space(BlendSpace::ToneMappedSrgb)
            .render_pixels(&scene, &camera);
        // Solid background and uncovered opaque vermilion match across both blend spaces.
        for (x, y) in [(10, 64), (48, 64)] {
            let a = hdr.get(x, y);
            let b = srgb.get(x, y);
            assert!(
                a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2),
                "opaque mismatch at ({x},{y}): hdr={a:?} srgb={b:?}"
            );
        }
        // Under the bright HDR glass layer, ToneMappedSrgb keeps much stronger red chroma.
        let g_hdr = hdr.get(80, 64);
        let g_srgb = srgb.get(80, 64);
        let chroma_hdr = i32::from(g_hdr[0]) - i32::from(g_hdr[1]);
        let chroma_srgb = i32::from(g_srgb[0]) - i32::from(g_srgb[1]);
        assert!(
            chroma_srgb > chroma_hdr + 40,
            "expected stronger red under glass: hdr={g_hdr:?} srgb={g_srgb:?}"
        );
        if let Some(ref cpu) = cpu_srgb {
            let diff = srgb
                .rgba
                .iter()
                .zip(cpu)
                .map(|(a, b)| f64::from(a.abs_diff(*b)))
                .sum::<f64>()
                / srgb.rgba.len() as f64;
            assert!(diff < 1.0, "cpu vs gpu ToneMappedSrgb diff={diff:.3}");
        } else {
            cpu_srgb = Some(srgb.rgba);
        }
    }
}

#[test]
fn tone_mapped_srgb_keeps_transparent_alpha_and_planar_reflections_in_sync() {
    let mut scene = Scene::new()
        .environment(Environment::studio())
        .reflector(Reflector::floor());
    scene.add(
        Node::mesh(
            Geometry::floor(8.0, 8.0),
            Material::metal(0xffffff, 0.05).reflection(1.0),
        )
        .shadows(false, false),
    );
    scene.add(
        Node::mesh(
            Geometry::cuboid(1.0, 1.0, 1.0),
            Material::unlit(Rgb::WHITE * 3.0),
        )
        .at(0.0, 0.6, 0.0),
    );
    scene.add(
        Node::mesh(
            Geometry::plane(2.0, 2.0),
            Material::unlit(0xd04020).opacity(0.35),
        )
        .at(0.0, 0.6, 1.0),
    );
    let camera = Camera::perspective(40.0)
        .at(0.0, 1.6, 4.0)
        .look_at(vec3(0.0, 0.4, 0.0));
    let mut cpu_px: Option<Vec<u8>> = None;
    for base in renderers() {
        let px = base
            .tone_mapping(ToneMapping::Aces)
            .blend_space(BlendSpace::ToneMappedSrgb)
            .render_pixels(&scene, &camera);
        // Empty top corner remains transparent.
        assert_eq!(px.get(4, 4), [0, 0, 0, 0]);
        if let Some(ref cpu) = cpu_px {
            let diff = px
                .rgba
                .iter()
                .zip(cpu)
                .map(|(a, b)| f64::from(a.abs_diff(*b)))
                .sum::<f64>()
                / px.rgba.len() as f64;
            assert!(
                diff < 2.5,
                "reflection ToneMappedSrgb cpu vs gpu diff={diff:.3}"
            );
        } else {
            cpu_px = Some(px.rgba);
        }
    }
}
