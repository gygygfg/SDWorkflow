//! 原生 3D 白模视口：把 `/api/v1` 的 BlockoutScene 用透视投影画到 Rune `Shape` 画布上。
//!
//! 支持相机环绕拖动（改 camera.position 并保存）、体块/地面/圆柱、简单方向光着色、
//! 网格与对象增删/移动/缩放，全部不依赖 WebGL/Web 运行时。

use rune::{Color, LineCap, Shape};
use serde_json::{Value, json};

fn v3(v: &Value, default: [f64; 3]) -> [f64; 3] {
    let arr = v.as_array();
    let get = |i: usize| arr.and_then(|a| a.get(i)).and_then(Value::as_f64).unwrap_or(default[i]);
    [get(0), get(1), get(2)]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    if l < 1e-9 { [0.0, 0.0, 0.0] } else { mul(a, 1.0 / l) }
}

fn rotate(p: [f64; 3], deg: [f64; 3]) -> [f64; 3] {
    let [rx, ry, rz] = [deg[0].to_radians(), deg[1].to_radians(), deg[2].to_radians()];
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    let [x, y, z] = p;
    // X
    let y = y * cx - z * sx;
    let z = p[1] * sx + z * cx;
    // Y
    let x2 = x * cy + z * sy;
    let z2 = -x * sy + z * cy;
    // Z
    let x3 = x2 * cz - y * sz;
    let y3 = x2 * sz + y * cz;
    [x3, y3, z2]
}

fn parse_color(s: &str, fallback: [u8; 3]) -> [u8; 3] {
    let h = s.trim().trim_start_matches('#');
    if h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(fallback[0]);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(fallback[1]);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(fallback[2]);
        [r, g, b]
    } else {
        fallback
    }
}

struct Camera {
    pos: [f64; 3],
    fov: f64,
    right: [f64; 3],
    up: [f64; 3],
    forward: [f64; 3],
    w: f64,
    h: f64,
}

impl Camera {
    fn new(scene: &Value, w: f64, h: f64) -> Self {
        let cam = scene.get("camera").cloned().unwrap_or(Value::Null);
        let pos = v3(&cam["position"], [5.0, 4.0, 8.0]);
        let target = v3(&cam["target"], [0.0, 1.0, 0.0]);
        let fov = cam
            .get("fov")
            .and_then(Value::as_f64)
            .unwrap_or(45.0)
            .clamp(10.0, 120.0);
        let forward = norm(sub(target, pos));
        let world_up = [0.0, 1.0, 0.0];
        let mut right = norm(cross(forward, world_up));
        if dot(right, right) < 1e-6 {
            right = [1.0, 0.0, 0.0];
        }
        let up = norm(cross(right, forward));
        Self { pos, fov, right, up, forward, w, h }
    }

    fn project(&self, p: [f64; 3]) -> Option<[f32; 2]> {
        let d = sub(p, self.pos);
        let x = dot(d, self.right);
        let y = dot(d, self.up);
        let z = dot(d, self.forward);
        if z <= 0.1 {
            return None;
        }
        let f = (self.h * 0.5) / (self.fov.to_radians() * 0.5).tan();
        let sx = self.w * 0.5 + (x / z) * f;
        let sy = self.h * 0.5 - (y / z) * f;
        Some([sx as f32, sy as f32])
    }
}

struct Face {
    depth: f64,
    points: Vec<[f32; 2]>,
    color: Color,
    edge: Color,
}

fn shaded(base: [u8; 3], normal: [f64; 3], light: [f64; 3], ambient: f64) -> Color {
    let n = norm(normal);
    let lambert = dot(n, norm(mul(light, -1.0))).max(0.0) * 0.55 + ambient;
    // 两面都取一点亮度，避免背面完全黑。
    let lambert = lambert.max(dot(n, norm(light)).max(0.0) * 0.25 + ambient * 0.75);
    let f = lambert.clamp(0.25, 1.2);
    Color::srgb_u8(
        (base[0] as f64 * f).clamp(0.0, 255.0) as u8,
        (base[1] as f64 * f).clamp(0.0, 255.0) as u8,
        (base[2] as f64 * f).clamp(0.0, 255.0) as u8,
    )
}

