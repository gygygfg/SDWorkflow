//! Premiere Pro 工程（.prproj）只读解析。
//!
//! `.prproj` 是 gzip 压缩的 `PremiereData` XML（对象图）。Adobe 没有公开格式规范，
//! 这里只提取「序列 → 轨道 → 片段 → 媒体路径/入出点」这一条主线；特效、转场、
//! 多机位和嵌套序列不解析，会写进 warnings。

use std::collections::HashMap;
use std::io::Read;

use sdw_app::adobe::{PrClip, PrProject, PrSequence, PrTrack};
use sdw_domain::timeline::TrackKind;

use super::xml::{parse_xml, XNode};
use super::MAX_XML_BYTES;

const TICKS_PER_SECOND: u128 = 254_016_000_000;

pub fn read_prproj(bytes: &[u8]) -> Result<PrProject, String> {
    let xml = decompress(bytes)?;
    let text = String::from_utf8(xml).map_err(|e| format!("prproj 不是 UTF-8 XML: {e}"))?;
    let root = parse_xml(&text)?;
    if root.name != "PremiereData" {
        return Err(format!(
            "不是 Premiere 工程（根节点是 {}，应为 PremiereData）",
            root.name
        ));
    }

    let mut by_object_id: HashMap<String, &XNode> = HashMap::new();
    let mut by_object_uid: HashMap<String, &XNode> = HashMap::new();
    index_nodes(&root, &mut by_object_id, &mut by_object_uid);

    let mut warnings = Vec::new();
    let mut sequences = Vec::new();
    let mut media_paths = Vec::new();
    let mut unsupported = 0usize;

    for sequence in root.children_named("Sequence") {
        let Some(uid) = sequence.attr("ObjectUID") else {
            continue;
        };
        if uid.is_empty() {
            continue;
        }
        let name = sequence
            .child("Name")
            .map(|node| node.text_trimmed().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("序列 {}", sequences.len() + 1));

        let mut group_nodes: Vec<&XNode> = Vec::new();
        if let Some(groups) = sequence.child("TrackGroups") {
            for group in groups.children_named("TrackGroup") {
                let Some(reference) = group
                    .child("Second")
                    .and_then(|node| node.attr("ObjectRef"))
                else {
                    continue;
                };
                if let Some(node) = by_object_id.get(reference) {
                    group_nodes.push(node);
                }
            }
        }

        let mut fps = 0.0f64;
        let mut tracks: Vec<PrTrack> = Vec::new();
        for group in group_nodes {
            let kind = match group.name.as_str() {
                "VideoTrackGroup" => TrackKind::Video,
                "AudioTrackGroup" => TrackKind::Audio,
                other => {
                    warnings.push(format!("跳过不支持的轨道组 {other}"));
                    continue;
                }
            };
            let frame_ticks = group
                .child("TrackGroup")
                .and_then(|node| node.child("FrameRate"))
                .and_then(|node| node.text_trimmed().parse::<u128>().ok())
                .unwrap_or(0);
            if kind == TrackKind::Video && frame_ticks > 0 {
                fps = TICKS_PER_SECOND as f64 / frame_ticks as f64;
            }
            let Some(tracks_node) = group
                .child("TrackGroup")
                .and_then(|node| node.child("Tracks"))
            else {
                continue;
            };
            for track_ref in tracks_node.children_named("Track") {
                let Some(track_uid) = track_ref.attr("ObjectURef") else {
                    continue;
                };
                let Some(clip_track) = by_object_uid.get(track_uid) else {
                    continue;
                };
                let index = clip_track
                    .child("ClipTrack")
                    .and_then(|node| node.child("Track"))
                    .and_then(|node| node.child("Index"))
                    .and_then(|node| node.text_trimmed().parse::<usize>().ok())
                    .unwrap_or(tracks.len());
                let mut clips = Vec::new();
                if let Some(items) = clip_track
                    .child("ClipTrack")
                    .and_then(|node| node.child("ClipItems"))
                    .and_then(|node| node.child("TrackItems"))
                {
                    for item_ref in items.children_named("TrackItem") {
                        let Some(reference) = item_ref.attr("ObjectRef") else {
                            continue;
                        };
                        let Some(item) = by_object_id.get(reference) else {
                            continue;
                        };
                        match parse_clip_item(item, &by_object_id, &by_object_uid, &mut warnings) {
                            Some(clip) => clips.push(clip),
                            None => unsupported += 1,
                        }
                    }
                }
                clips.sort_by_key(|clip| clip.start_ms);
                if clips.is_empty() {
                    continue;
                }
                tracks.push(PrTrack { kind, index, clips });
            }
        }
        tracks.sort_by_key(|track| (track.index, track.kind as u8));
        // 同一轨道索引在视频/音频里可能重复，重排成连续编号。
        let mut used: HashMap<(u8, usize), usize> = HashMap::new();
        for track in &mut tracks {
            let key = (track.kind as u8, track.index);
            let seen = used.entry(key).or_insert(0);
            track.index = track.index + *seen * 1000;
            *seen += 1;
        }

        let duration_ms = tracks
            .iter()
            .flat_map(|track| track.clips.iter())
            .map(|clip| clip.start_ms.saturating_add(clip.duration_ms))
            .max()
            .unwrap_or(0);
        let (width, height) = sequence_size(sequence);
        if fps <= 0.0 {
            fps = 30.0;
            warnings.push(format!("序列「{name}」没有帧率信息，按 30fps 导入"));
        }
        if tracks.is_empty() {
            warnings.push(format!("序列「{name}」没有可解析的时间轴片段"));
        }
        sequences.push(PrSequence {
            name,
            width,
            height,
            fps,
            tracks,
            duration_ms,
        });

        for media in root.children_named("Media") {
            if let Some(path) = media.child("FilePath").map(|node| node.text_trimmed()) {
                if !path.is_empty() {
                    media_paths.push(path.to_string());
                }
            }
        }
    }

    if sequences.is_empty() {
        return Err("prproj 里没有找到序列".into());
    }
    if unsupported > 0 {
        warnings.push(format!(
            "{unsupported} 个片段无法解析（嵌套序列/多机位/调整图层等）"
        ));
    }
    media_paths.sort();
    media_paths.dedup();
    Ok(PrProject {
        sequences,
        media_paths,
        warnings,
    })
}

