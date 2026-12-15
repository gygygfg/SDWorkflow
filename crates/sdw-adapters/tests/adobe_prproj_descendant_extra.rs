//! prproj 补测：嵌套 FrameRect 通过 XNode.descendant 递归命中。

use sdw_adapters::adobe::read_prproj;

#[test]
fn nested_frame_rect_found_by_descendant_xml_rs_40() {
    let xml = r#"<PremiereData Version="3">
  <Sequence ObjectUID="seq-1">
    <Name>嵌套尺寸</Name>
    <Meta>
      <FrameRect>0,0,640,360</FrameRect>
    </Meta>
  </Sequence>
</PremiereData>"#;
    let project = read_prproj(xml.as_bytes()).unwrap();
    assert_eq!(project.sequences.len(), 1);
    let sequence = &project.sequences[0];
    // FrameRect 在 Meta 子节点里，必须递归查找才能拿到。
    assert_eq!((sequence.width, sequence.height), (640, 360));
}