fn add_face(
    faces: &mut Vec<Face>,
    cam: &Camera,
    world: &[[f64; 3]],
    indices: &[usize],
    base: [u8; 3],
    light: [f64; 3],
    ambient: f64,
) {
    if indices.len() < 3 {
        return;
    }
    let mut pts = Vec::with_capacity(indices.len());
    let mut depth = 0.0;
    for &i in indices {
        let p = world[i];
        let Some(s) = cam.project(p) else {
            return;
        };
        pts.push(s);
        depth += dot(sub(p, cam.pos), cam.forward);
    }
    depth /= indices.len() as f64;
    let a = world[indices[0]];
    let b = world[indices[1]];
    let c = world[indices[2]];
    let normal = norm(cross(sub(b, a), sub(c, a)));
    faces.push(Face {
        depth,
        points: pts,
        color: shaded(base, normal, light, ambient),
        edge: Color::srgb_u8(0x64, 0x74, 0x8b),
    });
}

fn object_faces(scene: &Value, cam: &Camera, faces: &mut Vec<Face>, light: [f64; 3], ambient: f64) {
    let Some(objects) = scene.get("objects").and_then(Value::as_array) else {
        return;
    };
    for obj in objects {
        let pos = v3(&obj["position"], [0.0, 0.0, 0.0]);
        let rot = v3(&obj["rotation"], [0.0, 0.0, 0.0]);
        let size = v3(&obj["size"], [1.0, 1.0, 1.0]);
        let shape = obj.get("type").and_then(Value::as_str).unwrap_or("box");
        let base = parse_color(
            obj.get("color").and_then(Value::as_str).unwrap_or(""),
            [0xcb, 0xd5, 0xe1],
        );
        let to_world = |p: [f64; 3]| -> [f64; 3] { add(pos, rotate(p, rot)) };
        match shape {
            "plane" => {
                let hx = size[0].abs().max(0.01) * 0.5;
                let hz = size[2].abs().max(0.01) * 0.5;
                let world = [
                    to_world([-hx, 0.0, -hz]),
                    to_world([hx, 0.0, -hz]),
                    to_world([hx, 0.0, hz]),
                    to_world([-hx, 0.0, hz]),
                ];
                add_face(faces, cam, &world, &[0, 1, 2, 3], base, light, ambient);
            }
            "cylinder" => {
                let r = size[0].abs().max(0.01) * 0.5;
                let hy = size[1].abs().max(0.01) * 0.5;
                let seg = 12;
                let mut bottom = Vec::new();
                let mut top = Vec::new();
                for i in 0..seg {
                    let a = i as f64 / seg as f64 * std::f64::consts::TAU;
                    let (x, z) = (r * a.cos(), r * a.sin());
                    bottom.push(to_world([x, -hy, z]));
                    top.push(to_world([x, hy, z]));
                }
                for i in 0..seg {
                    let j = (i + 1) % seg;
                    let world = [bottom[i], bottom[j], top[j], top[i]];
                    add_face(faces, cam, &world, &[0, 1, 2, 3], base, light, ambient);
                }
                // 顶盖
                let mut world = Vec::with_capacity(seg);
                for p in &top {
                    world.push(*p);
                }
                let indices: Vec<usize> = (0..seg).collect();
                add_face(faces, cam, &world, &indices, base, light, ambient);
            }
            _ => {
                // box
                let hx = size[0].abs().max(0.01) * 0.5;
                let hy = size[1].abs().max(0.01) * 0.5;
                let hz = size[2].abs().max(0.01) * 0.5;
                let corners = [
                    [-hx, -hy, -hz],
                    [hx, -hy, -hz],
                    [hx, -hy, hz],
                    [-hx, -hy, hz],
                    [-hx, hy, -hz],
                    [hx, hy, -hz],
                    [hx, hy, hz],
                    [-hx, hy, hz],
                ];
                let world: Vec<[f64; 3]> = corners.iter().map(|c| to_world(*c)).collect();
                let quads: [[usize; 4]; 6] = [
                    [0, 1, 2, 3], // bottom
                    [4, 7, 6, 5], // top
                    [0, 4, 5, 1], // front(-z)
                    [2, 6, 7, 3], // back(+z)
                    [1, 5, 6, 2], // right(+x)
                    [3, 7, 4, 0], // left(-x)
                ];
                for q in quads {
                    add_face(faces, cam, &world, &q, base, light, ambient);
                }
            }
        }
    }
}