fn parse_clip_item(
    item: &XNode,
    by_id: &HashMap<String, &XNode>,
    by_uid: &HashMap<String, &XNode>,
    warnings: &mut Vec<String>,
) -> Option<PrClip> {
    let track_item = item.child("ClipTrackItem")?.child("TrackItem")?;
    let start = track_item
        .child("Start")
        .and_then(|node| node.text_trimmed().parse::<i128>().ok())
        .unwrap_or(0);
    let end = track_item
        .child("End")
        .and_then(|node| node.text_trimmed().parse::<i128>().ok())
        .unwrap_or(0);
    if end <= start {
        return None;
    }
    let start_ms = ticks_to_ms(start.max(0) as u128);
    let duration_ms = ticks_to_ms((end - start) as u128).max(1);

    let mut source_in_ms = 0u64;
    let mut media_path = None;
    let mut name = String::new();

    if let Some(sub_clip) = item
        .child("ClipTrackItem")
        .and_then(|node| node.child("SubClip"))
        .and_then(|node| node.attr("ObjectRef"))
        .and_then(|reference| by_id.get(reference))
    {
        if let Some(master) = sub_clip
            .child("MasterClip")
            .and_then(|node| node.attr("ObjectURef").or_else(|| node.attr("ObjectRef")))
            .and_then(|reference| by_uid.get(reference).or_else(|| by_id.get(reference)))
        {
            if let Some(master_name) = master.child("Name") {
                name = master_name.text_trimmed().to_string();
            }
        }
        if let Some(clip) = sub_clip
            .child("Clip")
            .and_then(|node| node.attr("ObjectRef"))
            .and_then(|reference| by_id.get(reference))
        {
            if let Some(source) = clip
                .child("Clip")
                .and_then(|node| node.child("Source"))
                .and_then(|node| node.attr("ObjectRef"))
                .and_then(|reference| by_id.get(reference))
            {
                if let Some(media) = source
                    .child("MediaSource")
                    .and_then(|node| node.child("Media"))
                    .and_then(|node| node.attr("ObjectURef").or_else(|| node.attr("ObjectRef")))
                    .and_then(|reference| by_uid.get(reference).or_else(|| by_id.get(reference)))
                {
                    if let Some(path) = media.child("FilePath") {
                        let path = path.text_trimmed().to_string();
                        if !path.is_empty() {
                            if name.is_empty() {
                                name = media
                                    .child("Title")
                                    .map(|node| node.text_trimmed().to_string())
                                    .filter(|title| !title.is_empty())
                                    .unwrap_or_else(|| file_stem(&path));
                            }
                            media_path = Some(path);
                        }
                    }
                }
            }
            if let Some(in_point) = clip
                .child("Clip")
                .and_then(|node| node.child("InPoint"))
                .and_then(|node| node.text_trimmed().parse::<i128>().ok())
            {
                if in_point > 0 {
                    source_in_ms = ticks_to_ms(in_point as u128);
                }
            }
        }
    }

    if name.is_empty() {
        name = media_path
            .as_deref()
            .map(file_stem)
            .unwrap_or_else(|| "片段".into());
    }
    if media_path.is_none() {
        warnings.push(format!("片段「{name}」没有媒体路径（可能是嵌套序列）"));
    }
    Some(PrClip {
        name,
        start_ms,
        duration_ms,
        source_in_ms,
        media_path,
    })
}

