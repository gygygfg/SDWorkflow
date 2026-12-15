//! Premiere / DaVinci 可导入的交换格式生成（FCP7 XML + EDL）。
//!
//! 我们无法可靠地写原生 `.prproj`（Adobe 没有公开格式规范），所以保存路径是
//! Premiere 官方支持的「Final Cut Pro 7 XML」和通用 EDL；这两个格式 Premiere
//! 与 DaVinci Resolve 都能直接导入。

use sdw_domain::timeline::TrackKind;

use super::xml_escape;

#[derive(Debug, Clone)]
pub struct PremiereMediaSpec {
    pub file_name: String,
    /// 包内相对路径，例如 `media/shot01.mp4`。
    pub path: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub struct PremiereClipSpec {
    pub name: String,
    pub media: usize,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub source_in_ms: u64,
}

#[derive(Debug, Clone)]
pub struct PremiereTrackSpec {
    pub kind: TrackKind,
    pub clips: Vec<PremiereClipSpec>,
}

pub struct PremiereSequenceSpec<'a> {
    pub name: &'a str,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub media: &'a [PremiereMediaSpec],
    pub tracks: &'a [PremiereTrackSpec],
}

fn frames(ms: u64, fps: u32) -> u64 {
    let fps = fps.max(1) as u128;
    let value = (ms as u128 * fps + 500) / 1000;
    value as u64
}

/// FCP7 XML（`xmeml`）。Premiere Pro、DaVinci Resolve 都能导入。
pub fn build_fcp_xml(spec: &PremiereSequenceSpec<'_>) -> String {
    let fps = spec.fps.max(1);
    let total_ms = spec
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .map(|clip| clip.start_ms.saturating_add(clip.duration_ms))
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<!DOCTYPE xmeml>\n");
    out.push_str("<xmeml version=\"4\">\n");
    out.push_str("  <sequence id=\"sequence-1\">\n");
    out.push_str(&format!("    <name>{}</name>\n", xml_escape(spec.name)));
    out.push_str(&format!(
        "    <duration>{}</duration>\n",
        frames(total_ms, fps).max(1)
    ));
    out.push_str(&format!(
        "    <rate><timebase>{fps}</timebase><ntsc>FALSE</ntsc></rate>\n"
    ));
    out.push_str("    <media>\n");
    out.push_str("      <video>\n");
    out.push_str(&format!(
        "        <format><samplecharacteristics><rate><timebase>{fps}</timebase><ntsc>FALSE</ntsc></rate><width>{}</width><height>{}</height><anamorphic>FALSE</anamorphic><pixelaspectratio>square</pixelaspectratio><fielddominance>none</fielddominance></samplecharacteristics></format>\n",
        spec.width.max(1),
        spec.height.max(1)
    ));
    for (track_index, track) in spec
        .tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Video)
        .enumerate()
    {
        out.push_str("        <track>\n");
        for (clip_index, clip) in track.clips.iter().enumerate() {
            let media = &spec.media[clip.media];
            let start = frames(clip.start_ms, fps);
            let end = start + frames(clip.duration_ms, fps).max(1);
            let source_in = frames(clip.source_in_ms, fps);
            let source_out = source_in + frames(clip.duration_ms, fps).max(1);
            out.push_str(&format!(
                "          <clipitem id=\"clipitem-v{}-{}\">\n",
                track_index + 1,
                clip_index + 1
            ));
            out.push_str(&format!(
                "            <name>{}</name>\n",
                xml_escape(&clip.name)
            ));
            out.push_str(&format!(
                "            <duration>{}</duration>\n",
                source_out.saturating_sub(source_in).max(1)
            ));
            out.push_str(&format!(
                "            <rate><timebase>{fps}</timebase><ntsc>FALSE</ntsc></rate>\n"
            ));
            out.push_str(&format!("            <start>{start}</start>\n"));
            out.push_str(&format!("            <end>{end}</end>\n"));
            out.push_str(&format!("            <in>{source_in}</in>\n"));
            out.push_str(&format!("            <out>{source_out}</out>\n"));
            out.push_str(&format!(
                "            <file id=\"file-{}\">\n",
                clip.media + 1
            ));
            out.push_str(&format!(
                "              <name>{}</name>\n",
                xml_escape(&media.file_name)
            ));
            out.push_str(&format!(
                "              <pathurl>file://localhost/{}</pathurl>\n",
                xml_escape(&media.path)
            ));
            out.push_str(&format!(
                "              <rate><timebase>{fps}</timebase><ntsc>FALSE</ntsc></rate>\n"
            ));
            out.push_str(&format!(
                "              <duration>{}</duration>\n",
                source_out.max(1)
            ));
            out.push_str("              <media><video><samplecharacteristics>");
            out.push_str(&format!(
                "<width>{}</width><height>{}</height>",
                media.width.max(1),
                media.height.max(1)
            ));
            out.push_str("</samplecharacteristics></video></media>\n");
            out.push_str("            </file>\n");
            out.push_str("          </clipitem>\n");
        }
        out.push_str("        </track>\n");
    }
    out.push_str("      </video>\n");

    let audio_tracks: Vec<&PremiereTrackSpec> = spec
        .tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Audio)
        .collect();
    if !audio_tracks.is_empty() {
        out.push_str("      <audio>\n");
        out.push_str(&format!(
            "        <format><samplecharacteristics><depth>16</depth><samplerate>48000</samplerate></samplecharacteristics></format>\n"
        ));
        for (track_index, track) in audio_tracks.iter().enumerate() {
            out.push_str("        <track>\n");
            for (clip_index, clip) in track.clips.iter().enumerate() {
                let media = &spec.media[clip.media];
                let start = frames(clip.start_ms, fps);
                let end = start + frames(clip.duration_ms, fps).max(1);
                let source_in = frames(clip.source_in_ms, fps);
                let source_out = source_in + frames(clip.duration_ms, fps).max(1);
                out.push_str(&format!(
                    "          <clipitem id=\"clipitem-a{}-{}\">\n",
                    track_index + 1,
                    clip_index + 1
                ));
                out.push_str(&format!(
                    "            <name>{}</name>\n",
                    xml_escape(&clip.name)
                ));
                out.push_str(&format!(
                    "            <duration>{}</duration>\n",
                    source_out.saturating_sub(source_in).max(1)
                ));
                out.push_str(&format!(
                    "            <rate><timebase>{fps}</timebase><ntsc>FALSE</ntsc></rate>\n"
                ));
                out.push_str(&format!("            <start>{start}</start>\n"));
                out.push_str(&format!("            <end>{end}</end>\n"));
                out.push_str(&format!("            <in>{source_in}</in>\n"));
                out.push_str(&format!("            <out>{source_out}</out>\n"));
                out.push_str(&format!(
                    "            <file id=\"file-{}\">\n",
                    clip.media + 1
                ));
                out.push_str(&format!(
                    "              <name>{}</name>\n",
                    xml_escape(&media.file_name)
                ));
                out.push_str(&format!(
                    "              <pathurl>file://localhost/{}</pathurl>\n",
                    xml_escape(&media.path)
                ));
                out.push_str(&format!(
                    "              <rate><timebase>{fps}</timebase><ntsc>FALSE</ntsc></rate>\n"
                ));
                out.push_str(&format!(
                    "              <duration>{}</duration>\n",
                    source_out.max(1)
                ));
                out.push_str("            </file>\n");
                out.push_str("            <sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>\n");
                out.push_str("          </clipitem>\n");
            }
            out.push_str("        </track>\n");
        }
        out.push_str("      </audio>\n");
    }
    out.push_str("    </media>\n");
    out.push_str("  </sequence>\n");
    out.push_str("</xmeml>\n");
    out
}