/// 构建主场景画布 Shape。
pub fn draw_scene(scene: &Value, width: f32, height: f32) -> Shape {
    let w = width.max(120.0) as f64;
    let h = height.max(80.0) as f64;
    let cam = Camera::new(scene, w, h);
    let light = scene
        .get("lights")
        .and_then(Value::as_array)
        .and_then(|l| l.first())
        .map(|l| v3(&l["position"], [6.0, 10.0, 6.0]))
        .unwrap_or([6.0, 10.0, 6.0]);
    let mut shape = Shape::new();
    // 背景网格 y=0
    for i in -10..=10 {
        let t = i as f64;
        if let (Some(a), Some(b)) = (cam.project([-10.0, 0.0, t]), cam.project([10.0, 0.0, t])) {
            shape = shape.line(a, b, 1.0, LineCap::Butt, Color::srgb_u8(0x1f, 0x29, 0x37));
        }
        if let (Some(a), Some(b)) = (cam.project([t, 0.0, -10.0]), cam.project([t, 0.0, 10.0])) {
            shape = shape.line(a, b, 1.0, LineCap::Butt, Color::srgb_u8(0x1f, 0x29, 0x37));
        }
    }
    let mut faces = Vec::new();
    object_faces(scene, &cam, &mut faces, light, 0.52);
    faces.sort_by(|a, b| b.depth.partial_cmp(&a.depth).unwrap_or(std::cmp::Ordering::Equal));
    for face in faces {
        if face.points.len() < 3 || face.color.a == 0.0 {
            continue;
        }
        let mut closed = face.points.clone();
        if let Some(first) = face.points.first() {
            closed.push(*first);
        }
        shape = shape
            .fill(face.points, face.color)
            .stroke(closed, 1.0, face.edge.alpha(0.55));
    }
    // 相机坐标轴小标
    let tr = 34.0_f32;
    let ox = (width - tr - 14.0).max(10.0);
    let oy = tr + 14.0;
    let axes = [
        ([1.0, 0.0, 0.0], Color::srgb_u8(0xf7, 0x76, 0x8e), "X"),
        ([0.0, 1.0, 0.0], Color::srgb_u8(0x7b, 0xd8, 0x8f), "Y"),
        ([0.0, 0.0, 1.0], Color::srgb_u8(0x7a, 0xa2, 0xf7), "Z"),
    ];
    for (dir, color, _) in axes {
        let px = ox + dot(dir, cam.right) as f32 * tr;
        let py = oy - dot(dir, cam.up) as f32 * tr;
        shape = shape.line([ox, oy], [px, py], 2.0, LineCap::Round, color);
    }
    shape
}

pub fn orbit(scene: &mut Value, dx: f32, dy: f32) {
    let cam = scene.get("camera").cloned().unwrap_or(Value::Null);
    let target = v3(&cam["target"], [0.0, 1.0, 0.0]);
    let pos = v3(&cam["position"], [5.0, 4.0, 8.0]);
    let off = sub(pos, target);
    let dist = dot(off, off).sqrt().max(0.5);
    let mut yaw = off[0].atan2(off[2]);
    let mut pitch = (off[1] / dist).asin().clamp(-1.4, 1.4);
    yaw -= dx as f64 * 0.012;
    pitch = (pitch + dy as f64 * 0.012).clamp(-1.35, 1.35);
    let cp = pitch.cos();
    let new_pos = [
        target[0] + dist * cp * yaw.sin(),
        target[1] + dist * pitch.sin(),
        target[2] + dist * cp * yaw.cos(),
    ];
    if !scene.is_object() {
        *scene = json!({ "version": 1, "camera": {}, "objects": [], "lights": [] });
    }
    if !scene.get("camera").is_some_and(Value::is_object) {
        scene["camera"] = json!({ "position": [5.0, 4.0, 8.0], "target": [0.0, 1.0, 0.0], "fov": 45.0 });
    }
    scene["camera"]["position"] = json!(new_pos);
    if scene["camera"].get("target").is_none() {
        scene["camera"]["target"] = json!(target);
    }
    if scene["camera"].get("fov").is_none() {
        scene["camera"]["fov"] = json!(45.0);
    }
}