fn sequence_size(sequence: &XNode) -> (u32, u32) {
    if let Some(rect) = sequence.descendant("FrameRect") {
        let parts: Vec<u32> = rect
            .text_trimmed()
            .split(',')
            .filter_map(|part| part.trim().parse().ok())
            .collect();
        if parts.len() == 4 && parts[2] > 0 && parts[3] > 0 {
            return (parts[2].clamp(1, 8192), parts[3].clamp(1, 8192));
        }
    }
    if let Some(width) = sequence.descendant("Width").and_then(|node| {
        node.text_trimmed()
            .parse::<u32>()
            .ok()
            .filter(|value| *value > 0)
    }) {
        if let Some(height) = sequence.descendant("Height").and_then(|node| {
            node.text_trimmed()
                .parse::<u32>()
                .ok()
                .filter(|value| *value > 0)
        }) {
            return (width.clamp(1, 8192), height.clamp(1, 8192));
        }
    }
    (1920, 1080)
}

fn decompress(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.starts_with(&[0x1F, 0x8B]) {
        let mut decoder = flate2::read::GzDecoder::new(bytes);
        let mut out = Vec::new();
        decoder
            .by_ref()
            .take(MAX_XML_BYTES as u64 + 1)
            .read_to_end(&mut out)
            .map_err(|e| format!("解压 prproj 失败: {e}"))?;
        if out.len() > MAX_XML_BYTES {
            return Err("prproj 解压后体积过大".into());
        }
        Ok(out)
    } else {
        Ok(bytes.to_vec())
    }
}

fn ticks_to_ms(ticks: u128) -> u64 {
    ((ticks * 1000) / TICKS_PER_SECOND) as u64
}

fn file_stem(path: &str) -> String {
    path.replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_string()
}

