//! 3D 白模（blockout）场景：只描述体块、站位、机位和灯光，不做美术。
//!
//! 硬约束（沿用 v1）：白模是生成图像/视频的空间模板，不是要精修的 3D 模型。
//! 因此这里故意只支持 box / plane / cylinder 三种极简体块，没有材质、贴图和细节。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

pub const MAX_OBJECTS: usize = 200;
pub const MAX_LIGHTS: usize = 8;
pub const MAX_ANIM_KEYS: usize = 120;
const MAX_COORD: f64 = 10_000.0;
const MAX_SIZE: f64 = 1_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum BlockoutShape {
    Box,
    Plane,
    Cylinder,
}

impl BlockoutShape {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Box => "box",
            Self::Plane => "plane",
            Self::Cylinder => "cylinder",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BlockoutObject {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: BlockoutShape,
    #[serde(default)]
    pub position: [f64; 3],
    #[serde(default)]
    pub rotation: [f64; 3],
    pub size: [f64; 3],
    /// `#rrggbb`；不填用白模默认灰。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BlockoutLight {
    #[serde(default)]
    pub position: [f64; 3],
    #[serde(default = "default_intensity")]
    pub intensity: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BlockoutCamera {
    #[serde(default = "default_camera_position")]
    pub position: [f64; 3],
    #[serde(default = "default_camera_target")]
    pub target: [f64; 3],
    #[serde(default = "default_fov")]
    pub fov: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BlockoutCameraKey {
    pub time_s: f64,
    pub position: [f64; 3],
    pub target: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fov: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BlockoutAnimation {
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default)]
    pub keys: Vec<BlockoutCameraKey>,
}

fn default_fps() -> u32 {
    24
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BlockoutScene {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub camera: BlockoutCamera,
    #[serde(default)]
    pub objects: Vec<BlockoutObject>,
    #[serde(default)]
    pub lights: Vec<BlockoutLight>,
    /// 运镜关键帧；不填就是静态机位。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anim: Option<BlockoutAnimation>,
}

fn default_version() -> u32 {
    1
}

fn default_intensity() -> f64 {
    1.2
}

fn default_fov() -> f64 {
    45.0
}

fn default_camera_position() -> [f64; 3] {
    [5.0, 4.0, 8.0]
}

fn default_camera_target() -> [f64; 3] {
    [0.0, 1.0, 0.0]
}

impl Default for BlockoutCamera {
    fn default() -> Self {
        Self {
            position: default_camera_position(),
            target: default_camera_target(),
            fov: default_fov(),
        }
    }
}

impl Default for BlockoutScene {
    fn default() -> Self {
        Self {
            version: 1,
            camera: BlockoutCamera::default(),
            objects: Vec::new(),
            lights: Vec::new(),
            anim: None,
        }
    }
}

impl BlockoutScene {
    /// 快速场景：地面 + 后墙 + 两个体块 + 主/补光，够定住空间关系。
    pub fn template() -> Self {
        Self {
            version: 1,
            camera: BlockoutCamera::default(),
            objects: vec![
                BlockoutObject {
                    id: "ground".into(),
                    kind: BlockoutShape::Plane,
                    position: [0.0, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0],
                    size: [20.0, 1.0, 20.0],
                    color: Some("#3b4654".into()),
                    name: Some("地面".into()),
                },
                BlockoutObject {
                    id: "back_wall".into(),
                    kind: BlockoutShape::Box,
                    position: [0.0, 2.0, -6.0],
                    rotation: [0.0, 0.0, 0.0],
                    size: [12.0, 4.0, 0.3],
                    color: Some("#4a5568".into()),
                    name: Some("后墙".into()),
                },
                BlockoutObject {
                    id: "hero".into(),
                    kind: BlockoutShape::Box,
                    position: [-1.2, 0.9, 0.0],
                    rotation: [0.0, 15.0, 0.0],
                    size: [0.8, 1.8, 0.6],
                    color: Some("#d7dde5".into()),
                    name: Some("主体".into()),
                },
                BlockoutObject {
                    id: "prop".into(),
                    kind: BlockoutShape::Box,
                    position: [1.4, 0.5, -1.0],
                    rotation: [0.0, -20.0, 0.0],
                    size: [1.2, 1.0, 1.0],
                    color: Some("#cbd5e1".into()),
                    name: Some("道具".into()),
                },
            ],
            lights: vec![
                BlockoutLight {
                    position: [6.0, 10.0, 6.0],
                    intensity: 1.4,
                    color: Some("#ffffff".into()),
                },
                BlockoutLight {
                    position: [-6.0, 6.0, 2.0],
                    intensity: 0.5,
                    color: Some("#bfd7ff".into()),
                },
            ],
            anim: Some(BlockoutAnimation {
                fps: 24,
                keys: vec![
                    BlockoutCameraKey {
                        time_s: 0.0,
                        position: [5.0, 4.0, 8.0],
                        target: [0.0, 1.0, 0.0],
                        fov: Some(45.0),
                    },
                    BlockoutCameraKey {
                        time_s: 3.0,
                        position: [3.2, 2.4, 5.4],
                        target: [0.0, 1.0, 0.0],
                        fov: Some(45.0),
                    },
                ],
            }),
        }
    }

    /// 运镜结束时间（秒）；没有关键帧时为 0。
    pub fn animation_duration(&self) -> f64 {
        self.anim
            .as_ref()
            .and_then(|anim| anim.keys.last().map(|key| key.time_s))
            .unwrap_or(0.0)
    }

    pub fn validate(&self) -> Result<(), DomainError> {
        if self.version != 1 {
            return Err(DomainError::validation(format!(
                "白模版本只支持 1（收到 {}）",
                self.version
            )));
        }
        if self.objects.len() > MAX_OBJECTS {
            return Err(DomainError::validation(format!(
                "白模对象最多 {MAX_OBJECTS} 个（收到 {}）",
                self.objects.len()
            )));
        }
        if self.lights.len() > MAX_LIGHTS {
            return Err(DomainError::validation(format!("灯光最多 {MAX_LIGHTS} 盏")));
        }
        let mut ids = std::collections::BTreeSet::new();
        for object in &self.objects {
            let id = object.id.trim();
            if id.is_empty() {
                return Err(DomainError::validation("白模对象 id 不能为空"));
            }
            if id.chars().count() > 64 {
                return Err(DomainError::validation(format!("对象 id 太长: {id}")));
            }
            if !ids.insert(id.to_string()) {
                return Err(DomainError::validation(format!("对象 id 重复: {id}")));
            }
            check_vec3(object.position, "position")?;
            check_vec3(object.rotation, "rotation")?;
            check_vec3(object.size, "size")?;
            if object.size.iter().any(|value| *value <= 0.0) {
                return Err(DomainError::validation(format!(
                    "对象 {id} 的 size 必须大于 0"
                )));
            }
            check_color(object.color.as_deref())?;
        }
        for light in &self.lights {
            check_vec3(light.position, "light.position")?;
            if !light.intensity.is_finite() || !(0.0..=10.0).contains(&light.intensity) {
                return Err(DomainError::validation("灯光 intensity 必须在 0..=10 之间"));
            }
            check_color(light.color.as_deref())?;
        }
        check_vec3(self.camera.position, "camera.position")?;
        check_vec3(self.camera.target, "camera.target")?;
        if !self.camera.fov.is_finite() || !(10.0..=120.0).contains(&self.camera.fov) {
            return Err(DomainError::validation("相机 fov 必须在 10..=120 之间"));
        }
        let distance = ((self.camera.position[0] - self.camera.target[0]).powi(2)
            + (self.camera.position[1] - self.camera.target[1]).powi(2)
            + (self.camera.position[2] - self.camera.target[2]).powi(2))
        .sqrt();
        if distance < 1e-6 {
            return Err(DomainError::validation("相机位置不能和看向点重合"));
        }
        if let Some(anim) = &self.anim {
            if !(1..=60).contains(&anim.fps) {
                return Err(DomainError::validation("运镜 fps 必须在 1..=60 之间"));
            }
            if anim.keys.len() > MAX_ANIM_KEYS {
                return Err(DomainError::validation(format!(
                    "运镜关键帧最多 {MAX_ANIM_KEYS} 个"
                )));
            }
            let mut previous = f64::NEG_INFINITY;
            for key in &anim.keys {
                if !key.time_s.is_finite() || !(0.0..=3600.0).contains(&key.time_s) {
                    return Err(DomainError::validation("运镜时间必须在 0..=3600 秒之间"));
                }
                if key.time_s <= previous {
                    return Err(DomainError::validation("运镜关键帧时间必须严格递增"));
                }
                previous = key.time_s;
                check_vec3(key.position, "anim.position")?;
                check_vec3(key.target, "anim.target")?;
                if let Some(fov) = key.fov {
                    if !fov.is_finite() || !(10.0..=120.0).contains(&fov) {
                        return Err(DomainError::validation(
                            "运镜关键帧 fov 必须在 10..=120 之间",
                        ));
                    }
                }
                let distance = ((key.position[0] - key.target[0]).powi(2)
                    + (key.position[1] - key.target[1]).powi(2)
                    + (key.position[2] - key.target[2]).powi(2))
                .sqrt();
                if distance < 1e-6 {
                    return Err(DomainError::validation(
                        "运镜关键帧的相机位置不能和看向点重合",
                    ));
                }
            }
        }
        Ok(())
    }
}

fn check_vec3(value: [f64; 3], field: &str) -> Result<(), DomainError> {
    if value
        .iter()
        .any(|item| !item.is_finite() || item.abs() > MAX_COORD)
    {
        return Err(DomainError::validation(format!(
            "{field} 必须是有限数值且不超过 ±{MAX_COORD}"
        )));
    }
    if field == "size" || field == "rotation" {
        // size 的上限单独收紧；rotation 只是角度，走上面的坐标上限。
        if field == "size" && value.iter().any(|item| *item > MAX_SIZE) {
            return Err(DomainError::validation(format!("size 不能超过 {MAX_SIZE}")));
        }
    }
    Ok(())
}

fn check_color(value: Option<&str>) -> Result<(), DomainError> {
    let Some(color) = value else {
        return Ok(());
    };
    let ok = color.len() == 7
        && color.starts_with('#')
        && color[1..].chars().all(|c| c.is_ascii_hexdigit());
    if !ok {
        return Err(DomainError::validation(format!(
            "颜色必须是 #rrggbb：{color}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_is_valid_and_roundtrips() {
        let scene = BlockoutScene::template();
        scene.validate().unwrap();
        let json = serde_json::to_string(&scene).unwrap();
        let back: BlockoutScene = serde_json::from_str(&json).unwrap();
        assert_eq!(back, scene);
    }

    #[test]
    fn defaults_fill_missing_fields() {
        let scene: BlockoutScene = serde_json::from_str("{}").unwrap();
        assert_eq!(scene.version, 1);
        assert_eq!(scene.camera.fov, 45.0);
        assert!(scene.objects.is_empty());
        scene.validate().unwrap();
    }

    #[test]
    fn rejects_bad_objects() {
        let mut scene = BlockoutScene::template();
        scene.objects.push(scene.objects[0].clone());
        assert!(scene.validate().unwrap_err().to_string().contains("重复"));

        let mut scene = BlockoutScene::template();
        scene.objects[0].id = "  ".into();
        assert!(scene.validate().unwrap_err().to_string().contains("id"));

        let mut scene = BlockoutScene::template();
        scene.objects[0].size = [1.0, 0.0, 1.0];
        assert!(scene.validate().unwrap_err().to_string().contains("size"));

        let mut scene = BlockoutScene::template();
        scene.objects[0].color = Some("red".into());
        assert!(scene.validate().unwrap_err().to_string().contains("颜色"));

        let mut scene = BlockoutScene::template();
        scene.camera.position = scene.camera.target;
        assert!(scene.validate().unwrap_err().to_string().contains("重合"));

        let mut scene = BlockoutScene::template();
        scene.camera.fov = 200.0;
        assert!(scene.validate().unwrap_err().to_string().contains("fov"));
    }

    #[test]
    fn validates_animation_keys() {
        let template = BlockoutScene::template();
        assert!((template.animation_duration() - 3.0).abs() < 1e-9);

        let mut scene = BlockoutScene::template();
        scene.anim.as_mut().unwrap().fps = 0;
        assert!(scene.validate().unwrap_err().to_string().contains("fps"));

        let mut scene = BlockoutScene::template();
        scene.anim.as_mut().unwrap().keys[1].time_s = 0.0;
        assert!(scene
            .validate()
            .unwrap_err()
            .to_string()
            .contains("严格递增"));

        let mut scene = BlockoutScene::template();
        scene.anim.as_mut().unwrap().keys[0].fov = Some(5.0);
        assert!(scene.validate().unwrap_err().to_string().contains("fov"));

        let mut scene = BlockoutScene::template();
        let key = scene.anim.as_mut().unwrap().keys[0].clone();
        scene.anim.as_mut().unwrap().keys[0].target = key.position;
        assert!(scene.validate().unwrap_err().to_string().contains("重合"));

        let mut scene = BlockoutScene::template();
        scene.anim = None;
        assert_eq!(scene.animation_duration(), 0.0);
        scene.validate().unwrap();
    }

    #[test]
    fn rejects_unknown_fields_and_too_many_objects() {
        assert!(
            serde_json::from_str::<BlockoutScene>(r#"{"version":1,"texture":"wood"}"#).is_err()
        );
        let mut scene = BlockoutScene::default();
        let object = BlockoutScene::template().objects.remove(0);
        scene.objects = (0..=MAX_OBJECTS)
            .map(|index| {
                let mut item = object.clone();
                item.id = format!("o{index}");
                item
            })
            .collect();
        assert!(scene.validate().unwrap_err().to_string().contains("最多"));
    }
}