pub fn reset_camera(scene: &mut Value) {
    if !scene.is_object() {
        *scene = json!({ "version": 1 });
    }
    scene["camera"] = json!({ "position": [5.0, 4.0, 8.0], "target": [0.0, 1.0, 0.0], "fov": 45.0 });
}

pub fn add_object(scene: &mut Value, shape: &str) {
    if !scene.is_object() {
        *scene = json!({ "version": 1, "camera": {}, "objects": [], "lights": [] });
    }
    let objects = scene
        .as_object_mut()
        .unwrap()
        .entry("objects")
        .or_insert_with(|| json!([]));
    if !objects.is_array() {
        *objects = json!([]);
    }
    let arr = objects.as_array_mut().unwrap();
    let mut n = arr.len() + 1;
    let id = loop {
        let cand = format!("obj_{n}");
        if !arr.iter().any(|o| o.get("id").and_then(Value::as_str) == Some(cand.as_str())) {
            break cand;
        }
        n += 1;
    };
    let obj = match shape {
        "plane" => json!({
            "id": id, "type": "plane", "name": format!("平面 {n}"),
            "position": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0],
            "size": [4.0, 1.0, 4.0], "color": "#3b4654"
        }),
        "cylinder" => json!({
            "id": id, "type": "cylinder", "name": format!("圆柱 {n}"),
            "position": [0.0, 1.0, 0.0], "rotation": [0.0, 0.0, 0.0],
            "size": [1.2, 2.0, 1.2], "color": "#cbd5e1"
        }),
        _ => json!({
            "id": id, "type": "box", "name": format!("体块 {n}"),
            "position": [0.0, 1.0, 0.0], "rotation": [0.0, 0.0, 0.0],
            "size": [1.2, 2.0, 1.2], "color": "#cbd5e1"
        }),
    };
    arr.push(obj);
}

pub fn remove_object(scene: &mut Value, id: &str) -> bool {
    let Some(arr) = scene.get_mut("objects").and_then(Value::as_array_mut) else {
        return false;
    };
    let before = arr.len();
    arr.retain(|o| o.get("id").and_then(Value::as_str) != Some(id));
    arr.len() != before
}

pub fn adjust_object(scene: &mut Value, id: &str, field: &str, index: usize, delta: f64) -> bool {
    let Some(arr) = scene.get_mut("objects").and_then(Value::as_array_mut) else {
        return false;
    };
    let Some(obj) = arr.iter_mut().find(|o| o.get("id").and_then(Value::as_str) == Some(id)) else {
        return false;
    };
    let arr_val = obj
        .as_object_mut()
        .unwrap()
        .entry(field)
        .or_insert_with(|| json!([0.0, 0.0, 0.0]));
    if !arr_val.is_array() {
        *arr_val = json!([0.0, 0.0, 0.0]);
    }
    let vec = arr_val.as_array_mut().unwrap();
    while vec.len() < 3 {
        vec.push(json!(0.0));
    }
    let current = vec.get(index).and_then(Value::as_f64).unwrap_or(0.0);
    let min = if field == "size" { 0.05 } else { -10_000.0 };
    vec[index] = json!((current + delta).max(min));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_projects_objects_and_orbits() {
        let mut scene = json!({
            "version": 1,
            "camera": { "position": [5.0, 4.0, 8.0], "target": [0.0, 1.0, 0.0], "fov": 45.0 },
            "objects": [
                { "id": "box1", "type": "box", "position": [0.0, 1.0, 0.0], "rotation": [0.0, 20.0, 0.0], "size": [2.0, 2.0, 2.0] },
                { "id": "ground", "type": "plane", "position": [0.0, 0.0, 0.0], "size": [10.0, 1.0, 10.0] }
            ],
            "lights": []
        });
        let shape = draw_scene(&scene, 800.0, 400.0);
        assert!(!shape.ops.is_empty());
        let before = scene["camera"]["position"].clone();
        orbit(&mut scene, 30.0, -12.0);
        assert_ne!(before, scene["camera"]["position"]);
        add_object(&mut scene, "cylinder");
        assert_eq!(scene["objects"].as_array().unwrap().len(), 3);
        assert!(adjust_object(&mut scene, "box1", "position", 0, 1.0));
        assert!(remove_object(&mut scene, "ground"));
    }
}