fn index_nodes<'a>(
    node: &'a XNode,
    by_id: &mut HashMap<String, &'a XNode>,
    by_uid: &mut HashMap<String, &'a XNode>,
) {
    if let Some(id) = node.attr("ObjectID") {
        by_id.insert(id.to_string(), node);
    }
    if let Some(uid) = node.attr("ObjectUID") {
        by_uid.insert(uid.to_string(), node);
    }
    for child in &node.children {
        index_nodes(child, by_id, by_uid);
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn sample_xml() -> String {
        let frame_ticks = TICKS_PER_SECOND / 30;
        let frames = |count: u128| frame_ticks * count;
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<PremiereData Version="3">
  <Project ObjectID="1"/>
  <VideoTrackGroup ObjectID="7">
    <TrackGroup><FrameRate>{frame_ticks}</FrameRate>
      <Tracks><Track Index="0" ObjectURef="vtrack"/></Tracks>
    </TrackGroup>
  </VideoTrackGroup>
  <AudioTrackGroup ObjectID="11">
    <TrackGroup><FrameRate>5292000</FrameRate>
      <Tracks><Track Index="0" ObjectURef="atrack"/></Tracks>
    </TrackGroup>
  </AudioTrackGroup>
  <Sequence ObjectUID="seq-1">
    <TrackGroups>
      <TrackGroup Index="0"><Second ObjectRef="7"/><First>x</First></TrackGroup>
      <TrackGroup Index="1"><Second ObjectRef="11"/><First>y</First></TrackGroup>
    </TrackGroups>
    <Name>Sequence 01</Name>
    <FrameRect>0,0,1920,1080</FrameRect>
  </Sequence>
  <VideoClipTrack ObjectUID="vtrack">
    <ClipTrack><Track><Index>0</Index></Track>
      <ClipItems><TrackItems><TrackItem ObjectRef="vitem"/></TrackItems></ClipItems>
    </ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="vitem">
    <ClipTrackItem><TrackItem><Start>0</Start><End>{vend}</End></TrackItem>
      <SubClip ObjectRef="vsub"/>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="vsub">
    <MasterClip ObjectURef="master-1"/><Clip ObjectRef="vclip"/>
  </SubClip>
  <VideoClip ObjectID="vclip">
    <Clip><Source ObjectRef="vsrc"/><InPoint>{vin}</InPoint></Clip>
  </VideoClip>
  <VideoMediaSource ObjectID="vsrc">
    <MediaSource><Media ObjectURef="media-1"/></MediaSource>
  </VideoMediaSource>
  <Media ObjectUID="media-1">
    <Title>shot01.mp4</Title><FilePath>C:\media\shot01.mp4</FilePath>
  </Media>
  <MasterClip ObjectUID="master-1"><Name>shot01.mp4</Name></MasterClip>
  <AudioClipTrack ObjectUID="atrack">
    <ClipTrack><Track><Index>0</Index></Track>
      <ClipItems><TrackItems><TrackItem ObjectRef="aitem"/></TrackItems></ClipItems>
    </ClipTrack>
  </AudioClipTrack>
  <AudioClipTrackItem ObjectID="aitem">
    <ClipTrackItem><TrackItem><Start>0</Start><End>{aend}</End></TrackItem>
      <SubClip ObjectRef="asub"/>
    </ClipTrackItem>
  </AudioClipTrackItem>
  <SubClip ObjectID="asub"><Clip ObjectRef="aclip"/></SubClip>
  <AudioClip ObjectID="aclip"><Clip><Source ObjectRef="asrc"/></Clip></AudioClip>
  <AudioMediaSource ObjectID="asrc">
    <MediaSource><Media ObjectURef="media-1"/></MediaSource>
  </AudioMediaSource>
</PremiereData>"#,
            vend = frames(60),
            vin = frames(10),
            aend = frames(60),
        )
    }

    #[test]
    fn parses_sequences_and_clips() {
        let project = read_prproj(sample_xml().as_bytes()).unwrap();
        assert_eq!(project.sequences.len(), 1);
        let sequence = &project.sequences[0];
        assert_eq!(sequence.name, "Sequence 01");
        assert_eq!(sequence.width, 1920);
        assert_eq!(sequence.height, 1080);
        assert!((sequence.fps - 30.0).abs() < 0.01);
        assert_eq!(sequence.tracks.len(), 2);
        let video = sequence
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Video)
            .unwrap();
        assert_eq!(video.clips.len(), 1);
        assert_eq!(video.clips[0].duration_ms, 2000);
        assert_eq!(video.clips[0].source_in_ms, 333);
        assert_eq!(
            video.clips[0].media_path.as_deref(),
            Some(r"C:\media\shot01.mp4")
        );
        assert_eq!(project.media_paths.len(), 1);
    }

    #[test]
    fn reads_gzip_container() {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(sample_xml().as_bytes()).unwrap();
        let bytes = encoder.finish().unwrap();
        assert!(bytes.starts_with(&[0x1F, 0x8B]));
        let project = read_prproj(&bytes).unwrap();
        assert_eq!(project.sequences.len(), 1);
    }

    #[test]
    fn rejects_other_xml() {
        let error = read_prproj(b"<html/>").unwrap_err();
        assert!(error.contains("PremiereData"));
    }
}
