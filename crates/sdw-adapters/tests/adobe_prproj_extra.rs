//! Premiere Pro (.prproj) 解析补测：缺帧率/缺片段警告、无序列错误、
//! 无法解析片段计数、无媒体路径与文件名回退、序列尺寸回退。

use sdw_adapters::adobe::read_prproj;

const FRAME_TICKS_30FPS: u128 = 254_016_000_000 / 30;

fn doc(body: &str) -> String {
    format!("<PremiereData Version=\"3\">{body}</PremiereData>")
}

fn sequence_with_track(items_body: &str, with_frame_rate: bool) -> String {
    let frame_rate = if with_frame_rate {
        format!("<FrameRate>{FRAME_TICKS_30FPS}</FrameRate>")
    } else {
        String::new()
    };
    doc(&format!(
        r#"
  <VideoTrackGroup ObjectID="7">
    <TrackGroup>{frame_rate}
      <Tracks><Track ObjectURef="vtrack"/></Tracks>
    </TrackGroup>
  </VideoTrackGroup>
  <Sequence ObjectUID="seq-1">
    <Name>Seq</Name>
    <TrackGroups>
      <TrackGroup Index="0"><Second ObjectRef="7"/></TrackGroup>
    </TrackGroups>
    <FrameRect>0,0,1920,1080</FrameRect>
  </Sequence>
  <VideoClipTrack ObjectUID="vtrack">
    <ClipTrack><Track><Index>0</Index></Track>
      <ClipItems><TrackItems>{items_body}</TrackItems></ClipItems>
    </ClipTrack>
  </VideoClipTrack>"#
    ))
}

#[test]
fn read_prproj_without_sequences_is_error_prproj_rs_173() {
    let error = read_prproj(doc("<Project ObjectID=\"1\"/>").as_bytes()).unwrap_err();
    assert!(error.contains("prproj 里没有找到序列"), "{error}");
}

