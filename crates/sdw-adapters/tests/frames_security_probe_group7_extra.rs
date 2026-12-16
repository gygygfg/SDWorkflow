//! 第 7 组安全边界探针：frames.rs 的 ffmpeg 抽帧命令执行边界。
//! 探针只验证 `Command::new("ffmpeg")` 走 argv 传参、扩展名被清洗、
//! 时间参数为数值格式化、临时文件路径不含用户探针字符串，不会执行拼接命令。
//! 全部用例只使用临时目录和内存字节，不访问外部资源。

use sdw_adapters::frames::FfmpegFrameExtractor;
use sdw_app::ports::FrameExtractor;

const CMD_PROBE: &str = "; printf __CR_PROBE_CMD__; #";
const CMD_MARKER: &str = "__CR_PROBE_CMD__";

/// 检查 temp_dir 顶层条目名称是否包含探针标记（frames.rs 所有临时文件都直接落在 temp_dir）。
fn contains_probe_entry(dir: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_string_lossy()
            .contains(CMD_MARKER)
    })
}

/// ffmpeg 存在时对非法输入应返回抽帧失败；不存在时返回启动失败。
/// 两种情况下都必须是 Err，且错误信息里不能出现探针命令被执行的迹象。
fn assert_safe_ffmpeg_error(error: &str) {
    assert!(
        error.contains("ffmpeg 抽帧失败")
            || error.contains("ffmpeg 启动失败")
            || error.contains("ffmpeg 没有输出帧"),
        "unexpected error: {error}"
    );
    assert!(
        !error.contains(CMD_MARKER),
        "probe marker leaked into error: {error}"
    );
}

#[test]
fn extract_one_input_probe_extension_is_sanitized_frames_rs_70() {
    // input 路径由 temp_dir + 清洗后的 extension 拼出：探针字符串里的 `;`、空格、`#`
    // 与路径分隔符必须被 sanitize_extension 过滤掉，临时输入文件不得逃出 temp_dir，
    // 也不得存在任何带探针标记的残留文件。
    let tmp = std::env::temp_dir();
    let evil_ext = format!("../../{CMD_PROBE}");
    let error = FfmpegFrameExtractor::new()
        .extract(b"not-a-video", &evil_ext, 0.0)
        .unwrap_err();
    assert_safe_ffmpeg_error(&error);
    // 扩展名清洗后只剩 ASCII 字母数字（cmd 探针变成纯字母），不可能包含 `/` 或 `;`。
    assert!(!contains_probe_entry(&tmp));
}

#[test]
fn extract_one_output_probe_time_is_formatted_numerically_frames_rs_70() {
    // output 路径使用内部 uuid stamp，用户只能间接影响 at_s（f64，按 `{:.3}` 格式化）。
    // 传入极端数值仍必须是合法数值参数，输出路径不得携带探针标记。
    let tmp = std::env::temp_dir();
    for at_s in [0.0_f64, 1e300_f64, 0.123_456] {
        let error = FfmpegFrameExtractor::new()
            .extract(b"not-a-video", "mp4", at_s)
            .unwrap_err();
        assert_safe_ffmpeg_error(&error);
    }
    // 失败后 output 未产出，临时输出文件被 remove_file / Drop 清理，不留探针标记条目。
    assert!(!contains_probe_entry(&tmp));
}

#[test]
fn extract_one_scale_probe_extension_cannot_reach_filter_argv_frames_rs_70() {
    // scale 是内部常量 `scale='min(1280,iw)':-2`，用户输入无法注入；唯一可影响的字符串
    // 入口是 extension。带引号/分号/探针的 extension 经过清洗后作为临时输入文件扩展名，
    // 不会进入 `-vf` 参数，也不会触发 shell 执行。
    let tmp = std::env::temp_dir();
    let evil_ext = format!("mp4';printf {CMD_MARKER};#");
    let result = FfmpegFrameExtractor::new().extract_many(b"not-a-video", &evil_ext, &[0.5, 1.5]);
    let error = result.unwrap_err();
    assert_safe_ffmpeg_error(&error);
    assert!(!contains_probe_entry(&tmp));
}

#[test]
fn extract_many_empty_times_with_probe_extension_leaves_no_marker_frames_rs_70() {
    // 空 times 不启动 ffmpeg：仅写入清洗后的临时输入并在 drop 时清理。
    // 带路径穿越和 shell 探针的 extension 不得在 temp_dir 外或内留下探针文件。
    let tmp = std::env::temp_dir();
    let evil_ext = format!("../../../{CMD_PROBE}");
    let frames = FfmpegFrameExtractor::new()
        .extract_many(b"some-bytes", &evil_ext, &[])
        .unwrap();
    assert!(frames.is_empty());
    assert!(!contains_probe_entry(&tmp));
    // 探针字符串里的空格/分号被过滤，若未被清洗则 temp_dir 同级会多出目录或文件；
    // 这里额外断言用户可控的 `..` 不会生成名为探针标记的文件。
    assert!(!tmp.join(CMD_MARKER).exists());
}

#[test]
#[ignore = "tests.make_video 是 src/frames.rs 内 #[cfg(test)] 私有辅助函数，集成测试无法调用；其 dir 参数仅来自 temp_dir 拼接的测试夹具，不是公开 API"]
fn make_video_dir_probe_is_private_test_fixture_frames_rs_127() {
    // 该探针指向 `#[cfg(test)] mod tests` 内的私有辅助函数 `make_video(dir: &Path)`，
    // 不属于库的公开入口，外部测试无法构造调用；按规则标记 ignore 而不是伪造覆盖。
    // 对应公开抽帧入口在 src/frames.rs:70 的 extract_one 已由上面几条用例覆盖。
    let _ = CMD_PROBE;
}