/// CMX3600 EDL。所有转场按切点导出。
pub fn build_edl(spec: &PremiereSequenceSpec<'_>) -> String {
    let fps = spec.fps.max(1);
    let mut out = String::new();
    out.push_str(&format!("TITLE: {}\n", spec.name));
    out.push_str("FCM: NON-DROP FRAME\n\n");
    let mut event = 0usize;
    for track in spec.tracks {
        let channel = match track.kind {
            TrackKind::Audio => "A",
            _ => "V",
        };
        for clip in &track.clips {
            event += 1;
            let start = frames(clip.start_ms, fps);
            let end = start + frames(clip.duration_ms, fps).max(1);
            let source_in = frames(clip.source_in_ms, fps);
            let source_out = source_in + frames(clip.duration_ms, fps).max(1);
            out.push_str(&format!(
                "{event:03}  AX       {channel}     C        {} {} {} {}\n",
                timecode(source_in, fps),
                timecode(source_out, fps),
                timecode(start, fps),
                timecode(end, fps)
            ));
            out.push_str(&format!("* FROM CLIP NAME: {}\n", clip.name));
        }
    }
    out
}

fn timecode(frame: u64, fps: u32) -> String {
    let fps = fps.max(1) as u64;
    let total_seconds = frame / fps;
    let frames = frame % fps;
    let seconds = total_seconds % 60;
    let minutes = (total_seconds / 60) % 60;
    let hours = total_seconds / 3600;
    format!("{hours:02}:{minutes:02}:{seconds:02}:{frames:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec<'a>(
        media: &'a [PremiereMediaSpec],
        tracks: &'a [PremiereTrackSpec],
    ) -> PremiereSequenceSpec<'a> {
        PremiereSequenceSpec {
            name: "测试 & 序列",
            width: 1920,
            height: 1080,
            fps: 30,
            media,
            tracks,
        }
    }

    #[test]
    fn xml_contains_clips_and_paths() {
        let media = vec![PremiereMediaSpec {
            file_name: "shot01.mp4".into(),
            path: "media/shot01.mp4".into(),
            width: 1920,
            height: 1080,
        }];
        let tracks = vec![PremiereTrackSpec {
            kind: TrackKind::Video,
            clips: vec![PremiereClipSpec {
                name: "shot01".into(),
                media: 0,
                start_ms: 0,
                duration_ms: 2000,
                source_in_ms: 0,
            }],
        }];
        let xml = build_fcp_xml(&spec(&media, &tracks));
        assert!(xml.contains("<xmeml"));
        assert!(xml.contains("测试 &amp; 序列"));
        assert!(xml.contains("file://localhost/media/shot01.mp4"));
        assert!(xml.contains("<duration>60</duration>"));
    }

    #[test]
    fn edl_uses_timecode() {
        let media = vec![PremiereMediaSpec {
            file_name: "a.wav".into(),
            path: "media/a.wav".into(),
            width: 0,
            height: 0,
        }];
        let tracks = vec![PremiereTrackSpec {
            kind: TrackKind::Audio,
            clips: vec![PremiereClipSpec {
                name: "a".into(),
                media: 0,
                start_ms: 1000,
                duration_ms: 500,
                source_in_ms: 0,
            }],
        }];
        let edl = build_edl(&spec(&media, &tracks));
        assert!(edl.contains("FCM: NON-DROP FRAME"));
        assert!(edl.contains("00:00:01:00 00:00:01:15"));
        assert!(edl.contains("* FROM CLIP NAME: a"));
    }
}