#[test]
fn read_prproj_missing_fps_and_empty_tracks_warns_prproj_rs_149() {
    let xml = doc(r#"
  <Sequence ObjectUID="seq-empty">
    <Name>空序列</Name>
  </Sequence>"#);
    let project = read_prproj(xml.as_bytes()).unwrap();
    assert_eq!(project.sequences.len(), 1);
    let sequence = &project.sequences[0];
    assert_eq!(sequence.name, "空序列");
    // 没有 FrameRect/Width/Height 时回退到 1920x1080（prproj.rs:317）。
    assert_eq!((sequence.width, sequence.height), (1920, 1080));
    assert!((sequence.fps - 30.0).abs() < 1e-6, "{}", sequence.fps);
    assert!(sequence.tracks.is_empty());
    assert!(
        project
            .warnings
            .iter()
            .any(|w| w.contains("空序列") && w.contains("没有帧率信息")),
        "{:?}",
        project.warnings
    );
    assert!(
        project
            .warnings
            .iter()
            .any(|w| w.contains("空序列") && w.contains("没有可解析的时间轴片段")),
        "{:?}",
        project.warnings
    );
}

#[test]
fn sequence_size_uses_width_height_when_no_frame_rect_prproj_rs_314() {
    let xml = doc(r#"
  <Sequence ObjectUID="seq-size">
    <Name>带尺寸</Name>
    <Width>1280</Width>
    <Height>720</Height>
  </Sequence>"#);
    let project = read_prproj(xml.as_bytes()).unwrap();
    let sequence = &project.sequences[0];
    assert_eq!((sequence.width, sequence.height), (1280, 720));
}

#[test]
fn unparsable_clip_and_missing_media_path_warn_prproj_rs_119() {
    // i1：合法时间范围但没有 SubClip -> 无媒体路径、「片段」回退名。
    // i2：End <= Start -> parse_clip_item 返回 None，计入 unsupported。
    let xml = sequence_with_track(
        r#"
        <TrackItem ObjectRef="i1"/>
        <TrackItem ObjectRef="i2"/>"#,
        true,
    ) + r#"
  <VideoClipTrackItem ObjectID="i1">
    <ClipTrackItem><TrackItem><Start>0</Start><End>254016000000</End></TrackItem></ClipTrackItem>
  </VideoClipTrackItem>
  <VideoClipTrackItem ObjectID="i2">
    <ClipTrackItem><TrackItem><Start>0</Start><End>0</End></TrackItem></ClipTrackItem>
  </VideoClipTrackItem>"#;
    // 上面字符串拼接会破坏根节点闭合顺序，重新拼成整段。
    let full = format!(
        r#"<PremiereData Version="3">
  <VideoTrackGroup ObjectID="7">
    <TrackGroup><FrameRate>{FRAME_TICKS_30FPS}</FrameRate>
      <Tracks><Track ObjectURef="vtrack"/></Tracks>
    </TrackGroup>
  </VideoTrackGroup>
  <Sequence ObjectUID="seq-1">
    <Name>Seq</Name>
    <TrackGroups><TrackGroup Index="0"><Second ObjectRef="7"/></TrackGroup></TrackGroups>
    <FrameRect>0,0,1920,1080</FrameRect>
  </Sequence>
  <VideoClipTrack ObjectUID="vtrack">
    <ClipTrack><Track><Index>0</Index></Track>
      <ClipItems><TrackItems>
        <TrackItem ObjectRef="i1"/>
        <TrackItem ObjectRef="i2"/>
      </TrackItems></ClipItems>
    </ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="i1">
    <ClipTrackItem><TrackItem><Start>0</Start><End>254016000000</End></TrackItem></ClipTrackItem>
  </VideoClipTrackItem>
  <VideoClipTrackItem ObjectID="i2">
    <ClipTrackItem><TrackItem><Start>0</Start><End>0</End></TrackItem></ClipTrackItem>
  </VideoClipTrackItem>
</PremiereData>"#
    );
    let _ = xml;
    let project = read_prproj(full.as_bytes()).unwrap();
    let sequence = &project.sequences[0];
    assert_eq!(sequence.tracks.len(), 1);
    assert_eq!(sequence.tracks[0].clips.len(), 1);
    let clip = &sequence.tracks[0].clips[0];
    assert_eq!(clip.name, "片段");
    assert!(clip.media_path.is_none());
    assert!(
        project
            .warnings
            .iter()
            .any(|w| w.contains("1 个片段无法解析")),
        "{:?}",
        project.warnings
    );
    assert!(
        project
            .warnings
            .iter()
            .any(|w| w.contains("片段「片段」") && w.contains("没有媒体路径")),
        "{:?}",
        project.warnings
    );
}

#[test]
fn clip_name_falls_back_to_file_stem_of_media_path_prproj_rs_343() {
    let full = format!(
        r#"<PremiereData Version="3">
  <VideoTrackGroup ObjectID="7">
    <TrackGroup><FrameRate>{FRAME_TICKS_30FPS}</FrameRate>
      <Tracks><Track ObjectURef="vtrack"/></Tracks>
    </TrackGroup>
  </VideoTrackGroup>
  <Sequence ObjectUID="seq-1">
    <Name>Seq</Name>
    <TrackGroups><TrackGroup Index="0"><Second ObjectRef="7"/></TrackGroup></TrackGroups>
  </Sequence>
  <VideoClipTrack ObjectUID="vtrack">
    <ClipTrack><Track><Index>0</Index></Track>
      <ClipItems><TrackItems><TrackItem ObjectRef="i1"/></TrackItems></ClipItems>
    </ClipTrack>
  </VideoClipTrack>
  <VideoClipTrackItem ObjectID="i1">
    <ClipTrackItem><TrackItem><Start>0</Start><End>254016000000</End></TrackItem>
      <SubClip ObjectRef="sub"/>
    </ClipTrackItem>
  </VideoClipTrackItem>
  <SubClip ObjectID="sub"><Clip ObjectRef="clip"/></SubClip>
  <VideoClip ObjectID="clip"><Clip><Source ObjectRef="src"/></Clip></VideoClip>
  <VideoMediaSource ObjectID="src">
    <MediaSource><Media ObjectURef="media-1"/></MediaSource>
  </VideoMediaSource>
  <Media ObjectUID="media-1">
    <FilePath>C:\media\shot01.mp4</FilePath>
  </Media>
</PremiereData>"#
    );
    let project = read_prproj(full.as_bytes()).unwrap();
    let clip = &project.sequences[0].tracks[0].clips[0];
    // 没有 MasterClip/Title 时用媒体路径的文件名回退。
    assert_eq!(clip.name, "shot01.mp4");
    assert_eq!(clip.media_path.as_deref(), Some(r"C:\media\shot01.mp4"));
    assert_eq!(project.sequences[0].width, 1920);
    assert_eq!(project.sequences[0].height, 1080);
}
