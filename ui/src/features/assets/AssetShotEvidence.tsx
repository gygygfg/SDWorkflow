import type { VideoShots } from "../../shared/api/types";

type VideoShot = VideoShots["shots"][number];
type ShotEvidence = NonNullable<VideoShot["evidence"]>;

function motionHintLabel(hint: ShotEvidence["motion_hint"]): string {
	switch (hint) {
		case "frozen":
			return "冻结";
		case "global_shift":
			return "全局平移";
		case "moving":
			return "运动";
		case "insufficient_samples":
			return "样本不足";
	}
}

function signedRate(value: number): string {
	return `${value > 0 ? "+" : ""}${value.toFixed(1)}%/s`;
}

function shotEvidenceMetric(evidence: ShotEvidence | null | undefined): string {
	if (!evidence) return "无运动证据";
	switch (evidence.motion_hint) {
		case "frozen":
			return `冻结帧 ${Math.round(evidence.freeze_ratio * 100)}%`;
		case "global_shift": {
			const shifts: string[] = [];
			if (Math.abs(evidence.global_shift_x_pct_per_s) >= 0.05) {
				shifts.push(`x ${signedRate(evidence.global_shift_x_pct_per_s)}`);
			}
			if (Math.abs(evidence.global_shift_y_pct_per_s) >= 0.05) {
				shifts.push(`y ${signedRate(evidence.global_shift_y_pct_per_s)}`);
			}
			return shifts.length > 0
				? `全局平移 · ${shifts.join(" / ")}`
				: "全局平移";
		}
		case "moving":
			return `运动 · 帧差 ${evidence.mean_frame_diff.toFixed(1)}`;
		case "insufficient_samples":
			return `样本不足 · ${evidence.sampled_frames} 帧`;
	}
}

function shotEvidenceTitle(shot: VideoShot): string {
	const evidence = shot.evidence;
	if (!evidence) return "当前检测器未提供本地运动证据";
	return [
		`抽样 ${evidence.sampled_frames} 帧，间隔 ${evidence.sample_interval_s.toFixed(2)}s`,
		`平均亮度 ${evidence.mean_luma.toFixed(1)}/255`,
		`帧差 ${evidence.mean_frame_diff.toFixed(2)}/255`,
		`变化像素 ${(evidence.changed_pixel_ratio * 100).toFixed(1)}%`,
		`冻结帧对 ${(evidence.freeze_ratio * 100).toFixed(1)}%`,
		`全局平移 x ${signedRate(evidence.global_shift_x_pct_per_s)} / y ${signedRate(evidence.global_shift_y_pct_per_s)}`,
		`提示 ${motionHintLabel(evidence.motion_hint)}`,
	].join("；");
}

export function AssetShotEvidence({ data }: { data: VideoShots }) {
	return (
		<div className="asset-shots">
			<div className="asset-shots-head">
				<strong>{data.shots.length} 个镜头</strong>
				<span>本地抽帧取证</span>
				{data.evidence_error ? (
					<span className="asset-shots-warning">运动取证不可用</span>
				) : null}
			</div>
			<div className="asset-shot-list">
				{data.shots.slice(0, 8).map((shot, index) => (
					<span
						className={`asset-shot-item ${
							shot.evidence?.motion_hint ?? "unavailable"
						}`}
						key={`${shot.start_s}-${shot.end_s}-${index}`}
						title={shotEvidenceTitle(shot)}
					>
						<span className="asset-shot-range">
							{`${shot.start_s.toFixed(1)}–${shot.end_s.toFixed(1)}s`}
						</span>
						<span className="asset-shot-metric">
							{shotEvidenceMetric(shot.evidence)}
						</span>
					</span>
				))}
				{data.shots.length > 8 ? (
					<span className="asset-shot-more">
						另 {data.shots.length - 8} 镜
					</span>
				) : null}
			</div>
			{data.evidence_error ? (
				<p className="asset-shots-detail" title={data.evidence_error}>
					{data.evidence_error}
				</p>
			) : null}
		</div>
	);
}
